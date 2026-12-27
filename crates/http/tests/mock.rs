//! The client against a local mock server on 127.0.0.1 (no request leaves this machine):
//! binary bodies, chunked and sized bodies arriving piece by piece, a Range request, a
//! server that stops mid-body, a stall that hits the timeout, a stop from the sink, a
//! redirect. Each test writes the raw HTTP it needs, so the client sees exactly what a
//! server could send.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http_client::{ContentRange, Head, HttpError, Request, Sink};

const AGENT: &str = "MarqueePlayer-test/1";

/// What the mock read of one request.
#[derive(Clone, Debug, Default)]
struct Seen {
    line: String,
    headers: Vec<(String, String)>,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    fn path(&self) -> &str {
        self.line.split(' ').nth(1).unwrap_or("")
    }
}

type Handler = Arc<dyn Fn(&Seen, &mut TcpStream) + Send + Sync>;

/// A server that answers each connection with `handler`, on its own thread; the URL of
/// `path` on it, and what it saw.
fn serve(path: &str, handler: impl Fn(&Seen, &mut TcpStream) + Send + Sync + 'static) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}{path}", listener.local_addr().unwrap().port());
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let s = seen.clone();
    let handler: Handler = Arc::new(handler);
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { continue };
            let (s, handler) = (s.clone(), handler.clone());
            std::thread::spawn(move || {
                let mut r = BufReader::new(conn.try_clone().unwrap());
                let mut req = Seen::default();
                if r.read_line(&mut req.line).unwrap_or(0) == 0 {
                    return;
                }
                req.line = req.line.trim_end().to_owned();
                loop {
                    let mut h = String::new();
                    if r.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':') {
                        req.headers.push((k.trim().to_owned(), v.trim().to_owned()));
                    }
                }
                s.lock().unwrap().push(req.clone());
                handler(&req, &mut conn);
                let _ = conn.flush();
            });
        }
    });
    (url, seen)
}

fn get<'a>(url: &'a str, headers: &'a [&'a str], timeout_ms: u32) -> Request<'a> {
    Request { method: "GET", url, headers, body: &[], user_agent: AGENT, timeout_ms }
}

/// Every byte value, `n` bytes long: a body that text handling would spoil.
fn binary(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 7 + i / 256) as u8).collect()
}

/// A sink that keeps everything, and optionally stops.
#[derive(Default)]
struct Keep {
    head: Option<Head>,
    body: Vec<u8>,
    chunks: usize,
    stop_at_head: bool,
    /// Stop once this many bytes are in.
    stop_after: Option<usize>,
    /// Told of each chunk.
    tell: Option<mpsc::Sender<usize>>,
    cancel: Option<Arc<AtomicBool>>,
    /// Asks for every header.
    every_header: bool,
}

