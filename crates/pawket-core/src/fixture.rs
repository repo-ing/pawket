//! Benchmark builds only: one local media server Pawket may read from.
//!
//! Compiled in with `--features bench-fixtures`, which release builds never
//! enable. Even then nothing changes unless `PAWKET_BENCH_FIXTURE_ORIGIN`
//! names exactly one plain-HTTP origin on 127.0.0.1 with an explicit port,
//! such as `http://127.0.0.1:8123`. `benchmarks/bench.py --local` serves its
//! generated media there, so the comparison with yt-dlp runs offline.
//! Every other address keeps Pawket's public-HTTPS rules. Unit tests use the
//! same hook for their own local servers (`test_origins`).

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::OnceLock;
use url::{Host, Url};

pub(crate) const VARIABLE: &str = "PAWKET_BENCH_FIXTURE_ORIGIN";

/// The fixture server named by the environment, read once per process.
pub(crate) fn address() -> Option<SocketAddr> {
    static ADDRESS: OnceLock<Option<SocketAddr>> = OnceLock::new();
    *ADDRESS.get_or_init(|| std::env::var(VARIABLE).ok().as_deref().and_then(parse))
}

/// `http://127.0.0.1:PORT` (an optional trailing slash, nothing else).
pub(crate) fn parse(value: &str) -> Option<SocketAddr> {
    let url = Url::parse(value.trim()).ok()?;
    let port = url.port()?;
    let plain = url.scheme() == "http"
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(url.path(), "" | "/")
        && url.query().is_none()
        && url.fragment().is_none()
        && url.host() == Some(Host::Ipv4(Ipv4Addr::LOCALHOST));
    plain.then(|| SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port))
}

/// Whether `url` is on the fixture server `fixture`, without credentials.
pub(crate) fn matches(fixture: SocketAddr, url: &Url) -> bool {
    url.scheme() == "http"
        && url.username().is_empty()
        && url.password().is_none()
        && url.host() == Some(Host::Ipv4(Ipv4Addr::LOCALHOST))
        && url.port() == Some(fixture.port())
}

/// The fixture server's address when `url` is on it.
pub(crate) fn address_for(url: &Url) -> Option<SocketAddr> {
    #[cfg(test)]
    if let Some(server) = test_origins::address_for(url) {
        return Some(server);
    }
    address().filter(|fixture| matches(*fixture, url))
}

/// Unit tests only: the local test servers (`crate::testserver`) that
/// Pawket may read from. Each is one plain-HTTP loopback port; every other
/// address, including other loopback ports, keeps the public-HTTPS rules.
#[cfg(test)]
pub(crate) mod test_origins {
    use super::*;
    use std::sync::Mutex;

    static PORTS: Mutex<Vec<u16>> = Mutex::new(Vec::new());

    pub(crate) fn allow(port: u16) {
        PORTS.lock().unwrap().push(port);
    }

    pub(crate) fn forget(port: u16) {
        PORTS.lock().unwrap().retain(|allowed| *allowed != port);
    }

    pub(crate) fn address_for(url: &Url) -> Option<SocketAddr> {
        let ports = PORTS.lock().unwrap();
        ports
            .iter()
            .map(|port| SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), *port))
            .find(|server| matches(*server, url))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forgotten_port_is_no_longer_allowed() {
        // Too low for the system to hand to another test's server.
        let url = Url::parse("http://127.0.0.1:1023/a").unwrap();
        test_origins::allow(1023);
        assert!(test_origins::address_for(&url).is_some());
        test_origins::forget(1023);
        assert!(test_origins::address_for(&url).is_none());
    }

    #[test]
    fn names_only_a_plain_http_loopback_origin_with_a_port() {
        assert_eq!(
            parse("http://127.0.0.1:8123"),
            Some("127.0.0.1:8123".parse().unwrap())
        );
        assert!(parse("http://127.0.0.1:8123/").is_some());
        for refused in [
            "",
            "http://127.0.0.1",
            "https://127.0.0.1:8123",
            "http://localhost:8123",
            "http://10.0.0.1:8123",
            "http://[::1]:8123",
            "http://user@127.0.0.1:8123",
            "http://127.0.0.1:8123/media",
            "http://127.0.0.1:8123/?a=b",
            "http://example.com:8123",
        ] {
            assert_eq!(parse(refused), None, "accepted {refused}");
        }
    }

    #[test]
    fn matches_only_that_origin() {
        let fixture = parse("http://127.0.0.1:8123").unwrap();
        let url = |text: &str| Url::parse(text).unwrap();
        assert!(matches(fixture, &url("http://127.0.0.1:8123/clip.mp4")));
        for other in [
            "http://127.0.0.1:8124/clip.mp4",
            "https://127.0.0.1:8123/clip.mp4",
            "http://localhost:8123/clip.mp4",
            "http://u:p@127.0.0.1:8123/clip.mp4",
            "http://169.254.169.254/latest",
        ] {
            assert!(!matches(fixture, &url(other)), "matched {other}");
        }
    }
}
