//! A plugin's requests, sent through `crates/http` on a thread each (at most
//! `plugin_host::MAX_IN_FLIGHT` per plugin are out at once). Redirects are followed only to the
//! same scheme, host and port, so a request never ends up at a host the plugin was not allowed.
//! An answer is read as it comes, and one over `MAX_ANSWER` is let go there and answered
//! `failed`. A host name that leads to this computer or the local network is not reached
//! (`inside`), unless the user can see it is local or typed it for the plugin in Settings.

use std::collections::BTreeMap;
use std::net::{IpAddr, ToSocketAddrs};
use std::ops::ControlFlow;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use plugin_api::{HttpRequest, HttpResult};
use plugin_host::Done;

/// A plugin's requests, by its ID.
pub struct HttpNet {
    pub plugin: String,
}

/// The most of an answer's body a plugin is given (as much as it may send).
const MAX_ANSWER: usize = plugin_host::policy::MAX_BODY;

/// An answer's body, read until it is whole or would be over `MAX_ANSWER`, or takes longer than
/// `http_client::MAX_TIME`.
struct Answer {
    body: Vec<u8>,
    too_big: bool,
    deadline: Instant,
    late: bool,
}

impl http_client::Sink for Answer {
    fn head(&mut self, head: &http_client::Head) -> ControlFlow<()> {
        self.too_big = head.content_length.is_some_and(|n| n > MAX_ANSWER as u64);
        if self.too_big { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
    }

    fn every_header(&self) -> bool {
        true
    }

    fn chunk(&mut self, bytes: &[u8]) -> ControlFlow<()> {
        self.too_big = self.body.len() + bytes.len() > MAX_ANSWER;
        self.late = Instant::now() >= self.deadline;
        if self.too_big || self.late {
            return ControlFlow::Break(());
        }
        self.body.extend_from_slice(bytes);
        ControlFlow::Continue(())
    }
}

impl plugin_host::Net for HttpNet {
    fn request(&self, req: HttpRequest, done: Done) {
        let plugin = self.plugin.clone();
        let sent = std::thread::Builder::new().name("mp-plugin-http".into()).spawn(move || done(send(&plugin, &req)));
        if let Err(e) = sent {
            log::warn!("plugins: no thread for a request ({e})");
        }
    }
}

fn send(plugin: &str, req: &HttpRequest) -> HttpResult {
    if let Some(why) = inside(plugin, &req.url) {
        return HttpResult::Refused { why };
    }
    let headers: Vec<String> = req.headers.iter().map(|(k, v)| format!("{k}: {v}")).collect();
    let headers: Vec<&str> = headers.iter().map(String::as_str).collect();
    let mut answer = Answer { body: Vec::new(), too_big: false, deadline: Instant::now() + http_client::MAX_TIME, late: false };
    let r = http_client::download_same_server(&http_client::Request {
        method: req.method.as_str(),
        url: &req.url,
        headers: &headers,
        body: req.body.as_deref().unwrap_or("").as_bytes(),
        user_agent: &crate::about::agent(),
        timeout_ms: timeout(req.timeout) * 1000,
    }, &mut answer);
    match r {
        Ok(_) if answer.too_big => HttpResult::Failed { why: format!("an answer larger than {} MiB", MAX_ANSWER >> 20) },
        Ok(_) if answer.late => HttpResult::Failed { why: format!("an answer that took longer than {} s", http_client::MAX_TIME.as_secs()) },
        Ok(d) => match String::from_utf8(answer.body) {
            Ok(body) => HttpResult::Ok { status: d.head.status, headers: by_name(d.head.headers), body },
            Err(_) => HttpResult::Failed { why: "a body that is not text".into() },
        },
        Err(e) => HttpResult::Failed { why: e.to_string() },
    }
}

/// A request's timeout in seconds: the plugin's, rounded up to one of a few, so its requests
/// share the connections `crates/http` keeps for each timeout.
fn timeout(asked: Option<u32>) -> u32 {
    let asked = asked.unwrap_or(plugin_host::policy::DEFAULT_TIMEOUT_S);
    [5, 10, 15, 30, 60, 120, 300].into_iter().find(|&t| t >= asked).unwrap_or(300)
}

/// The signed-in server's authority (`policy::authority`): `$server` reaches it wherever it is.
static SERVER: Mutex<Option<String>> = Mutex::new(None);

/// Signed in to the server at `url`, or out (`plugins::server_changed`).
pub(super) fn set_server(url: Option<&str>) {
    *SERVER.lock().unwrap_or_else(PoisonError::into_inner) = url.and_then(|u| plugin_host::policy::authority(u).ok());
}

/// Of each plugin, by its ID (`plugins::started`): whether it was allowed `$server`, and the
/// hosts the user typed for it in Settings.
static CHOSEN: Mutex<BTreeMap<String, (bool, Vec<String>)>> = Mutex::new(BTreeMap::new());

/// What the user chose for the plugin `id` to reach, as its worker starts.
pub(super) fn set_chosen(id: &str, server: bool, typed: Vec<String>) {
    CHOSEN.lock().unwrap_or_else(PoisonError::into_inner).insert(id.into(), (server, typed));
}

/// The longest a host name's lookup is waited for; one taking longer is not reached.
const LOOKUP: Duration = Duration::from_secs(10);

/// Why `url` is not reached by the plugin `plugin` though its host was allowed
/// (docs/writing-plugins.md, "Network"): a host name (`looked_up`) that leads to this computer
/// or the local network (`local`), or one not looked up within `LOOKUP`. Not for the signed-in
/// server's when the plugin was allowed `$server`, nor a host the user typed for it: the user
/// chose those. The connection looks the name up again, so a name pointed elsewhere in between
/// is not caught.
pub(super) fn inside(plugin: &str, url: &str) -> Option<String> {
    let Ok(host) = plugin_host::policy::authority(url) else { return Some("not an address it may reach".into()) };
    let (server, typed) = CHOSEN.lock().unwrap_or_else(PoisonError::into_inner).get(plugin).map(|(s, t)| (*s, t.contains(&host))).unwrap_or_default();
    if typed || (server && SERVER.lock().unwrap_or_else(PoisonError::into_inner).as_deref() == Some(host.as_str())) {
        return None;
    }
    let (name, port) = match host.rsplit_once(':') {
        Some((name, port)) => (name, port.parse().unwrap_or(0)),
        None => (host.as_str(), if url.starts_with("https://") { 443 } else { 80 }),
    };
    if !looked_up(name) {
        return None;
    }
    // A name that cannot be looked up now is not reached either, rather than let through
    // unchecked; the lookup has a thread of its own, so one that never ends holds no worker.
    let (tx, rx) = std::sync::mpsc::channel();
    let owned = name.to_string();
    let _ = std::thread::Builder::new().name("mp-plugin-lookup".into()).spawn(move || {
        let _ = tx.send((owned.as_str(), port).to_socket_addrs().map(|a| a.map(|a| a.ip()).collect::<Vec<_>>()));
    });
    let Ok(Ok(found)) = rx.recv_timeout(LOOKUP) else { return Some(format!("{name} could not be looked up")) };
    found.into_iter().any(local).then(|| format!("{name} leads to this computer or the local network"))
}

/// Whether a host is a name looked up before it is reached: not an address, `localhost`, or a
/// name the user can see is local (one without a dot, or ending .local, .lan, .home.arpa or
/// .internal).
fn looked_up(host: &str) -> bool {
    host.parse::<IpAddr>().is_err() && host.contains('.') && ![".local", ".lan", ".home.arpa", ".internal"].iter().any(|s| host.ends_with(s))
}

/// An address of this computer or the local network: loopback, private (RFC 1918, fc00::/7),
/// link-local, shared (100.64.0.0/10), site-local (fec0::/10), unspecified, broadcast,
/// multicast or reserved (240.0.0.0/4); NAT64's local-use 64:ff9b:1::/48; and an IPv6 one that
/// stands for an IPv4 one of those (mapped, translated, compatible, NAT64's 64:ff9b::/96, 6to4's
/// 2002::/16).
fn local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let [first, second, ..] = a.octets();
            a.is_loopback() || a.is_private() || a.is_link_local() || first == 0 || first >= 224 || (first == 100 && (64..128).contains(&second))
        }
        IpAddr::V6(a) => {
            let s = a.segments();
            let v4 = |hi: u16, lo: u16| std::net::Ipv4Addr::from((u32::from(hi) << 16) | u32::from(lo));
            if s[..3] == [0x64, 0xff9b, 1] {
                return true;
            }
            let inner = if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] || s[..6] == [0, 0, 0, 0, 0xffff, 0] {
                Some(v4(s[6], s[7]))
            } else if s[0] == 0x2002 {
                Some(v4(s[1], s[2]))
            } else {
                a.to_ipv4()
            };
            match inner {
                Some(inner) => local(IpAddr::V4(inner)),
                None => s[0] & 0xfe00 == 0xfc00 || s[0] & 0xffc0 == 0xfe80 || s[0] & 0xffc0 == 0xfec0 || s[0] & 0xff00 == 0xff00,
            }
        }
    }
}

