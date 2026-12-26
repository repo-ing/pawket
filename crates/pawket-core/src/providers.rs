//! Recognises well-known sites Pawket can't open by itself, so people get told
//! what to install, or that it isn't supported, instead of "no files found".

use url::Url;

/// How to get FFmpeg on this system, as the start of a sentence.
pub(crate) const GET_FFMPEG: &str = if cfg!(target_os = "macos") {
    "Run “brew install ffmpeg” in a terminal"
} else if cfg!(windows) {
    "Run “winget install Gyan.FFmpeg” in a terminal"
} else {
    "Install it with your package manager"
};

/// The same for everything YouTube and most other sites need.
const GET_YTDLP: &str = if cfg!(target_os = "macos") {
    "Run “brew install ffmpeg yt-dlp deno” in a terminal"
} else if cfg!(windows) {
    "Run “winget install Gyan.FFmpeg yt-dlp.yt-dlp DenoLand.Deno” in a terminal"
} else {
    "Install FFmpeg with your package manager and run “pipx install yt-dlp”"
};

fn ytdlp_opens(name: &str) -> bool {
    matches!(name, "YouTube" | "TikTok")
}

/// Name of the site this URL is on, if Pawket can only open it with yt-dlp.
pub(crate) fn needs_ytdlp(url: &Url) -> Option<&'static str> {
    unsupported_provider(url).filter(|name| ytdlp_opens(name))
}

/// What to say about a link to `name`, one of the sites below.
pub(crate) fn unsupported_words(name: &str) -> String {
    if ytdlp_opens(name) {
        format!("{name} links need yt-dlp, which isn’t on this computer. {GET_YTDLP}, then start Pawket again.")
    } else {
        format!("{name} links don’t work with Pawket yet. X posts, direct file links and ordinary web pages do.")
    }
}

/// Hosts with no adapter of our own, mapped to the name shown to users.
const UNSUPPORTED: [(&str, &str); 6] = [
    ("youtube.com", "YouTube"),
    ("youtu.be", "YouTube"),
    ("youtube-nocookie.com", "YouTube"),
    ("tiktok.com", "TikTok"),
    ("x.com", "X profile, search and non-post"),
    ("twitter.com", "X profile, search and non-post"),
];

/// True when `host` is `domain` or one of its subdomains.
pub fn host_matches(host: &str, domain: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host == domain || host.ends_with(&format!(".{domain}"))
}

/// Name of the unsupported provider for this URL, if it is one.
/// Call after the X post matcher: X *posts* are supported.
pub fn unsupported_provider(url: &Url) -> Option<&'static str> {
    let host = url.host_str()?;
    UNSUPPORTED
        .iter()
        .find(|(domain, _)| host_matches(host, domain))
        .map(|(_, name)| *name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider(input: &str) -> Option<&'static str> {
        unsupported_provider(&Url::parse(input).unwrap())
    }

    #[test]
    fn names_unsupported_social_sites() {
        assert_eq!(
            provider("https://www.youtube.com/watch?v=aqz-KE-bpKQ"),
            Some("YouTube")
        );
        assert_eq!(provider("https://youtu.be/aqz-KE-bpKQ"), Some("YouTube"));
        assert_eq!(provider("https://m.youtube.com/shorts/x"), Some("YouTube"));
        assert_eq!(
            provider("https://www.tiktok.com/@a/video/1"),
            Some("TikTok")
        );
        assert_eq!(provider("https://vm.tiktok.com/abc/"), Some("TikTok"));
        assert!(provider("https://x.com/NASA").is_some());
    }

    #[test]
    fn says_what_to_install_for_sites_yt_dlp_opens() {
        let words = crate::PawketError::UnsupportedProvider("YouTube").to_string();
        assert!(
            words.starts_with("YouTube links need yt-dlp, which isn’t on this computer. "),
            "{words}"
        );
        assert!(words.contains(" install "), "{words}");
        assert!(words.ends_with(", then start Pawket again."), "{words}");
        let profile = provider("https://x.com/NASA").unwrap();
        let words = crate::PawketError::UnsupportedProvider(profile).to_string();
        assert!(!words.contains("yt-dlp"), "{words}");
        let words = crate::PawketError::ConverterUnavailable.to_string();
        assert!(words.starts_with("This needs FFmpeg, "), "{words}");
    }

    #[tokio::test]
    async fn an_mp3_asks_for_everything_it_needs_at_once() {
        let engine = crate::Engine::new().unwrap();
        for (link, code) in [
            ("https://youtu.be/aqz-KE-bpKQ", "unsupported_provider"),
            // An X post needs only FFmpeg for its sound.
            ("https://x.com/NASA/status/1", "converter_unavailable"),
            ("https://example.com/a.mp4", "converter_unavailable"),
        ] {
            let error = engine.mp3_selection(link).await.unwrap_err();
            assert_eq!(error.code(), code, "{link}");
        }
    }

    #[test]
    fn does_not_match_lookalike_domains() {
        assert_eq!(provider("https://notyoutube.com/watch"), None);
        assert_eq!(provider("https://youtube.com.evil.example/watch"), None);
        assert_eq!(provider("https://upload.wikimedia.org/a.webm"), None);
    }
}
