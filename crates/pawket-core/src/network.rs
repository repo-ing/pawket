use crate::{PawketError, Result};
use futures_util::StreamExt;
use reqwest::header::LOCATION;
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{Arc, LazyLock, Mutex, OnceLock},
    time::{Duration, Instant},
};
use url::{Host, Url};

const MAX_REDIRECTS: usize = 5;

/// A connection gets `connect` to open and may then go `idle` without
/// sending a byte, however long the whole transfer takes, so a large file on
/// a slow link finishes while a stalled server is dropped.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Timeouts {
    pub connect: Duration,
    pub idle: Duration,
}

/// Pages, JSON, playlists and captions are small and capped in size, so a
/// whole read of one (`read_limited`) also has this overall limit.
const SMALL_READ_LIMIT: Duration = Duration::from_secs(180);

pub(crate) const TIMEOUTS: Timeouts = Timeouts {
    connect: Duration::from_secs(15),
    idle: Duration::from_secs(30),
};

pub fn validate_url(input: &str) -> Result<Url> {
    if input.len() > 8192 || input.chars().any(|c| c.is_control()) {
        return Err(PawketError::InvalidUrl);
    }
    let mut url = Url::parse(input.trim()).map_err(|_| PawketError::InvalidUrl)?;
    // Benchmark builds only; see `fixture`.
    #[cfg(any(test, feature = "bench-fixtures"))]
    if crate::fixture::address_for(&url).is_some() {
        url.set_fragment(None);
        return Ok(url);
    }
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return Err(PawketError::InvalidUrl);
    }
    if url.port().is_some_and(|p| p != 443) {
        return Err(PawketError::BlockedAddress);
    }
    match url.host() {
        Some(Host::Ipv4(ip)) if public_v4(ip) => {}
        Some(Host::Ipv6(ip)) if public_v6(ip) => {}
        Some(Host::Domain(host)) if public_hostname(host) => {}
        _ => return Err(PawketError::BlockedAddress),
    }
    url.set_fragment(None);
    Ok(url)
}

fn public_hostname(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if !host.contains('.') {
        return false;
    }
    ![
        "localhost",
        "local",
        "internal",
        "invalid",
        "test",
        "example",
        "onion",
        "home.arpa",
    ]
    .iter()
    .any(|suffix| host == *suffix || host.ends_with(&format!(".{suffix}")))
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    // Reject non-global ranges including shared space, documentation,
    // benchmarking, multicast and address space reserved for future use.
    !(a == 0
        || a == 10
        || a == 127
        || a >= 224
        || (a == 100 && (64..=127).contains(&b))
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 168)
        || (a == 192 && b == 0 && c == 0)
        || (a == 192 && b == 0 && c == 2)
        || (a == 192 && b == 88 && c == 99)
        || (a == 198 && (b == 18 || b == 19))
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113))
}

fn public_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    // Only global unicast 2000::/3; reject documentation and transition
    // mechanisms which can embed otherwise-blocked IPv4 destinations.
    (s[0] & 0xe000) == 0x2000
        && s[0] != 0x2002
        && !(s[0] == 0x2001 && s[1] < 0x0200)
        && !(s[0] == 0x2001 && s[1] == 0x0db8)
        && !(s[0] == 0x3fff && (s[1] & 0xf000) == 0)
}

pub(crate) fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => public_v4(ip),
        IpAddr::V6(ip) => public_v6(ip),
    }
}

async fn addresses(url: &Url) -> Result<Vec<SocketAddr>> {
    #[cfg(any(test, feature = "bench-fixtures"))]
    if let Some(fixture) = crate::fixture::address_for(url) {
        return Ok(vec![fixture]);
    }
    let host = url.host_str().ok_or(PawketError::InvalidUrl)?;
    let addresses: Vec<SocketAddr> = match url.host() {
        Some(Host::Ipv4(ip)) => vec![SocketAddr::new(IpAddr::V4(ip), 443)],
        Some(Host::Ipv6(ip)) => vec![SocketAddr::new(IpAddr::V6(ip), 443)],
        _ => tokio::time::timeout(
            Duration::from_secs(10),
            tokio::net::lookup_host((host, 443)),
        )
        .await
        .map_err(|_| PawketError::Network("DNS lookup timed out".into()))?
        .map_err(|_| PawketError::Network("DNS lookup failed".into()))?
        .collect(),
    };
    if addresses.is_empty() {
        return Err(PawketError::Network("No address found".into()));
    }
    if addresses.iter().any(|a| !is_public_ip(a.ip())) {
        return Err(PawketError::BlockedAddress);
    }
    Ok(addresses)
}

