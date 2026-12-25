//! Where a plugin's requests may go (docs/writing-plugins.md, "Network").

use plugin_api::{HttpRequest, Permissions, valid_key};

pub const MAX_TIMEOUT_S: u32 = 300;
pub const DEFAULT_TIMEOUT_S: u32 = 30;
pub const MAX_BODY: usize = 8 * 1024 * 1024;
/// Headers that say where a request goes or how it is framed and carried, which the app's HTTP
/// client sets itself; so do all that start `proxy-`.
const FRAMING: &[&str] = &["host", "content-length", "transfer-encoding", "connection", "upgrade", "te", "trailer", "expect", "keep-alive"];

/// `host` or `host:port` of an `http://` or `https://` URL, lower case, the scheme's own port
/// left out: the form a manifest's `network` is compared with. No user name or password in the
/// URL, and no IPv6 literal. It ends where the app's HTTP clients end it, at the path or query,
/// so a `#` before those is refused rather than read two ways (WinHTTP would connect to all
/// of `a.example#.b.example`).
pub fn authority(url: &str) -> Result<String, String> {
    let (rest, default_port) = match (url.strip_prefix("https://"), url.strip_prefix("http://")) {
        (Some(r), _) => (r, 443),
        (_, Some(r)) => (r, 80),
        _ => return Err("only http:// and https:// addresses".into()),
    };
    let auth = &rest[..rest.find(['/', '?']).unwrap_or(rest.len())];
    if auth.contains('@') {
        return Err("a user name or password in the address".into());
    }
    let (host, port) = match auth.rsplit_once(':') {
        Some((h, p)) => (h, Some(p.parse::<u16>().map_err(|_| "a port that is not a number")?)),
        None => (auth, None),
    };
    if host.is_empty() || !host.split('.').all(|l| !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')) {
        return Err("no host name (an IPv6 address is not taken)".into());
    }
    let host = host.to_ascii_lowercase();
    Ok(match port {
        Some(p) if p != default_port => format!("{host}:{p}"),
        _ => host,
    })
}

/// The request as it may be sent, or why not: only to a granted host (`server` is the signed-in
/// server's [`authority`], for `$server`), headers that do not change where it goes or how it is
/// framed, with no control characters but tabs, a body of at most [`MAX_BODY`], a timeout
/// clamped to 1 to [`MAX_TIMEOUT_S`].
pub fn check(mut req: HttpRequest, granted: &Permissions, server: Option<&str>) -> Result<HttpRequest, String> {
    if !valid_key(&req.id) {
        return Err("a request ID that is not a key".into());
    }
    if req.url.len() > 8192 || req.headers.len() > 32 {
        return Err("an address or headers too long".into());
    }
    let host = authority(&req.url)?;
    if !granted.may_reach(&host, server) {
        return Err(format!("{host} is not one of the hosts it was allowed"));
    }
    for (k, v) in &req.headers {
        let plain = !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        let framing = FRAMING.iter().any(|f| k.eq_ignore_ascii_case(f)) || k.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("proxy-"));
        if !plain || framing || v.bytes().any(|b| b.is_ascii_control() && b != b'\t') {
            return Err(format!("header {:?} is not allowed", plugin_api::label(k, 40)));
        }
    }
    // Not sent the same way by every HTTP client the app has (ureq leaves it out).
    if req.body.is_some() && matches!(req.method, plugin_api::HttpMethod::Get | plugin_api::HttpMethod::Delete) {
        return Err("a body with GET or DELETE".into());
    }
    if req.body.as_ref().is_some_and(|b| b.len() > MAX_BODY) {
        return Err(format!("a body larger than {} MiB", MAX_BODY / (1024 * 1024)));
    }
    req.timeout = Some(req.timeout.unwrap_or(DEFAULT_TIMEOUT_S).clamp(1, MAX_TIMEOUT_S));
    Ok(req)
}

#[cfg(test)]
mod tests {
    use super::*;
    use plugin_api::Network;

