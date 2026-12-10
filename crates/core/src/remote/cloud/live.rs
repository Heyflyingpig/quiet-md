//! The live feed (cloud-sync.md §3, §6.3): one WebSocket per synced library,
//! `GET /v1/libraries/:id/live`, on which the service says when another
//! device moved the head. Blocking, read with a short timeout so the thread
//! holding it can check whether to stop; the runtime reconnects and polls.

use super::super::{Error, Result};
use super::api::{self, Live};
#[cfg(not(target_os = "ios"))]
use super::super::proxy;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket, client::IntoClientRequest};

/// `base` and `library` say whose the changes are that come with a head ([`super::client::fed`]).
pub struct Feed { ws: WebSocket<MaybeTlsStream<TcpStream>>, base: String, library: String }

/// How long one [`Feed::next`] waits for a message.
pub const TICK: Duration = Duration::from_secs(5);

fn offline(e: impl std::fmt::Display) -> Error { Error::Offline(e.to_string()) }

/// Connects to the feed of `library`; `app` is the `Quiet-App` header.
pub fn connect(base: &str, token: &str, app: &str, library: &str) -> Result<Feed> {
    let (scheme, rest) = base.split_once("://").ok_or_else(|| Error::Other(format!("bad service address {base}")))?;
    let tls = scheme == "https";
    let hostport = rest.split('/').next().unwrap_or(rest);
    let addr = if hostport.contains(':') { hostport.to_string() } else { format!("{hostport}:{}", if tls { 443 } else { 80 }) };
    // Heads come with their changes, for a pull without a request ([`api::Fed`]); and who else is there.
    let url = format!("{}://{rest}/v1/libraries/{library}/live?caps={},{}", if tls { "wss" } else { "ws" }, api::CAPS_CHANGES, api::CAPS_PEERS);
    let mut req = url.as_str().into_client_request().map_err(|e| Error::Other(e.to_string()))?;
    let h = req.headers_mut();
    let val = |s: &str| s.parse().map_err(|_| Error::Other("bad header".into()));
    h.insert("Authorization", val(&format!("Bearer {token}"))?);
    h.insert(api::H_PROTOCOL, val(&api::PROTOCOL.to_string())?);
    h.insert(api::H_APP, val(app)?);
    let stream = if hostport.starts_with("localhost") || hostport.starts_with("127.") { dial(&addr)? } else { through(&addr)? };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(20)));
    let (ws, _) = tungstenite::client_tls_with_config(req, stream, None, None).map_err(|e| match e {
        tungstenite::HandshakeError::Failure(tungstenite::Error::Http(r)) => match r.status().as_u16() {
            401 | 403 => Error::Auth("sign in again".into()),
            404 | 410 => Error::NotFound("no such library".into()),
            426 => Error::Upgrade,
            s => Error::Offline(format!("live feed: HTTP {s}")),
        },
        e => offline(e),
    })?;
    let feed = |ws| Feed { ws, base: base.to_string(), library: library.to_string() };
    let sock = match ws.get_ref() { MaybeTlsStream::Plain(s) => s, MaybeTlsStream::Rustls(s) => s.get_ref(), _ => return Ok(feed(ws)) };
    let _ = sock.set_read_timeout(Some(TICK));
    Ok(feed(ws))
}

/// A connection to `addr` the way sync's requests go ([`proxy::route`]): each proxy in turn,
/// then directly when the route allows; looked at again once when none could connect.
/// iOS: directly (its system proxy and VPN apply to sockets by themselves).
#[cfg(target_os = "ios")]
fn through(addr: &str) -> Result<TcpStream> { dial(addr) }
#[cfg(not(target_os = "ios"))]
fn through(addr: &str) -> Result<TcpStream> {
    let attempt = |r: &proxy::Route| {
        let mut said = vec![];
        for way in r.ways() {
            match way.as_deref().map_or_else(|| dial(addr), |p| tunnel(p, addr)) {
                Ok(s) => return Ok(s),
                Err(e) => said.push(format!("{}: {e}", way.as_deref().unwrap_or("direct"))),
            }
        }
        Err(Error::Offline(format!("{addr}: {}", said.join("; "))))
    };
    attempt(&proxy::route()).or_else(|e| match proxy::refresh() { (r, true) => attempt(&r), _ => Err(e) })
}