/// The host's addresses, failing unless every one of them is public.
pub(crate) async fn public_addresses(url: &Url) -> Result<Vec<SocketAddr>> {
    addresses(url).await
}

pub async fn fetch(url: Url) -> Result<(Url, reqwest::Response)> {
    fetch_scoped(url, |_| true).await
}

/// Apply a provider's provenance rules before every request, including redirects.
pub async fn fetch_scoped(url: Url, allowed: fn(&Url) -> bool) -> Result<(Url, reqwest::Response)> {
    let fetched = Connections::shared().fetch(url, allowed).await?;
    Ok((fetched.url, fetched.response))
}

/// Like `fetch_scoped`, naming in the `Origin` header the page that asks.
/// Every host in `allowed` gets to see it.
pub(crate) async fn fetch_from(
    url: Url,
    origin: &'static str,
    allowed: fn(&Url) -> bool,
) -> Result<reqwest::Response> {
    let fetched = Connections::shared()
        .send(url, allowed, None, false, Some(origin))
        .await?;
    Ok(fetched.response)
}

/// How long a host's checked addresses, and the connections open to them,
/// are reused before the host is looked up and checked again.
const REUSE_FOR: Duration = Duration::from_secs(120);

/// A response, where it finally came from, and the client pinned to that host.
pub(crate) struct Fetched {
    pub url: Url,
    pub response: reqwest::Response,
    pub pinned: Pinned,
    /// When the response's head arrived, so a reader can tell the body's
    /// rate from data that waited in buffers.
    pub arrived: std::time::Instant,
}

/// One HTTP client per host, so a look-up and the download after it share
/// connections and TLS sessions. Each client resolves only its own host,
/// and only to the addresses that were checked for it.
pub(crate) struct Connections {
    timeouts: Timeouts,
    reuse_for: Duration,
    hosts: Mutex<HashMap<(String, u16), Pinned>>,
}

impl Connections {
    pub(crate) fn new(timeouts: Timeouts, reuse_for: Duration) -> Self {
        Self {
            timeouts,
            reuse_for,
            hosts: Mutex::new(HashMap::new()),
        }
    }

