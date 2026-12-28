//! Each provider fixes a trust boundary once, before any manifest expansion.
//! Subresources never change the provider, credentials, origin or filesystem root.

use super::*;
use crate::network::{self, Connections, Fetched};
use reqwest::{Response, StatusCode};
use std::fs;

trait Adapter: Send + Sync {
    fn name(&self) -> &'static str;
    fn validate(&self, u: &Url) -> Result<()>;
    fn local(&self, _: &Url) -> Result<PathBuf> {
        Err(Error::Blocked)
    }
}
struct Library {
    root: PathBuf,
}
struct Public {
    origin: url::Origin,
}
struct Nexus;

fn public(u: &Url) -> Result<()> {
    network::validate_url(u.as_str())?;
    if u.host_str().is_none_or(|h| h.ends_with('.')) || u.path().contains('%') {
        return Err(Error::Blocked);
    }
    Ok(())
}
impl Adapter for Public {
    fn name(&self) -> &'static str {
        "https"
    }
    fn validate(&self, u: &Url) -> Result<()> {
        public(u)?;
        if self.origin != u.origin() {
            return Err(Error::Blocked);
        }
        Ok(())
    }
}
impl Adapter for Nexus {
    fn name(&self) -> &'static str {
        "anime.nexus"
    }
    fn validate(&self, u: &Url) -> Result<()> {
        public(u)?;
        if u.host_str() != Some("anime.nexus") {
            return Err(Error::Blocked);
        }
        let path = u.path().to_ascii_lowercase();
        if ["/watch/", "/series/", "/login/", "/account/"]
            .iter()
            .any(|prefix| path.starts_with(prefix))
        {
            return Err(Error::Offer);
        }
        Ok(())
    }
}
impl Adapter for Library {
    fn name(&self) -> &'static str {
        "local"
    }
    fn validate(&self, u: &Url) -> Result<()> {
        self.local(u).map(|_| ())
    }
    fn local(&self, u: &Url) -> Result<PathBuf> {
        if u.scheme() != "file" || u.host().is_some() {
            return Err(Error::Blocked);
        }
        let path = u.to_file_path().map_err(|_| Error::Blocked)?;
        if !path.starts_with(&self.root) {
            return Err(Error::Blocked);
        }
        let resolved = fs::canonicalize(&path)?;
        if path != resolved
            || !resolved.starts_with(&self.root)
            || !fs::symlink_metadata(&resolved)?.is_file()
        {
            return Err(Error::Blocked);
        }
        Ok(resolved)
    }
}

