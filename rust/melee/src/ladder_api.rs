//! A minimal melee.rs ladder API client for the melee:// screens (link_host.rs): one HTTPS GET of a JSON document,
//! turned into a few lines of text. There was no ladder client in the game to reuse: this is the smallest one, built
//! on the pieces the replay download uses (`melee_net::https::connect`, an HTTP/1.0 GET, `slippi_mm::Json`).
//!
//! * `recap/<share_id>`  -> `GET https://melee.rs/ladder/api/recaps/<share_id>`
//! * `ladder/set/mrs:<id>` -> `GET https://melee.rs/ladder/api/sets/<id>` (the endpoint name is this client's guess:
//!   docs/rust-port/notes/melee-links.md says so; the ids are `[A-Za-z0-9_-]` only, so they go into the path as-is)
//!
//! The answer is untrusted: at most [`MAX_BODY`] bytes, status 200 only (no redirects), nesting at most [`MAX_DEPTH`]
//! (the parser recurses), and what is shown is capped in lines and characters with control characters removed.
//! Needs a `real-net` build (TLS); without it nothing is resolved or contacted. `MELEE_LADDER_API_LOOPBACK=<port>`
//! sends the request as plain HTTP to 127.0.0.1:<port> instead (the tests' mock server; never another host).
use melee_net::slippi_mm::Json;
use std::io::{Read, Write};
use std::time::Duration;

pub const HOST: &str = "melee.rs";
/// The largest answer read.
pub const MAX_BODY: usize = 256 << 10;
/// The deepest nesting parsed.
pub const MAX_DEPTH: usize = 32;
/// Lines a screen shows at most, and characters per line.
pub const MAX_LINES: usize = 14;
pub const MAX_COLS: usize = 70;
const TIMEOUT: Duration = Duration::from_secs(15);

pub fn recap_path(id: &melee_links::ShareId) -> String {
    format!("/ladder/api/recaps/{}", id.as_str())
}

pub fn set_path(s: &melee_links::SetRef) -> String {
    format!("/ladder/api/sets/{}", s.id())
}

/// GET `path` from melee.rs (or the loopback mock) and parse the JSON.
pub fn get(path: &str) -> Result<Json, String> {
    if let Some(port) = std::env::var("MELEE_LADDER_API_LOOPBACK").ok().and_then(|p| p.parse::<u16>().ok()) {
        let s = std::net::TcpStream::connect_timeout(&(std::net::Ipv4Addr::LOCALHOST, port).into(), TIMEOUT).map_err(|e| format!("loopback ladder API: {e}"))?;
        s.set_read_timeout(Some(TIMEOUT)).map_err(|e| e.to_string())?;
        return get_over(s, HOST, path);
    }
    let s = melee_net::https::connect(HOST, 443, TIMEOUT)?;
    get_over(s, HOST, path)
}

/// [`get`] over a connected stream.
pub fn get_over(mut s: impl Read + Write, host: &str, path: &str) -> Result<Json, String> {
    let req = format!("GET {path} HTTP/1.0\r\nHost: {host}\r\nUser-Agent: melee-links/1\r\nAccept: application/json\r\nConnection: close\r\n\r\n");
    s.write_all(req.as_bytes()).map_err(|e| format!("{host}: {e}"))?;
    let mut buf = Vec::new();
    s.take((MAX_BODY + 16 * 1024) as u64 + 1).read_to_end(&mut buf).map_err(|e| format!("{host}: {e}"))?;
    let head_end = buf.windows(4).position(|w| w == b"\r\n\r\n").ok_or("no HTTP response")?;
    let head = std::str::from_utf8(&buf[..head_end]).map_err(|_| "a response header that is not text")?;
    let code = head.split("\r\n").next().unwrap_or("").split(' ').nth(1).unwrap_or("");
    match code {
        "200" => {}
        "404" => return Err("Not found on melee.rs.".into()),
        c => return Err(format!("{host}: HTTP {c} (redirects are not followed)")),
    }
    let body = &buf[head_end + 4..];
    if body.len() > MAX_BODY {
        return Err(format!("{host}: the answer is larger than {} KB", MAX_BODY >> 10));
    }
    parse(body)
}