    pub(crate) fn shared() -> &'static Self {
        static SHARED: LazyLock<Connections> =
            LazyLock::new(|| Connections::new(TIMEOUTS, REUSE_FOR));
        &SHARED
    }

    /// The client for `url`'s host. Within `reuse_for` of the host's check
    /// it is the same client; after that the host is resolved, every address
    /// checked, and a new client pinned to them.
    pub(crate) async fn pinned(&self, url: &Url) -> Result<Pinned> {
        let host = url
            .host_str()
            .ok_or(PawketError::InvalidUrl)?
            .to_ascii_lowercase();
        let key = (host.clone(), url.port_or_known_default().unwrap_or(443));
        if let Some(pinned) = self.hosts().get(&key).filter(|pinned| self.fresh(pinned)) {
            return Ok(pinned.clone());
        }
        let pinned = Pinned::new(&host, addresses(url).await?.into(), self.timeouts)?;
        let mut hosts = self.hosts();
        hosts.retain(|_, entry| self.fresh(entry));
        hosts.insert(key, pinned.clone());
        Ok(pinned)
    }

    fn fresh(&self, pinned: &Pinned) -> bool {
        pinned.checked.elapsed() < self.reuse_for
    }

    fn hosts(&self) -> std::sync::MutexGuard<'_, HashMap<(String, u16), Pinned>> {
        self.hosts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// GET `url`, checking it and every redirect hop against the address
    /// rules and `allowed` before any connection is made.
    pub(crate) async fn fetch(&self, url: Url, allowed: fn(&Url) -> bool) -> Result<Fetched> {
        self.get(url, allowed, None, false).await
    }

    /// One exact GET for a validated media resource. Do not follow redirects.
    /// The episode cache may revalidate a strong ETag but never sends cookies,
    /// platform credentials or page-controlled HTTP headers.
    pub(crate) async fn exact(
        &self,
        url: Url,
        range: Option<(u64, u64)>,
        cached_etag: Option<&str>,
    ) -> Result<Fetched> {
        refuse_proxies()?;
        let url = validate_url(url.as_str())?;
        let pinned = self.pinned(&url).await?;
        let mut request = pinned.client.get(url.clone());
        if let Some((first, last)) = range {
            request = request.header(reqwest::header::RANGE, format!("bytes={first}-{last}"));
        }
        if let Some(tag) = cached_etag {
            request = request.header(reqwest::header::IF_NONE_MATCH, tag);
        }
        let response = request.send().await?;
        Ok(Fetched {
            url,
            response,
            pinned,
            arrived: Instant::now(),
        })
    }

    /// Like `fetch`, for bytes `first..=last` of `url` when `range` is
    /// given. With `separate`, the request goes over a connection of its
    /// own (HTTP/1.1), as one of several fetched side by side; see
    /// `Pinned::parts_client`.
    pub(crate) async fn get(
        &self,
        url: Url,
        allowed: fn(&Url) -> bool,
        range: Option<(u64, u64)>,
        separate: bool,
    ) -> Result<Fetched> {
        self.send(url, allowed, range, separate, None).await
    }

    async fn send(
        &self,
        mut url: Url,
        allowed: fn(&Url) -> bool,
        range: Option<(u64, u64)>,
        separate: bool,
        origin: Option<&'static str>,
    ) -> Result<Fetched> {
        refuse_proxies()?;
        for redirects in 0..=MAX_REDIRECTS {
            url = validate_url(url.as_str())?;
            if !allowed(&url) {
                return Err(PawketError::BlockedAddress);
            }
            let pinned = self.pinned(&url).await?;
            let client = if separate {
                pinned.separate_client()?
            } else {
                pinned.client.clone()
            };
            let mut request = client.get(url.clone());
            if let Some((first, last)) = range {
                request = request.header(reqwest::header::RANGE, format!("bytes={first}-{last}"));
            }
            if let Some(origin) = origin {
                request = request.header(reqwest::header::ORIGIN, origin);
            }
            let response = request.send().await?;
            if response.status().is_redirection() {
                if redirects == MAX_REDIRECTS {
                    return Err(PawketError::RedirectLimit);
                }
                url = redirect_target(&url, &response)?;
                continue;
            }
            if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
                return Err(PawketError::RateLimited);
            }
            if !response.status().is_success() {
                return Err(PawketError::Http(response.status().as_u16()));
            }
            return Ok(Fetched {
                url,
                response,
                pinned,
                arrived: std::time::Instant::now(),
            });
        }
        Err(PawketError::RedirectLimit)
    }
}

/// Never silently bypass an operator-configured outbound proxy. The direct
/// transport is safe only when direct egress is permitted.
fn refuse_proxies() -> Result<()> {
    let configured = [
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
        "HTTP_PROXY",
        "http_proxy",
    ]
    .iter()
    .any(|key| std::env::var(key).is_ok_and(|value| !value.trim().is_empty()));
    if configured {
        return Err(PawketError::ProxyUnsupported);
    }
    Ok(())
}

/// Where a redirect points, checked like any link the user gives.
pub(crate) fn redirect_target(from: &Url, response: &reqwest::Response) -> Result<Url> {
    let location = response
        .headers()
        .get(LOCATION)
        .and_then(|value| value.to_str().ok())
        .ok_or(PawketError::InvalidUrl)?;
    validate_url(
        from.join(location)
            .map_err(|_| PawketError::InvalidUrl)?
            .as_str(),
    )
}