fn dial(addr: &str) -> Result<TcpStream> {
    let to = addr.to_socket_addrs().map_err(offline)?.next().ok_or_else(|| Error::Offline(format!("{addr}: no address")))?;
    TcpStream::connect_timeout(&to, Duration::from_secs(15)).map_err(offline)
}

/// A connection to `addr` (`host:port`) through `proxy`: HTTP's `CONNECT`, SOCKS v5 or
/// v4a (the proxy resolving the name either way, as it may not resolve here). An HTTPS
/// proxy (TLS to the proxy itself) isn't spoken here.
#[cfg_attr(target_os = "ios", allow(dead_code))]
pub(crate) fn tunnel(proxy: &str, addr: &str) -> Result<TcpStream> {
    let (scheme, rest) = proxy.split_once("://").ok_or_else(|| Error::Other(format!("bad proxy {proxy}")))?;
    let rest = rest.split('/').next().unwrap_or(rest);
    let (auth, host) = match rest.rsplit_once('@') { Some((a, h)) => (Some(a), h), None => (None, rest) };
    let scheme = scheme.to_ascii_lowercase();
    let port = match scheme.as_str() { "http" => 80, "socks5" | "socks5h" | "socks" | "socks4" | "socks4a" => 1080, _ => return Err(Error::Offline(format!("{scheme} proxies aren't supported for the live feed"))) };
    let host = if host.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok()) { host.to_string() } else { format!("{host}:{port}") };
    let mut s = dial(&host)?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(20)));
    let (target, target_port) = addr.rsplit_once(':').and_then(|(h, p)| Some((h, p.parse::<u16>().ok()?))).ok_or_else(|| Error::Other(format!("bad address {addr}")))?;
    let read = |s: &mut TcpStream, n: usize| -> Result<Vec<u8>> { let mut b = vec![0u8; n]; s.read_exact(&mut b).map_err(|e| Error::Offline(format!("proxy: {e}")))?; Ok(b) };
    let write = |s: &mut TcpStream, b: &[u8]| s.write_all(b).map_err(offline);
    match scheme.as_str() {
        "http" => {
            let mut req = format!("CONNECT {addr} HTTP/1.1\r\nHost: {addr}\r\n");
            if let Some(a) = auth {
                use base64::Engine;
                req += &format!("Proxy-Authorization: Basic {}\r\n", base64::engine::general_purpose::STANDARD.encode(a));
            }
            req += "\r\n";
            write(&mut s, req.as_bytes())?;
            // The reply's head, byte by byte, so nothing of what follows is read.
            let mut head = vec![];
            let mut b = [0u8];
            while !head.ends_with(b"\r\n\r\n") {
                if head.len() > 8192 || s.read(&mut b).map_err(offline)? == 0 { return Err(Error::Offline("proxy closed the connection".into())) }
                head.push(b[0]);
            }
            let status = String::from_utf8_lossy(&head);
            let status = status.lines().next().unwrap_or("");
            if status.split_whitespace().nth(1) != Some("200") { return Err(Error::Offline(format!("proxy: {status}"))) }
        }
        "socks4" | "socks4a" => {
            // SOCKS4a: the address 0.0.0.1 and the name after the user id.
            let mut req = vec![4, 1];
            req.extend(target_port.to_be_bytes());
            req.extend([0, 0, 0, 1]);
            req.extend(auth.unwrap_or("").as_bytes());
            req.push(0);
            req.extend(target.as_bytes());
            req.push(0);
            write(&mut s, &req)?;
            let r = read(&mut s, 8)?;
            if r[1] != 0x5a { return Err(Error::Offline(format!("proxy: SOCKS4 refused ({:#x})", r[1]))) }
        }
        _ => {
            let creds = auth.map(|a| a.split_once(':').unwrap_or((a, "")));
            write(&mut s, if creds.is_some() { &[5, 2, 0, 2] } else { &[5, 1, 0] })?;
            let r = read(&mut s, 2)?;
            match (r[0], r[1]) {
                (5, 0) => {}
                (5, 2) if let Some((u, p)) = creds => {
                    let mut a = vec![1, u.len() as u8];
                    a.extend(u.as_bytes());
                    a.push(p.len() as u8);
                    a.extend(p.as_bytes());
                    write(&mut s, &a)?;
                    if read(&mut s, 2)?[1] != 0 { return Err(Error::Offline("proxy: SOCKS5 refused the user name and password".into())) }
                }
                _ => return Err(Error::Offline("proxy: SOCKS5 offered no way to connect".into())),
            }
            let name = target.trim_start_matches('[').trim_end_matches(']');
            let mut req = vec![5, 1, 0, 3, name.len() as u8];
            req.extend(name.as_bytes());
            req.extend(target_port.to_be_bytes());
            write(&mut s, &req)?;
            let r = read(&mut s, 4)?;
            if r[1] != 0 { return Err(Error::Offline(format!("proxy: SOCKS5 refused ({})", r[1]))) }
            let left = match r[3] { 1 => 4, 4 => 16, 3 => read(&mut s, 1)?[0] as usize, _ => return Err(Error::Offline("proxy: bad SOCKS5 reply".into())) };
            read(&mut s, left + 2)?;
        }
    }
    Ok(s)
}