pub(super) struct Source {
    pub url: Url,
    adapter: Box<dyn Adapter>,
}
impl Source {
    pub fn open(input: &str) -> Result<Self> {
        if input.is_empty() || input.len() > 4096 || input.chars().any(char::is_control) {
            return Err(Error::Invalid);
        }
        let path = Path::new(input);
        let (url, adapter): (Url, Box<dyn Adapter>) = if path.is_absolute() {
            let file = fs::canonicalize(path)?;
            let root = file.parent().ok_or(Error::Blocked)?.to_owned();
            let url = Url::from_file_path(file).map_err(|_| Error::Blocked)?;
            (url, Box::new(Library { root }))
        } else {
            let url = network::validate_url(input)?;
            if url.as_str() != input || url.scheme() != "https" {
                return Err(Error::Blocked);
            }
            let adapter: Box<dyn Adapter> = if url.host_str() == Some("anime.nexus") {
                Box::new(Nexus)
            } else {
                Box::new(Public {
                    origin: url.origin(),
                })
            };
            (url, adapter)
        };
        let src = Self { url, adapter };
        src.check(&src.url)?;
        Ok(src)
    }
    pub fn name(&self) -> &'static str {
        self.adapter.name()
    }
    pub fn remote(&self) -> bool {
        self.url.scheme() == "https"
    }
    pub fn kind(&self) -> Result<&'static str> {
        Ok(match extension(&self.url).as_str() {
            "m3u8" => "hls",
            "mpd" => "dash",
            "mp4" | "m4v" | "mov" | "mkv" | "webm" | "ts" => "file",
            // Mirror the public catalogue's explicit, extensionless download
            // routes. file_revision must still observe a typed video response.
            "" if self.name() == "anime.nexus" && public_download(self.url.path()) => "file",
            _ => return Err(Error::Offer),
        })
    }
    pub fn check(&self, u: &Url) -> Result<()> {
        if u.as_str().len() > 4096
            || u.query().is_some()
            || u.fragment().is_some()
            || !u.username().is_empty()
            || u.password().is_some()
        {
            return Err(Error::Blocked);
        }
        self.adapter.validate(u)
    }
    pub fn join(&self, base: &Url, s: &str) -> Result<Url> {
        if s.is_empty()
            || s.len() > 2048
            || s.contains(['\\', '?', '#', '@'])
            || s.chars().any(char::is_control)
        {
            return Err(Error::Blocked);
        }
        let url = base.join(s).map_err(|_| Error::Blocked)?;
        self.check(&url)?;
        Ok(url)
    }
    pub fn local(&self, u: &Url) -> Result<PathBuf> {
        self.adapter.local(u)
    }
    pub async fn fetch(
        &self,
        u: &Url,
        range: Option<(u64, u64)>,
        tag: Option<&str>,
    ) -> Result<Fetched> {
        self.check(u)?;
        if !self.remote() {
            return Err(Error::Blocked);
        }
        #[cfg(feature = "bench-fixtures")]
        let url = {
            let test = crate::fixture::address().ok_or(Error::Blocked)?;
            Url::parse(&format!("http://{test}{}", u.path())).map_err(|_| Error::Blocked)?
        };
        #[cfg(not(feature = "bench-fixtures"))]
        let url = u.clone();
        let data = Connections::shared().exact(url, range, tag).await?;
        let resp = &data.response;
        if resp
            .headers()
            .get_all("content-encoding")
            .iter()
            .any(|v| !v.as_bytes().eq_ignore_ascii_case(b"identity"))
        {
            return Err(Error::Unsupported);
        }
        match resp.status() {
            StatusCode::NOT_MODIFIED if tag.is_some() => (),
            StatusCode::OK if range.is_none() => (),
            StatusCode::OK => return Err(Error::RangeIgnored),
            StatusCode::PARTIAL_CONTENT if range.is_some() => (),
            StatusCode::UNAUTHORIZED
            | StatusCode::FORBIDDEN
            | StatusCode::TOO_MANY_REQUESTS
            | StatusCode::PAYMENT_REQUIRED
            | StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS => return Err(Error::Restricted),
            status if status.is_redirection() => return Err(Error::Blocked),
            status if status.is_success() => return Err(Error::Integrity),
            _ => return Err(Error::Network),
        }
        Ok(data)
    }
    pub async fn manifest(&self, u: &Url) -> Result<String> {
        self.check(u)?;
        let bytes = if self.remote() {
            let response = self.fetch(u, None, None).await?.response;
            network::read_limited(response, MANIFEST_LIMIT).await?
        } else {
            use tokio::io::AsyncReadExt;
            let mut bytes = vec![];
            tokio::fs::File::open(self.local(u)?)
                .await?
                .take(MANIFEST_LIMIT + 1)
                .read_to_end(&mut bytes)
                .await?;
            if bytes.len() as u64 > MANIFEST_LIMIT {
                return Err(Error::Limit);
            }
            bytes
        };
        String::from_utf8(bytes).map_err(|_| Error::Unsupported)
    }
}
fn public_download(path: &str) -> bool {
    let Some(rest) = path
        .strip_prefix("/download/")
        .or_else(|| path.strip_prefix("/downloads/"))
    else {
        return false;
    };
    rest.rsplit('/').next().is_some_and(|id| !id.contains('.'))
        && rest.split('/').all(|piece| {
            (1..=320).contains(&piece.len())
                && piece
                    .bytes()
                    .all(|v| v.is_ascii_alphanumeric() || b"._~-".contains(&v))
        })
}