impl Sink for Keep {
    fn head(&mut self, head: &Head) -> ControlFlow<()> {
        self.head = Some(head.clone());
        if self.stop_at_head { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
    }
    fn chunk(&mut self, bytes: &[u8]) -> ControlFlow<()> {
        self.body.extend_from_slice(bytes);
        self.chunks += 1;
        if let Some(t) = &self.tell {
            let _ = t.send(self.body.len());
        }
        if self.stop_after.is_some_and(|n| self.body.len() >= n) || self.cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    }
    fn every_header(&self) -> bool {
        self.every_header
    }
}

fn write_head(conn: &mut TcpStream, status: &str, headers: &[String]) {
    let mut s = format!("HTTP/1.1 {status}\r\n");
    for h in headers {
        s.push_str(h);
        s.push_str("\r\n");
    }
    s.push_str("Connection: close\r\n\r\n");
    conn.write_all(s.as_bytes()).unwrap();
}

#[test]
fn a_binary_body_comes_back_intact_with_its_type() {
    let data = binary(300_000);
    let body = data.clone();
    let (url, seen) = serve("/cover", move |_, c| {
        write_head(c, "200 OK", &["Content-Type: image/png".into(), format!("Content-Length: {}", body.len())]);
        c.write_all(&body).unwrap();
    });
    let r = http_client::request_bytes(&get(&url, &[], 5000)).unwrap();
    assert_eq!(r.status, 200);
    assert_eq!(r.content_type.as_deref(), Some("image/png"));
    assert!(r.body == data, "the bytes changed ({} came back)", r.body.len());
    let seen = seen.lock().unwrap();
    assert_eq!(seen[0].header("User-Agent"), Some(AGENT));
    // Nothing asks for a compressed body: it must come as sent.
    assert!(seen[0].header("Accept-Encoding").is_none_or(|v| !v.contains("gzip")));
}

#[test]
fn a_chunked_body_arrives_as_it_is_sent() {
    let data = binary(200_000);
    let body = data.clone();
    // The server sends half, then waits until the client has some of it: a client that
    // waited for the whole body would never get there.
    let (go_tx, go_rx) = mpsc::channel::<()>();
    let go_rx = Mutex::new(go_rx);
    let (url, _) = serve("/stream", move |_, c| {
        write_head(c, "200 OK", &["Content-Type: audio/ogg".into(), "Transfer-Encoding: chunked".into()]);
        let (a, b) = body.split_at(body.len() / 2);
        for part in a.chunks(7000) {
            c.write_all(format!("{:x}\r\n", part.len()).as_bytes()).unwrap();
            c.write_all(part).unwrap();
            c.write_all(b"\r\n").unwrap();
        }
        c.flush().unwrap();
        go_rx.lock().unwrap().recv_timeout(Duration::from_secs(10)).expect("the client never had the first half");
        for part in b.chunks(9000) {
            c.write_all(format!("{:x}\r\n", part.len()).as_bytes()).unwrap();
            c.write_all(part).unwrap();
            c.write_all(b"\r\n").unwrap();
        }
        c.write_all(b"0\r\n\r\n").unwrap();
    });
    let (tell, told) = mpsc::channel();
    std::thread::spawn(move || {
        if told.recv().is_ok() {
            let _ = go_tx.send(());
        }
        while told.recv().is_ok() {}
    });
    let mut sink = Keep { tell: Some(tell), ..Keep::default() };
    let d = http_client::download(&get(&url, &[], 5000), &mut sink).unwrap();
    assert!(!d.stopped);
    assert_eq!(d.head.status, 200);
    assert_eq!(d.head.content_length, None, "chunked: no length");
    assert_eq!(d.head.content_type.as_deref(), Some("audio/ogg"));
    assert_eq!(d.received, data.len() as u64);
    assert!(sink.body == data);
    assert!(sink.chunks > 1);
}

#[test]
fn a_range_request_gets_the_rest_of_the_file() {
    let data = binary(50_000);
    let file = data.clone();
    let (url, seen) = serve("/file", move |req, c| {
        let start: usize = req.header("Range").and_then(|r| r.strip_prefix("bytes=")).and_then(|r| r.strip_suffix('-')).map_or(0, |s| s.parse().unwrap());
        let part = &file[start..];
        write_head(
            c,
            "206 Partial Content",
            &["Content-Type: audio/mpeg".into(), format!("Content-Length: {}", part.len()), format!("Content-Range: bytes {start}-{}/{}", file.len() - 1, file.len())],
        );
        c.write_all(part).unwrap();
    });
    let mut sink = Keep::default();
    let d = http_client::download(&get(&url, &["Range: bytes=12345-"], 5000), &mut sink).unwrap();
    assert_eq!(seen.lock().unwrap()[0].header("Range"), Some("bytes=12345-"));
    assert_eq!(d.head.status, 206);
    assert_eq!(d.head.range(), Some(ContentRange { first: 12345, last: 49_999, total: Some(50_000) }));
    assert_eq!(d.head.content_length, Some(50_000 - 12345));
    assert!(sink.body == data[12345..]);
}

/// `ETag` and `Last-Modified` come through in the head as sent, and `If-Range` goes out with
/// `Range` as the caller gave it.
#[test]
fn validators_are_read_and_if_range_is_sent() {
    let lm = "Wed, 21 Oct 2026 07:28:00 GMT";
    let (url, seen) = serve("/file", move |req, c| {
        let etag = if req.header("X-Weak").is_some() { "W/\"v1\"" } else { "\"v1\"" };
        write_head(c, "200 OK", &["Content-Type: audio/flac".into(), "Content-Length: 3".into(), format!("ETag: {etag}"), format!("Last-Modified: {lm}")]);
        c.write_all(b"abc").unwrap();
    });
    let d = http_client::download_same_server(&get(&url, &["Range: bytes=1-", "If-Range: \"v0\""], 5000), &mut Keep::default()).unwrap();
    assert_eq!(d.head.etag.as_deref(), Some("\"v1\""));
    assert_eq!(d.head.last_modified.as_deref(), Some(lm));
    assert_eq!(d.head.validator(), Some("\"v1\""));
    let s = seen.lock().unwrap()[0].clone();
    assert_eq!((s.header("Range"), s.header("If-Range")), (Some("bytes=1-"), Some("\"v0\"")));
    let d = http_client::download(&get(&url, &["X-Weak: 1"], 5000), &mut Keep::default()).unwrap();
    assert_eq!(d.head.etag.as_deref(), Some("W/\"v1\""));
    assert_eq!(d.head.validator(), Some(lm), "a weak ETag cannot go in an If-Range");
}

#[test]
fn a_body_cut_short_is_an_error_after_the_bytes_that_came() {
    let data = binary(10_000);
    let body = data.clone();
    let (url, _) = serve("/file", move |_, c| {
        write_head(c, "200 OK", &["Content-Length: 10000".into()]);
        c.write_all(&body[..4000]).unwrap();
        c.flush().unwrap();
        let _ = c.shutdown(std::net::Shutdown::Both);
    });
    let mut sink = Keep::default();
    let e = http_client::download(&get(&url, &[], 5000), &mut sink).unwrap_err();
    assert!(matches!(e, HttpError::Network(_)));
    assert_eq!(sink.body, data[..4000], "every byte that came was given");
    // The buffered call fails too, instead of handing back a short body.
    assert!(http_client::request_bytes(&get(&url, &[], 5000)).is_err());
}

/// A server that sends a little every 20 ms for as long as anyone listens.
fn endless() -> String {
    serve("/endless", |_, c| {
        write_head(c, "200 OK", &["Content-Type: audio/ogg".into(), "Transfer-Encoding: chunked".into()]);
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            if c.write_all(b"400\r\n").and_then(|_| c.write_all(&[1u8; 0x400])).and_then(|_| c.write_all(b"\r\n")).and_then(|_| c.flush()).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    })
    .0
}

#[test]
fn a_cancel_flag_from_another_thread_stops_it() {
    let url = endless();
    let cancel = Arc::new(AtomicBool::new(false));
    let c = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        c.store(true, Ordering::Relaxed);
    });
    let t = Instant::now();
    let mut sink = Keep { cancel: Some(cancel), ..Keep::default() };
    let d = http_client::download(&get(&url, &[], 20_000), &mut sink).unwrap();
    assert!(d.stopped);
    assert!(t.elapsed() < Duration::from_secs(3), "stopped after {:?}", t.elapsed());
}