/// The answer's headers by name, as a plugin is given them: a repeated one joined with ", ", as
/// HTTP allows, but `set-cookie` with a line break, since its dates hold commas.
fn by_name(headers: Vec<(String, String)>) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for (k, v) in headers {
        let sep = if k == "set-cookie" { "\n" } else { ", " };
        map.entry(k).and_modify(|s: &mut String| {
            s.push_str(sep);
            s.push_str(&v);
        }).or_insert(v);
    }
    map
}

#[cfg(test)]
mod tests {
    use http_client::Sink;

    use super::*;

    #[test]
    fn an_answer_over_the_limit_is_let_go_as_it_comes() {
        let new = || Answer { body: Vec::new(), too_big: false, deadline: Instant::now() + http_client::MAX_TIME, late: false };
        let head = |n: Option<u64>| http_client::Head { status: 200, content_length: n, ..Default::default() };
        let mut a = new();
        assert!(a.head(&head(Some(MAX_ANSWER as u64 + 1))).is_break() && a.too_big, "said so in its head");
        let mut a = new();
        let chunk = vec![b'x'; 64 * 1024];
        assert!(a.head(&head(None)).is_continue());
        for _ in 0..MAX_ANSWER / chunk.len() {
            assert!(a.chunk(&chunk).is_continue());
        }
        assert!(a.chunk(b"x").is_break() && a.too_big && a.body.len() == MAX_ANSWER, "one byte more");
    }

