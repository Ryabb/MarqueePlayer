//! A plugin's requests, sent through `crates/http` on a thread each (at most
//! `plugin_host::MAX_IN_FLIGHT` per plugin are out at once). Redirects are followed only to the
//! same scheme, host and port, so a request never ends up at a host the plugin was not allowed.
//! An answer is read as it comes, and one over `MAX_ANSWER` is let go there and answered
//! `failed`.

use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::time::Instant;

use plugin_api::{HttpRequest, HttpResult};
use plugin_host::Done;

pub struct HttpNet;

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
        let sent = std::thread::Builder::new().name("mp-plugin-http".into()).spawn(move || done(send(&req)));
        if let Err(e) = sent {
            log::warn!("plugins: no thread for a request ({e})");
        }
    }
}

fn send(req: &HttpRequest) -> HttpResult {
    let headers: Vec<String> = req.headers.iter().map(|(k, v)| format!("{k}: {v}")).collect();
    let headers: Vec<&str> = headers.iter().map(String::as_str).collect();
    let mut answer = Answer { body: Vec::new(), too_big: false, deadline: Instant::now() + http_client::MAX_TIME, late: false };
    let r = http_client::download_same_server(&http_client::Request {
        method: req.method.as_str(),
        url: &req.url,
        headers: &headers,
        body: req.body.as_deref().unwrap_or("").as_bytes(),
        user_agent: &crate::about::agent(),
        timeout_ms: req.timeout.unwrap_or(plugin_host::policy::DEFAULT_TIMEOUT_S) * 1000,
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
    fn repeated_headers_are_joined_and_cookies_kept_apart() {
        let h = |k: &str, v: &str| (k.to_string(), v.to_string());
        let map = by_name(vec![h("set-cookie", "a=1; Expires=Wed, 21 Oct 2026 07:28:00 GMT"), h("vary", "accept"), h("set-cookie", "b=2"), h("vary", "origin")]);
        assert_eq!(map["set-cookie"], "a=1; Expires=Wed, 21 Oct 2026 07:28:00 GMT\nb=2");
        assert_eq!(map["vary"], "accept, origin");
    }
}