impl Feed {
    /// The next message, or None when none came within [`TICK`]. Err when the connection is gone.
    pub fn read(&mut self) -> Result<Option<Live>> {
        match self.ws.read() {
            Ok(Message::Text(t)) => Ok(serde_json::from_str(t.as_str()).ok()),
            // A head with its changes, kept for the pull it sets off.
            Ok(Message::Binary(b)) => Ok(super::client::fed(&self.base, &self.library, &b).ok().map(|h| Live::Head { commit: h.commit, seq: h.seq })),
            Ok(Message::Close(_)) => Err(Error::Offline("the live feed closed".into())),
            Ok(_) => Ok(None),
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Ok(None),
            Err(e) => Err(offline(e)),
        }
    }

    /// Keeps the connection (and any proxy on the way) awake: a WebSocket ping, answered by the edge.
    pub fn ping(&mut self) -> Result<()> { self.ws.send(Message::Ping(Vec::new().into())).map_err(offline) }

    pub fn close(mut self) { let _ = self.ws.close(None); let _ = self.ws.flush(); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// A one-shot proxy on a free port: `serve` reads the client's handshake, says what it asked for and answers.
    fn proxy_once(serve: impl FnOnce(&mut TcpStream) -> String + Send + 'static) -> (u16, std::thread::JoinHandle<String>) {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        (port, std::thread::spawn(move || { let (mut s, _) = l.accept().unwrap(); let asked = serve(&mut s); let _ = s.write_all(b"hello"); asked }))
    }
    fn take(s: &mut TcpStream, n: usize) -> Vec<u8> { let mut b = vec![0; n]; s.read_exact(&mut b).unwrap(); b }
    fn hello(mut s: TcpStream) -> String { let mut b = [0u8; 5]; s.read_exact(&mut b).unwrap(); String::from_utf8_lossy(&b).into() }

    /// The feed asks for heads with their changes; one that comes so is kept for the pull and read as a head.
    #[test]
    #[allow(clippy::result_large_err)] // tungstenite's handshake callback
    fn a_head_with_its_changes_is_kept_for_the_pull() {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let mut asked = String::new();
            let mut ws = tungstenite::accept_hdr(s, |r: &tungstenite::handshake::server::Request, a| { asked = r.uri().to_string(); Ok(a) }).unwrap();
            ws.send(Message::Text(r#"{"type":"head","commit":null,"seq":0}"#.into())).unwrap();
            let c = api::Changes { head: api::Head { commit: Some("c".repeat(40)), seq: 7 }, to: Some("c".repeat(40)), changes: Some(vec![]) };
            ws.send(Message::Binary(api::encode_framed(&api::Fed { from: Some("b".repeat(40)), changes: c }, &[]).into())).unwrap();
            let _ = ws.read();
            asked
        });
        let lib = format!("lib-{}", uuid::Uuid::new_v4().simple());
        let mut feed = connect(&format!("http://127.0.0.1:{port}"), "t", "0.0.0/test", &lib).unwrap();
        let mut got = vec![];
        while got.len() < 2 { if let Some(m) = feed.read().unwrap() { got.push(m) } }
        assert_eq!(got, [Live::Head { commit: None, seq: 0 }, Live::Head { commit: Some("c".repeat(40)), seq: 7 }]);
        feed.close();
        assert_eq!(server.join().unwrap(), format!("/v1/libraries/{lib}/live?caps=changes,peers"));
    }

    #[test]
    fn the_live_feed_tunnels_through_socks5_socks4a_and_http_proxies() {
        // SOCKS5 with a user name: the name goes to the proxy, not resolved here.
        let (port, asked) = proxy_once(|s| {
            assert_eq!(take(s, 4), [5, 2, 0, 2]);
            s.write_all(&[5, 2]).unwrap();
            let (u, p) = { let h = take(s, 2); let u = take(s, h[1] as usize); let pl = take(s, 1)[0] as usize; (u, take(s, pl)) };
            s.write_all(&[1, 0]).unwrap();
            let h = take(s, 5);
            let name = take(s, h[4] as usize);
            let port = take(s, 2);
            s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
            format!("{}:{} {}:{}", String::from_utf8_lossy(&u), String::from_utf8_lossy(&p), String::from_utf8_lossy(&name), u16::from_be_bytes([port[0], port[1]]))
        });
        assert_eq!(hello(tunnel(&format!("socks5h://me:pw@127.0.0.1:{port}"), "api.quiet.md:443").unwrap()), "hello");
        assert_eq!(asked.join().unwrap(), "me:pw api.quiet.md:443");
        // SOCKS4a: 0.0.0.1, then the name after the (empty) user id.
        let (port, asked) = proxy_once(|s| {
            let h = take(s, 8);
            assert_eq!((h[0], h[1], &h[4..8]), (4, 1, &[0u8, 0, 0, 1][..]));
            let mut rest = vec![];
            while rest.iter().filter(|b| **b == 0).count() < 2 { rest.extend(take(s, 1)) }
            s.write_all(&[0, 0x5a, 0, 0, 0, 0, 0, 0]).unwrap();
            String::from_utf8_lossy(&rest[1..rest.len() - 1]).into()
        });
        assert_eq!(hello(tunnel(&format!("socks4a://127.0.0.1:{port}"), "api.quiet.md:443").unwrap()), "hello");
        assert_eq!(asked.join().unwrap(), "api.quiet.md");
        // HTTP CONNECT; a refusal is an error.
        let (port, asked) = proxy_once(|s| {
            let mut head = vec![];
            while !head.ends_with(b"\r\n\r\n") { head.extend(take(s, 1)) }
            s.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").unwrap();
            String::from_utf8_lossy(&head).lines().next().unwrap().to_string()
        });
        assert_eq!(hello(tunnel(&format!("http://127.0.0.1:{port}"), "api.quiet.md:443").unwrap()), "hello");
        assert_eq!(asked.join().unwrap(), "CONNECT api.quiet.md:443 HTTP/1.1");
        let (port, _) = proxy_once(|s| { s.write_all(&[5, 0xff]).unwrap(); String::new() });
        assert!(matches!(tunnel(&format!("socks5h://127.0.0.1:{port}"), "api.quiet.md:443"), Err(Error::Offline(_))));
        assert!(tunnel("https://127.0.0.1:1", "api.quiet.md:443").is_err());
    }
}