    #[test]
    fn a_name_is_looked_up_unless_the_user_can_see_it_is_local() {
        for name in ["api.example.com", "music.example", "img.example.test"] {
            assert!(looked_up(name), "{name}");
        }
        for plain in ["localhost", "nas", "nas.local", "music.lan", "box.home.arpa", "svc.internal", "192.0.2.10", "127.0.0.1"] {
            assert!(!looked_up(plain), "{plain}");
        }
        assert_eq!((inside("p", "http://127.0.0.1:4533/rest"), inside("p", "http://localhost:4533/")), (None, None), "never looked up");
        set_server(Some("https://music.example.com/"));
        set_chosen("srv", true, Vec::new());
        assert_eq!(inside("srv", "https://music.example.com/rest"), None, "the signed-in server's, for a plugin allowed $server");
        set_server(None);
        assert_eq!(inside("p", "https://[::1"), Some("not an address it may reach".into()));
        // A name under .localhost leads to this computer where the system resolves it so (macOS,
        // systemd-resolved); elsewhere this part is left out.
        if ("music.localhost", 4533).to_socket_addrs().is_ok_and(|mut a| a.any(|a| local(a.ip()))) {
            assert!(inside("typed", "http://music.localhost:4533/rest").is_some(), "a name of the manifest's");
            set_chosen("typed", false, vec!["music.localhost:4533".into()]);
            assert_eq!(inside("typed", "http://music.localhost:4533/rest"), None, "one the user typed for it");
            assert!(inside("other", "http://music.localhost:4533/rest").is_some(), "only for that plugin");
            set_chosen("typed", false, Vec::new());
            set_server(Some("http://music.localhost:4533/"));
            assert!(inside("other", "http://music.localhost:4533/rest").is_some(), "the server's, for a plugin not allowed $server");
            set_server(None);
        }
    }

    #[test]
    fn addresses_of_this_computer_and_the_local_network_are_told_apart() {
        use std::net::{Ipv4Addr, Ipv6Addr};
        let v4 = |a, b, c, d| IpAddr::V4(Ipv4Addr::new(a, b, c, d));
        let v6 = |s: &str| IpAddr::V6(s.parse::<Ipv6Addr>().unwrap());
        let mapped = IpAddr::V6(Ipv4Addr::new(10, 0, 0, 1).to_ipv6_mapped());
        for ip in [v4(127, 0, 0, 1), v4(10, 1, 2, 3), v4(172, 16, 0, 1), v4(192, 168, 1, 1), v4(169, 254, 1, 1), v4(100, 64, 0, 1), v4(100, 127, 255, 1), v4(0, 0, 0, 0), v6("::1"), v6("::"), v6("fd00::1"), v6("fe80::1"), mapped] {
            assert!(local(ip), "{ip}");
        }
        // Broadcast, multicast and reserved; site-local; and IPv6 for a local IPv4 address.
        for ip in [v4(255, 255, 255, 255), v4(224, 0, 0, 251), v4(240, 0, 0, 1), v6("ff02::1"), v6("fec0::1"), v6("64:ff9b::a00:1"), v6("2002:c0a8:101::1"), v6("::a00:1"), v6("::ffff:0:a00:1"), v6("64:ff9b:1::c000:201")] {
            assert!(local(ip), "{ip}");
        }
        for ip in [v4(192, 0, 2, 1), v4(198, 51, 100, 7), v4(100, 128, 0, 1), v4(172, 32, 0, 1), v6("2001:db8::1"), v6("64:ff9b::c000:201"), v6("2002:c000:201::1")] {
            assert!(!local(ip), "{ip}");
        }
    }

    #[test]
    fn timeouts_are_rounded_up_to_a_few() {
        assert_eq!([None, Some(1), Some(5), Some(6), Some(31), Some(299), Some(300)].map(timeout), [30, 5, 5, 10, 60, 300, 300]);
    }

    #[test]
    fn repeated_headers_are_joined_and_cookies_kept_apart() {
        let h = |k: &str, v: &str| (k.to_string(), v.to_string());
        let map = by_name(vec![h("set-cookie", "a=1; Expires=Wed, 21 Oct 2026 07:28:00 GMT"), h("vary", "accept"), h("set-cookie", "b=2"), h("vary", "origin")]);
        assert_eq!(map["set-cookie"], "a=1; Expires=Wed, 21 Oct 2026 07:28:00 GMT\nb=2");
        assert_eq!(map["vary"], "accept, origin");
    }
}