pub(super) fn extension(url: &Url) -> String {
    Path::new(url.path())
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}
pub(super) fn strong_tag(response: &Response) -> Option<&str> {
    let mut tags = response.headers().get_all("etag").iter();
    let tag = tags.next()?.to_str().ok()?;
    (tags.next().is_none() && valid_tag(tag)).then_some(tag)
}
pub(super) fn valid_tag(tag: &str) -> bool {
    tag.len() >= 2
        && tag.len() <= 256
        && tag.starts_with('"')
        && tag.ends_with('"')
        && tag[1..tag.len() - 1]
            .bytes()
            .all(|b| b == 0x21 || (0x23..=0x7e).contains(&b))
}
pub(super) fn video_type(response: &Response) -> Result<(String, &'static str)> {
    let mut values = response.headers().get_all("content-type").iter();
    let mime = values
        .next()
        .and_then(|v| v.to_str().ok())
        .filter(|_| values.next().is_none())
        .ok_or(Error::Offer)?
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let suffix = match mime.as_str() {
        "video/mp4" | "video/quicktime" | "video/x-m4v" => "mp4",
        "video/webm" | "video/x-matroska" => "mkv",
        "video/mp2t" => "ts",
        _ => return Err(Error::Offer),
    };
    Ok((mime, suffix))
}
pub(super) fn file_revision(u: &Url, response: &Response) -> Result<String> {
    let (mime, container) = video_type(response)?;
    match (extension(u).as_str(), container) {
        ("mp4" | "m4v" | "mov", "mp4") | ("mkv" | "webm", "mkv") | ("ts", "ts") => (),
        ("", _) if u.host_str() == Some("anime.nexus") && public_download(u.path()) => (),
        _ => return Err(Error::Offer),
    }
    let size = response.content_length().ok_or(Error::Integrity)?;
    if !(256..=MAX_BYTES).contains(&size) {
        return Err(Error::Limit);
    }
    let mut data = format!("{mime}\x00{size}").into_bytes();
    for key in ["etag", "last-modified"] {
        data.push(0);
        if let Some(v) = response.headers().get(key) {
            data.extend_from_slice(v.as_bytes())
        }
    }
    Ok(version(u, &data))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extensionless_files_are_limited_to_public_catalogue_routes() {
        for url in [
            "https://anime.nexus/download/123",
            "https://anime.nexus/downloads/s2/id-2",
        ] {
            assert_eq!(Source::open(url).unwrap().kind().unwrap(), "file");
        }
        for url in [
            "https://example.org/download/123",
            "https://anime.nexus/downloads/",
            "https://anime.nexus/downloads//x",
            "https://anime.nexus/downloads/.hidden",
            "https://anime.nexus/downloads/test.html",
            "https://anime.nexus/play/123",
        ] {
            assert!(
                Source::open(url).and_then(|src| src.kind()).is_err(),
                "{url}"
            );
        }
    }
    #[test]
    fn links_never_switch_provider() {
        for url in [
            "http://host.com/movie.mp4",
            "https://user@host.com/movie.mp4",
            "https://127.0.0.1/v.mpd",
            "https://host.com/v.mp4?session=1",
            "file:///tmp/file.mpd",
            "https://host.com/v.mp4#part",
            "https://anime.nexus/watch/xyz",
        ] {
            assert!(Source::open(url).is_err(), "{url}");
        }
        let src = Source::open("https://anime.nexus/downloads/episode.m3u8").unwrap();
        assert_eq!(src.name(), "anime.nexus");
        assert_eq!(src.kind().unwrap(), "hls");
        for s in [
            "//other.com/m.ts",
            "file:///media.ts",
            "/watch/test.mp4",
            "http://anime.nexus/un.mp4",
            "/m.ts?e=1",
            "/m%00.ts",
        ] {
            assert!(src.join(&src.url, s).is_err(), "{s}");
        }
        assert!(src.join(&src.url, "parts/m.ts").is_ok());
    }
}