#[test]
fn a_stall_ends_in_an_error_after_the_timeout() {
    let (url, _) = serve("/stall", |_, c| {
        write_head(c, "200 OK", &["Content-Length: 100000".into()]);
        c.write_all(&[3u8; 1000]).unwrap();
        c.flush().unwrap();
        std::thread::sleep(Duration::from_secs(8));
    });
    let t = Instant::now();
    let mut sink = Keep::default();
    let e = http_client::download(&get(&url, &[], 600), &mut sink).unwrap_err();
    let took = t.elapsed();
    assert!(matches!(e, HttpError::Network(_)));
    assert_eq!(sink.body.len(), 1000);
    assert!(took >= Duration::from_millis(500) && took < Duration::from_secs(5), "{took:?}");
}

#[test]
fn an_unreachable_server_is_a_network_error_without_the_url() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    let url = format!("http://127.0.0.1:{port}/rest/ping?t=secrettoken&s=secretsalt");
    let e = http_client::request_bytes(&get(&url, &[], 3000)).unwrap_err();
    let text = e.to_string();
    assert!(!text.contains("secret"), "{text}");
}

#[test]
fn a_checked_download_follows_redirects_only_to_the_addresses_allowed() {
    let (there, there_seen) = serve("/p.png", |_, c| {
        write_head(c, "200 OK", &["Content-Length: 2".into()]);
        c.write_all(b"ok").unwrap();
    });
    let to = there.clone();
    let (url, _) = serve("/p.png", move |_, c| write_head(c, "302 Found", &[format!("Location: {to}"), "Content-Length: 0".into()]));
    let mut sink = Keep::default();
    let d = http_client::download_checked(&get(&url, &[], 5000), &mut sink, &|u: &str| u == url || u == there).unwrap();
    assert_eq!((d.head.status, sink.body.as_slice()), (200, &b"ok"[..]));
    let asked = there_seen.lock().unwrap().len();
    assert!(http_client::download_checked(&get(&url, &[], 5000), &mut Keep::default(), &|u: &str| u == url).is_err());
    assert_eq!(there_seen.lock().unwrap().len(), asked, "the address not allowed is never asked");
    assert!(http_client::download_checked(&get(&there, &[], 5000), &mut Keep::default(), &|u: &str| u == url).is_err());
    assert_eq!(there_seen.lock().unwrap().len(), asked, "nor when it is the first");
}