    #[test]
    fn authorities_are_host_and_port_without_the_schemes_own() {
        assert_eq!(authority("https://Api.Example.com/v1?q=1").unwrap(), "api.example.com");
        assert_eq!(authority("https://api.example.com:443/").unwrap(), "api.example.com");
        assert_eq!(authority("http://music.example:4600/rest").unwrap(), "music.example:4600");
        assert_eq!(authority("http://192.0.2.20:4533").unwrap(), "192.0.2.20:4533");
        assert_eq!(authority("https://api.example.com/v1#top").unwrap(), "api.example.com");
        for bad in ["http://api.example.com#.attacker.example/", "https://api.example.com#x", "ftp://a.example", "https://user:pw@example.com/", "https://[::1]/", "https:///x", "https://a.example:x/", "https://a..b/", "a.example"] {
            assert!(authority(bad).is_err(), "{bad}");
        }
    }

    fn req(url: &str, headers: &[(&str, &str)]) -> HttpRequest {
        let headers = headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        HttpRequest { id: "r".into(), method: plugin_api::HttpMethod::Get, url: url.into(), headers, body: None, timeout: None }
    }

    #[test]
    fn requests_go_only_to_granted_hosts() {
        let g = Permissions { network: vec![Network::Host("api.example.com".into()), Network::SignedInServer], ..Default::default() };
        let server = Some("music.example:4600");
        assert_eq!(check(req("https://api.example.com/x", &[]), &g, None).unwrap().timeout, Some(DEFAULT_TIMEOUT_S));
        check(req("http://music.example:4600/api", &[]), &g, server).unwrap();
        assert!(check(req("http://music.example/api", &[]), &g, server).is_err(), "another port is another host");
        assert!(check(req("http://music.example:4600/api", &[]), &g, None).is_err(), "signed out");
        assert!(check(req("https://elsewhere.example/", &[]), &g, server).is_err());
    }

    #[test]
    fn headers_that_would_change_where_or_how_much_are_refused() {
        let g = Permissions { network: vec![Network::Host("api.example.com".into())], ..Default::default() };
        let with = |k, v| check(req("https://api.example.com/", &[(k, v)]), &g, None);
        with("Accept", "application/json").unwrap();
        with("Cookie", "session=x").unwrap();
        assert!(with("Host", "elsewhere.example").is_err());
        assert!(with("X-A", "b\r\nHost: elsewhere").is_err());
        assert!(with("X-A", "b\0c").is_err());
        with("X-A", "b\tc").unwrap();
        assert!(with("Bad Name", "x").is_err());
        for framing in ["Content-Length", "Transfer-Encoding", "connection", "Upgrade", "TE", "Trailer", "Expect", "Keep-Alive", "Proxy-Authorization"] {
            assert!(with(framing, "x").is_err(), "{framing}");
        }
        let mut long = req("https://api.example.com/", &[]);
        long.timeout = Some(9999);
        assert_eq!(check(long, &g, None).unwrap().timeout, Some(MAX_TIMEOUT_S));
    }

    #[test]
    fn addresses_headers_and_bodies_past_their_limits_are_refused() {
        let g = Permissions { network: vec![Network::Host("api.example.com".into())], ..Default::default() };
        let url = |len: usize| format!("https://api.example.com/{}", "x".repeat(len - 24));
        check(req(&url(8192), &[]), &g, None).unwrap();
        assert!(check(req(&url(8193), &[]), &g, None).is_err());
        let names: Vec<String> = (0..33).map(|i| format!("x-{i}")).collect();
        let headers: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "v")).collect();
        check(req("https://api.example.com/", &headers[..32]), &g, None).unwrap();
        assert!(check(req("https://api.example.com/", &headers), &g, None).is_err());
        let body = |len: usize| HttpRequest { body: Some("x".repeat(len)), method: plugin_api::HttpMethod::Post, ..req("https://api.example.com/", &[]) };
        check(body(MAX_BODY), &g, None).unwrap();
        assert!(check(body(MAX_BODY + 1), &g, None).is_err());
        for method in [plugin_api::HttpMethod::Get, plugin_api::HttpMethod::Delete] {
            assert_eq!(check(HttpRequest { method, ..body(1) }, &g, None).unwrap_err(), "a body with GET or DELETE");
        }
    }
}