/// An HTTP client for one host that can reach only the addresses checked
/// for it. Proxies are never used: a proxy would resolve the name itself
/// and undo the pin. Redirects are not followed; `Connections::fetch`
/// checks each hop.
#[derive(Clone)]
pub(crate) struct Pinned {
    client: reqwest::Client,
    /// Built on first use and shared while the host's check is fresh.
    separate: Arc<OnceLock<reqwest::Client>>,
    host: Arc<str>,
    addresses: Arc<[SocketAddr]>,
    timeouts: Timeouts,
    checked: Instant,
}

impl Pinned {
    pub(crate) fn new(
        host: &str,
        addresses: Arc<[SocketAddr]>,
        timeouts: Timeouts,
    ) -> Result<Self> {
        let host: Arc<str> = host.to_ascii_lowercase().into();
        Ok(Self {
            client: pinned_client(&host, &addresses, timeouts).build()?,
            separate: Arc::default(),
            host,
            addresses,
            timeouts,
            checked: Instant::now(),
        })
    }

    /// A client for the parts of one download, pinned to the same checked
    /// addresses. It speaks HTTP/1.1 only, so each part gets its own
    /// connection: parts multiplexed over one HTTP/2 connection would share
    /// that connection's speed, which is the limit parts exist to get past.
    pub(crate) fn parts_client(&self) -> Result<reqwest::Client> {
        Ok(pinned_client(&self.host, &self.addresses, self.timeouts)
            .http1_only()
            .build()?)
    }

    /// One `parts_client` for the host, kept so that requests made one
    /// after another reuse its connections.
    fn separate_client(&self) -> Result<reqwest::Client> {
        if let Some(client) = self.separate.get() {
            return Ok(client.clone());
        }
        let client = self.parts_client()?;
        Ok(self.separate.get_or_init(|| client).clone())
    }
}

fn pinned_client(
    host: &Arc<str>,
    addresses: &Arc<[SocketAddr]>,
    timeouts: Timeouts,
) -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .no_proxy()
        .dns_resolver(Arc::new(PinnedResolver {
            host: host.clone(),
            addresses: addresses.clone(),
        }))
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(timeouts.connect)
        .read_timeout(timeouts.idle)
        .user_agent(concat!(
            "Pawket/",
            env!("CARGO_PKG_VERSION"),
            " (Rust media client)"
        ))
}

/// Answers for one name only, with the addresses checked for it; any other
/// name fails rather than reaching the system resolver.
struct PinnedResolver {
    host: Arc<str>,
    addresses: Arc<[SocketAddr]>,
}

impl reqwest::dns::Resolve for PinnedResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let answer: std::result::Result<
            reqwest::dns::Addrs,
            Box<dyn std::error::Error + Send + Sync>,
        > = if name
            .as_str()
            .trim_end_matches('.')
            .eq_ignore_ascii_case(&self.host)
        {
            let addresses = self.addresses.clone();
            Ok(Box::new((0..addresses.len()).map(move |at| addresses[at])))
        } else {
            Err("this connection is pinned to another host".into())
        };
        Box::pin(std::future::ready(answer))
    }
}

/// Read a whole response body, failing once it exceeds `limit` bytes.
pub async fn read_limited(response: reqwest::Response, limit: u64) -> Result<Vec<u8>> {
    tokio::time::timeout(SMALL_READ_LIMIT, read_capped(response, limit))
        .await
        .map_err(|_| PawketError::Network("the site took too long to answer".into()))?
}