#[test]
fn same_server_calls_refuse_other_addresses_and_follow_same_server_paths() {
    // Same scheme, host and port: followed across request, request_bytes and download.
    let (url, seen) = serve("/rest/ping.view?u=alice&t=secrettoken&s=secretsalt", |req, c| {
        if req.path().starts_with("/rest/") {
            write_head(c, "302 Found", &[format!("Location: /subsonic{}", req.path()), "Content-Length: 0".into()]);
        } else {
            write_head(c, "200 OK", &["Content-Length: 2".into()]);
            c.write_all(b"ok").unwrap();
        }
    });
    assert_eq!(http_client::request_same_server(&get(&url, &[], 5000)).unwrap().body, "ok");
    assert_eq!(http_client::request_bytes_same_server(&get(&url, &[], 5000)).unwrap().body, b"ok");
    let mut sink = Keep::default();
    let d = http_client::download_same_server(&get(&url, &[], 5000), &mut sink).unwrap();
    assert_eq!((d.head.status, sink.body.as_slice()), (200, &b"ok"[..]));
    let paths: Vec<String> = seen.lock().unwrap().iter().map(|s| s.path().to_owned()).collect();
    assert!(paths.iter().any(|p| p == "/subsonic/rest/ping.view?u=alice&t=secrettoken&s=secretsalt"), "{paths:?}");

    // Another port (another server): refused by every same-server entry point, and the query
    // string never reaches the other server.
    let (other, other_seen) = serve("/steal", |_, c| write_head(c, "200 OK", &["Content-Length: 0".into()]));
    let (url, _) = serve("/rest/ping.view?u=alice&t=secrettoken&s=secretsalt", move |req, c| {
        let query = req.path().split_once('?').map_or("", |(_, q)| q);
        let status = if query.contains("301") { "301 Moved Permanently" } else { "302 Found" };
        write_head(c, status, &[format!("Location: {other}?{query}"), "Content-Length: 0".into()]);
    });
    for e in [
        http_client::request_same_server(&get(&url, &[], 5000)).unwrap_err(),
        http_client::request_bytes_same_server(&get(&url, &[], 5000)).unwrap_err(),
        http_client::download_same_server(&get(&url, &[], 5000), &mut Keep::default()).unwrap_err(),
    ] {
        let text = e.to_string();
        assert!(text.contains("another address") && !text.contains("secret"), "{text}");
    }
    let url_301 = format!("{url}&case=301");
    let e = http_client::request_same_server(&get(&url_301, &[], 5000)).unwrap_err();
    assert!(e.to_string().contains("another address") && !e.to_string().contains("secret"), "{e}");
    assert!(other_seen.lock().unwrap().is_empty(), "the query string reached the other server: {:?}", other_seen.lock().unwrap());
}

/// A cookie a server sets is not sent back: a request carries only the caller's headers.
#[test]
fn no_cookie_is_kept_between_requests() {
    let (url, seen) = serve("/c", |_, c| {
        write_head(c, "200 OK", &["Content-Length: 2".into(), "Set-Cookie: session=1; Path=/".into()]);
        c.write_all(b"ok").unwrap();
    });
    for _ in 0..2 {
        http_client::request_bytes(&get(&url, &[], 5000)).unwrap();
    }
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert!(seen.iter().all(|s| s.header("cookie").is_none()), "{seen:?}");
}

/// Every header comes through in order, its name in lower case, a repeated one each time, for a
/// sink that asks for them; none for one that does not.
#[test]
fn every_header_comes_through_and_repeats_are_kept() {
    let (url, _) = serve("/h", |_, c| {
        write_head(c, "200 OK", &["Content-Length: 2".into(), "Set-Cookie: a=1; Path=/".into(), "Set-Cookie: b=2".into(), "X-Request-Id: 7".into()]);
        c.write_all(b"ok").unwrap();
    });
    assert!(http_client::download(&get(&url, &[], 5000), &mut Keep::default()).unwrap().head.headers.is_empty());
    let r = http_client::download(&get(&url, &[], 5000), &mut Keep { every_header: true, ..Keep::default() }).unwrap().head;
    let h: Vec<(&str, &str)> = r.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).filter(|(k, _)| k.starts_with("set-") || k.starts_with("x-")).collect();
    assert_eq!(h, [("set-cookie", "a=1; Path=/"), ("set-cookie", "b=2"), ("x-request-id", "7")]);
    assert!(r.headers.iter().any(|(k, v)| k == "content-length" && v == "2"));
}