/// Parse an answer body: UTF-8, nesting at most [`MAX_DEPTH`], JSON.
pub fn parse(body: &[u8]) -> Result<Json, String> {
    let t = std::str::from_utf8(body).map_err(|_| "the answer is not UTF-8")?;
    let (mut depth, mut in_str, mut esc) = (0usize, false, false);
    for c in t.bytes() {
        if in_str {
            match (esc, c) {
                (true, _) => esc = false,
                (false, b'\\') => esc = true,
                (false, b'"') => in_str = false,
                _ => {}
            }
            continue;
        }
        match c {
            b'"' => in_str = true,
            b'{' | b'[' => {
                depth += 1;
                if depth > MAX_DEPTH {
                    return Err("the answer is nested too deeply".into());
                }
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    Json::parse(t).ok_or_else(|| "the answer is not JSON".into())
}

/// Printable text: control characters dropped, at most `n` characters (an ellipsis when cut).
pub fn clean(s: &str, n: usize) -> String {
    let v: Vec<char> = s.chars().filter(|c| !c.is_control()).collect();
    if v.len() <= n {
        v.into_iter().collect()
    } else {
        v[..n.saturating_sub(3)].iter().collect::<String>() + "..."
    }
}

fn scalar(j: &Json) -> Option<String> {
    match j {
        Json::Null => Some("-".into()),
        Json::Bool(b) => Some(if *b { "yes" } else { "no" }.into()),
        Json::Num(n) if n.fract() == 0.0 && n.abs() < 1e15 => Some(format!("{n:.0}")),
        Json::Num(n) => Some(format!("{n:.2}")),
        Json::Str(s) => Some(s.clone()),
        _ => None,
    }
}

fn label(k: &str) -> String {
    let k = k.replace('_', " ");
    let mut c = k.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// The scalar fields of an object as `k v, k v` (an item of a list).
fn inline(j: &Json) -> String {
    match j {
        Json::Obj(v) => v.iter().filter_map(|(k, x)| scalar(x).map(|s| format!("{} {s}", label(k)))).collect::<Vec<_>>().join(", "),
        Json::Arr(a) => a.iter().filter_map(scalar).collect::<Vec<_>>().join(", "),
        x => scalar(x).unwrap_or_default(),
    }
}

/// A JSON document as at most [`MAX_LINES`] lines (the API's schema is not fixed here, so this shows what is there):
/// a title from `title` / `name` (else `fallback`), then the other fields in order: `Key: value` for scalars, a list
/// as `Key:` and one line per item, an object as `Key: ` and its scalar fields.
pub fn lines(j: &Json, fallback: &str) -> (String, Vec<String>) {
    let title = ["title", "name"].iter().find_map(|k| j.get(k).and_then(Json::str)).map_or_else(|| fallback.to_string(), str::to_string);
    let mut out = Vec::new();
    let mut push = |s: String| {
        if out.len() < MAX_LINES {
            out.push(clean(&s, MAX_COLS));
        }
    };
    match j {
        Json::Obj(v) => {
            for (k, x) in v {
                if k == "title" || k == "name" {
                    continue;
                }
                match x {
                    Json::Arr(items) if items.iter().any(|i| matches!(i, Json::Obj(_) | Json::Arr(_))) => {
                        push(format!("{}:", label(k)));
                        for i in items.iter().take(MAX_LINES) {
                            push(format!("  {}", inline(i)));
                        }
                    }
                    Json::Arr(_) | Json::Obj(_) => push(format!("{}: {}", label(k), inline(x))),
                    x => push(format!("{}: {}", label(k), scalar(x).unwrap_or_default())),
                }
            }
        }
        Json::Arr(items) => items.iter().for_each(|i| push(inline(i))),
        x => push(scalar(x).unwrap_or_default()),
    }
    if out.is_empty() {
        out.push("(nothing to show)".into());
    }
    (clean(&title, MAX_COLS), out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One HTTP response on a loopback port; returns the address and the request the server saw.
    fn serve_once(resp: Vec<u8>) -> (std::net::SocketAddr, std::thread::JoinHandle<String>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let a = l.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut req = Vec::new();
            let mut b = [0u8; 1024];
            while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = s.read(&mut b).unwrap();
                if n == 0 {
                    break;
                }
                req.extend_from_slice(&b[..n]);
            }
            let _ = s.write_all(&resp);
            String::from_utf8_lossy(&req).into_owned()
        });
        (a, t)
    }

    fn ok(body: &str) -> Vec<u8> {
        format!("HTTP/1.0 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
    }

    #[test]
    fn recap_fetch_and_lines() {
        let body = r#"{"title":"Weekly #12 recap","winner":"ABCD#123","score":[3,1],"games":[{"stage":"Battlefield","winner":"ABCD#123","stocks":2},{"stage":"FD","winner":"WXYZ#9","stocks":1}],"rated":true,"delta":12.5}"#;
        let (a, t) = serve_once(ok(body));
        let id = melee_links::ShareId::parse("Ab_9-x").unwrap();
        let j = get_over(std::net::TcpStream::connect(a).unwrap(), HOST, &recap_path(&id)).unwrap();
        let req = t.join().unwrap();
        assert!(req.starts_with("GET /ladder/api/recaps/Ab_9-x HTTP/1.0\r\nHost: melee.rs\r\n"), "{req}");
        let (title, l) = lines(&j, "Recap");
        assert_eq!(title, "Weekly #12 recap");
        assert_eq!(l, ["Winner: ABCD#123", "Score: 3, 1", "Games:", "  Stage Battlefield, Winner ABCD#123, Stocks 2", "  Stage FD, Winner WXYZ#9, Stocks 1", "Rated: yes", "Delta: 12.50"]);
    }

    #[test]
    fn set_path_and_refusals() {
        let s = melee_links::SetRef::parse("mrs:x1_y").unwrap();
        assert_eq!(set_path(&s), "/ladder/api/sets/x1_y");
        let (a, _t) = serve_once(b"HTTP/1.0 404 Not Found\r\n\r\n".to_vec());
        assert_eq!(get_over(std::net::TcpStream::connect(a).unwrap(), HOST, "/x").unwrap_err(), "Not found on melee.rs.");
        let (a, _t) = serve_once(b"HTTP/1.0 302 Found\r\nLocation: https://evil.example/\r\n\r\n".to_vec());
        assert!(get_over(std::net::TcpStream::connect(a).unwrap(), HOST, "/x").unwrap_err().contains("302"));
        let (a, _t) = serve_once(ok("<html>"));
        assert!(get_over(std::net::TcpStream::connect(a).unwrap(), HOST, "/x").unwrap_err().contains("not JSON"));
        let mut big = b"HTTP/1.0 200 OK\r\n\r\n\"".to_vec();
        big.extend(std::iter::repeat_n(b'a', MAX_BODY + 100));
        let (a, _t) = serve_once(big);
        assert!(get_over(std::net::TcpStream::connect(a).unwrap(), HOST, "/x").unwrap_err().contains("larger"));
        // deep nesting is refused before the recursive parser sees it; brackets inside strings do not count
        assert!(parse("[".repeat(10_000).as_bytes()).unwrap_err().contains("deeply"));
        assert!(parse(format!("{{\"a\":\"{}\"}}", "[".repeat(100)).as_bytes()).is_ok());
    }

    #[test]
    fn lines_are_capped_and_cleaned() {
        let mut o = String::from("{\"name\":\"a\\u0007b\"");
        for i in 0..40 {
            o.push_str(&format!(",\"k{i}\":\"{}\"", "x".repeat(200)));
        }
        o.push('}');
        let (t, l) = lines(&parse(o.as_bytes()).unwrap(), "Set");
        assert_eq!(t, "ab");
        assert_eq!(l.len(), MAX_LINES);
        assert!(l.iter().all(|x| x.chars().count() <= MAX_COLS && x.ends_with("...")));
        assert_eq!(lines(&Json::Obj(vec![]), "Set"), ("Set".to_string(), vec!["(nothing to show)".to_string()]));
    }
}