async fn read_capped(response: reqwest::Response, limit: u64) -> Result<Vec<u8>> {
    if response.content_length().is_some_and(|n| n > limit) {
        return Err(PawketError::TooLarge { limit });
    }
    let mut data = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(next) = stream.next().await {
        let chunk = next?;
        if (data.len() as u64).saturating_add(chunk.len() as u64) > limit {
            return Err(PawketError::TooLarge { limit });
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testserver::{pattern, Reply, TestServer};
    use std::time::Instant;

    const QUICK: Timeouts = Timeouts {
        connect: Duration::from_secs(2),
        idle: Duration::from_millis(300),
    };

    fn quick() -> Connections {
        Connections::new(QUICK, REUSE_FOR)
    }

    async fn body(fetched: Fetched) -> Vec<u8> {
        read_limited(fetched.response, 1 << 24).await.unwrap()
    }

    #[tokio::test]
    async fn only_a_request_that_names_its_page_sends_an_origin() {
        let server = TestServer::start(|_: &_| Reply::ok(b"{}".to_vec())).await;
        let connections = quick();
        for origin in [None, Some("https://embed.example")] {
            connections
                .send(server.url("/post"), |_| true, None, false, origin)
                .await
                .unwrap();
        }
        let sent: Vec<Option<String>> = server
            .requests()
            .iter()
            .map(|request| request.header("origin").map(str::to_owned))
            .collect();
        assert_eq!(sent, [None, Some("https://embed.example".to_owned())]);
    }

    #[tokio::test]
    async fn a_look_up_and_the_download_after_it_share_one_connection() {
        let data = pattern(100_000);
        let served = data.clone();
        let server =
            TestServer::start(move |request| Reply::file(request, &served, "\"v1\"")).await;
        let connections = quick();
        for _ in 0..2 {
            let fetched = connections
                .fetch(server.url("/clip.mp4"), |_| true)
                .await
                .unwrap();
            assert_eq!(body(fetched).await, data);
        }
        assert_eq!(server.connections(), 1);
        assert_eq!(server.requests().len(), 2);
    }

    #[tokio::test]
    async fn reuse_ends_and_the_host_is_checked_again() {
        let server = TestServer::start(|_| Reply::ok(b"media".to_vec())).await;
        let connections = Connections::new(QUICK, Duration::ZERO);
        for _ in 0..2 {
            let fetched = connections
                .fetch(server.url("/a.mp4"), |_| true)
                .await
                .unwrap();
            assert_eq!(body(fetched).await, b"media");
        }
        assert_eq!(server.connections(), 2);
    }

    #[tokio::test]
    async fn a_pinned_client_resolves_only_its_own_host_to_the_checked_addresses() {
        let server = TestServer::start(|_| Reply::ok(b"media".to_vec())).await;
        let checked: Arc<[SocketAddr]> =
            vec![SocketAddr::from(([127, 0, 0, 1], server.port))].into();
        let pinned = Pinned::new("media.example", checked, QUICK).unwrap();
        let mine = format!("http://media.example:{}/a.mp4", server.port);
        let response = pinned.client.get(&mine).send().await.unwrap();
        assert_eq!(response.bytes().await.unwrap().as_ref(), b"media");
        for other in ["other.example", "localhost", "media.example.evil.test"] {
            let theirs = format!("http://{other}:{}/a.mp4", server.port);
            assert!(
                pinned.client.get(&theirs).send().await.is_err(),
                "reached {other}"
            );
        }
        assert_eq!(server.connections(), 1);
    }

    #[tokio::test]
    async fn every_redirect_hop_is_still_checked() {
        let forbidden = TestServer::forbidden().await;
        let plain = format!("http://127.0.0.1:{}/secret", forbidden.port);
        let secure = format!("https://127.0.0.1:{}/secret", forbidden.port);
        let next = TestServer::start(|_| Reply::ok(b"media".to_vec())).await;
        let onward = next.url("/clip.mp4").to_string();
        let server = TestServer::start(move |request| match request.path.as_str() {
            "/plain" => Reply::redirect(&plain),
            "/secure" => Reply::redirect(&secure),
            "/metadata" => Reply::redirect("https://169.254.169.254/latest"),
            _ => Reply::redirect(&onward),
        })
        .await;
        let connections = quick();
        let fetched = connections
            .fetch(server.url("/public"), |_| true)
            .await
            .unwrap();
        assert_eq!(fetched.url, next.url("/clip.mp4"));
        assert_eq!(body(fetched).await, b"media");
        for path in ["/plain", "/secure", "/metadata"] {
            let error = connections
                .fetch(server.url(path), |_| true)
                .await
                .err()
                .unwrap();
            assert!(
                matches!(error, PawketError::BlockedAddress | PawketError::InvalidUrl),
                "{path}: {error:?}"
            );
        }
        assert_eq!(forbidden.connections(), 0);
    }

    #[tokio::test]
    async fn a_slow_but_steady_body_is_not_cut_off() {
        let body = pattern(40 * 1024);
        let sent = body.clone();
        // 20 writes 60 ms apart: about four times the idle limit in all.
        let server = TestServer::start(move |_| Reply {
            chunk: Some((2048, Duration::from_millis(60))),
            ..Reply::ok(sent.clone())
        })
        .await;
        let started = Instant::now();
        let response = quick()
            .fetch(server.url("/slow.mp4"), |_| true)
            .await
            .unwrap()
            .response;
        assert_eq!(read_limited(response, 1 << 20).await.unwrap(), body);
        assert!(started.elapsed() > QUICK.idle * 3);
    }

    #[tokio::test]
    async fn a_body_that_stops_arriving_times_out() {
        let server = TestServer::start(|_| Reply {
            stall: Some((4096, Duration::from_secs(5))),
            ..Reply::ok(pattern(64 * 1024))
        })
        .await;
        let started = Instant::now();
        let response = quick()
            .fetch(server.url("/stall.mp4"), |_| true)
            .await
            .unwrap()
            .response;
        let error = read_limited(response, 1 << 20).await.unwrap_err();
        assert!(matches!(error, PawketError::Network(_)), "{error:?}");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
    }

    #[tokio::test]
    async fn a_server_that_never_answers_times_out() {
        let server = TestServer::start(|_| Reply {
            silence: Some(Duration::from_secs(5)),
            ..Reply::default()
        })
        .await;
        let started = Instant::now();
        let error = quick()
            .fetch(server.url("/quiet.mp4"), |_| true)
            .await
            .err()
            .unwrap();
        assert!(matches!(error, PawketError::Network(_)), "{error:?}");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn rejects_untrusted_schemes_credentials_and_ports() {
        for input in [
            "file:///etc/passwd",
            "http://example.com/file.mp4",
            "ftp://example.com/a",
            "https://u:p@example.com/a",
            "https://example.com:8080/a",
            "javascript:alert(1)",
            "https://example.com/a\nb",
        ] {
            assert!(validate_url(input).is_err(), "accepted {input}");
        }
    }

    #[test]
    fn blocks_private_literal_encodings_and_special_names() {
        for input in [
            "https://127.0.0.1/a",
            "https://2130706433/a",
            "https://0x7f000001/a",
            "https://10.0.0.1/a",
            "https://169.254.169.254/a",
            "https://100.64.0.1/a",
            "https://192.168.1.1/a",
            "https://[::1]/a",
            "https://[::ffff:127.0.0.1]/a",
            "https://[fc00::1]/a",
            "https://[fe80::1]/a",
            "https://localhost./a",
            "https://service.internal/a",
            "https://printer.local/a",
            "https://intranet/a",
        ] {
            assert!(validate_url(input).is_err(), "accepted {input}");
        }
    }

    #[test]
    fn allows_public_https_and_normalizes_fragment() {
        let url = validate_url(" https://example.com:443/clip.mp4?token=x#fragment ").unwrap();
        assert_eq!(url.as_str(), "https://example.com/clip.mp4?token=x");
        assert!(validate_url("https://8.8.8.8/media.mp4").is_ok());
        assert!(validate_url("https://[2606:4700:4700::1111]/media.mp4").is_ok());
    }

    #[test]
    fn rejects_reserved_ipv4_and_ipv6_ranges() {
        for addr in [
            "0.0.0.0",
            "224.0.0.1",
            "240.0.0.1",
            "192.0.2.10",
            "198.18.0.1",
            "203.0.113.1",
            "2001:db8::1",
            "2002:7f00:1::",
            "64:ff9b::7f00:1",
            "3fff::1",
        ] {
            assert!(!is_public_ip(addr.parse().unwrap()), "accepted {addr}");
        }
    }
}
