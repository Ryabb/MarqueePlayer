//! A plugin's requests, sent through `crates/http` on a thread each (at most
//! `plugin_host::MAX_IN_FLIGHT` per plugin are out at once). Redirects are followed only to the
//! same scheme, host and port, so a request never ends up at a host the plugin was not allowed.

use std::collections::BTreeMap;

use plugin_api::{HttpRequest, HttpResult};
use plugin_host::Done;

pub struct HttpNet;

impl plugin_host::Net for HttpNet {
    fn request(&self, req: HttpRequest, done: Done) {
        let sent = std::thread::Builder::new().name("mp-plugin-http".into()).spawn(move || done(send(&req)));
        if let Err(e) = sent {
            log::warn!("plugins: no thread for a request ({e})");
        }
    }
}

fn send(req: &HttpRequest) -> HttpResult {
    let headers: Vec<String> = req.headers.iter().map(|(k, v)| format!("{k}: {v}")).collect();
    let headers: Vec<&str> = headers.iter().map(String::as_str).collect();
    let r = http_client::request_bytes_same_server(&http_client::Request {
        method: req.method.as_str(),
        url: &req.url,
        headers: &headers,
        body: req.body.as_deref().unwrap_or("").as_bytes(),
        user_agent: &crate::about::agent(),
        timeout_ms: req.timeout.unwrap_or(plugin_host::policy::DEFAULT_TIMEOUT_S) * 1000,
    });
    match r {
        Ok(r) => match String::from_utf8(r.body) {
            Ok(body) => HttpResult::Ok { status: r.status, headers: by_name(r.headers), body },
            Err(_) => HttpResult::Failed { why: "a body that is not text".into() },
        },
        Err(e) => HttpResult::Failed { why: e.to_string() },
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
    use super::*;

    #[test]
    fn repeated_headers_are_joined_and_cookies_kept_apart() {
        let h = |k: &str, v: &str| (k.to_string(), v.to_string());
        let map = by_name(vec![h("set-cookie", "a=1; Expires=Wed, 21 Oct 2026 07:28:00 GMT"), h("vary", "accept"), h("set-cookie", "b=2"), h("vary", "origin")]);
        assert_eq!(map["set-cookie"], "a=1; Expires=Wed, 21 Oct 2026 07:28:00 GMT\nb=2");
        assert_eq!(map["vary"], "accept, origin");
    }
}
