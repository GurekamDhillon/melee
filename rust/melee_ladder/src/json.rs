//! The in-repo JSON value and its parser (a copy of `melee_net::slippi_mm`'s `Json`, `quote` and of
//! `melee_net::yougame_relay::b64`, which the ladder code used; those stay where they are for the rest of the game).
//! The caps are this crate's copy of `melee_core::inlimits` (the same numbers: `melee`'s tests check that the copies
//! agree).
/// A tiny JSON value (what the server sends: objects, arrays, strings, numbers, bools, null).
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn get(&self, k: &str) -> Option<&Json> {
        match self {
            Json::Obj(v) => v.iter().find(|(a, _)| a == k).map(|(_, b)| b),
            _ => None,
        }
    }
    pub fn str(&self) -> Option<&str> {
        if let Json::Str(s) = self { Some(s) } else { None }
    }
    pub fn num(&self) -> Option<f64> {
        if let Json::Num(n) = self { Some(*n) } else { None }
    }
    pub fn bool(&self) -> Option<bool> {
        if let Json::Bool(b) = self { Some(*b) } else { None }
    }
    pub fn arr(&self) -> &[Json] {
        if let Json::Arr(a) = self { a } else { &[] }
    }

    /// None on a syntax error, input over [`crate::inlimits::JSON_MAX_BYTES`], or nesting deeper than
    /// [`crate::inlimits::JSON_MAX_DEPTH`] (a server's `[[[[...` would otherwise overflow the stack).
    pub fn parse(s: &str) -> Option<Json> {
        crate::inlimits::json_size_ok(s.len()).ok()?;
        Self::parse_capped(s, usize::MAX)
    }

    /// [`Json::parse`] with its own size cap `max` instead of [`crate::inlimits::JSON_MAX_BYTES`] (a reader that
    /// already capped the input, as the broadcast viewer's catch-up messages; the depth cap stays).
    pub fn parse_capped(s: &str, max: usize) -> Option<Json> {
        if s.len() > max {
            return None;
        }
        let b = s.as_bytes();
        let mut i = 0;
        let v = parse_value(b, &mut i, 0)?;
        skip_ws(b, &mut i);
        (i == b.len()).then_some(v)
    }
}

fn skip_ws(b: &[u8], i: &mut usize) {
    while *i < b.len() && b[*i].is_ascii_whitespace() {
        *i += 1;
    }
}

fn parse_str(b: &[u8], i: &mut usize) -> Option<String> {
    if b.get(*i) != Some(&b'"') {
        return None;
    }
    *i += 1;
    let mut out: Vec<u8> = Vec::new();
    while *i < b.len() {
        let c = b[*i];
        *i += 1;
        match c {
            b'"' => return String::from_utf8(out).ok(),
            b'\\' => {
                let e = *b.get(*i)?;
                *i += 1;
                match e {
                    b'n' => out.push(b'\n'),
                    b't' => out.push(b'\t'),
                    b'r' => out.push(b'\r'),
                    b'b' => out.push(8),
                    b'f' => out.push(12),
                    b'u' => {
                        let h = std::str::from_utf8(b.get(*i..*i + 4)?).ok()?;
                        *i += 4;
                        let c = char::from_u32(u32::from_str_radix(h, 16).ok()?).unwrap_or('?');
                        let mut t = [0u8; 4];
                        out.extend_from_slice(c.encode_utf8(&mut t).as_bytes());
                    }
                    o => out.push(o),
                }
            }
            o => out.push(o),
        }
    }
    None
}

fn parse_value(b: &[u8], i: &mut usize, depth: u32) -> Option<Json> {
    if depth >= crate::inlimits::JSON_MAX_DEPTH {
        return None;
    }
    skip_ws(b, i);
    match *b.get(*i)? {
        b'{' => {
            *i += 1;
            let mut v = Vec::new();
            loop {
                skip_ws(b, i);
                if b.get(*i) == Some(&b'}') {
                    *i += 1;
                    return Some(Json::Obj(v));
                }
                let k = parse_str(b, i)?;
                skip_ws(b, i);
                if b.get(*i) != Some(&b':') {
                    return None;
                }
                *i += 1;
                v.push((k, parse_value(b, i, depth + 1)?));
                skip_ws(b, i);
                match b.get(*i) {
                    Some(b',') => *i += 1,
                    Some(b'}') => {}
                    _ => return None,
                }
            }
        }
        b'[' => {
            *i += 1;
            let mut v = Vec::new();
            loop {
                skip_ws(b, i);
                if b.get(*i) == Some(&b']') {
                    *i += 1;
                    return Some(Json::Arr(v));
                }
                v.push(parse_value(b, i, depth + 1)?);
                skip_ws(b, i);
                match b.get(*i) {
                    Some(b',') => *i += 1,
                    Some(b']') => {}
                    _ => return None,
                }
            }
        }
        b'"' => parse_str(b, i).map(Json::Str),
        b't' if b[*i..].starts_with(b"true") => {
            *i += 4;
            Some(Json::Bool(true))
        }
        b'f' if b[*i..].starts_with(b"false") => {
            *i += 5;
            Some(Json::Bool(false))
        }
        b'n' if b[*i..].starts_with(b"null") => {
            *i += 4;
            Some(Json::Null)
        }
        _ => {
            let s = *i;
            while *i < b.len() && (b[*i].is_ascii_digit() || b"+-.eE".contains(&b[*i])) {
                *i += 1;
            }
            std::str::from_utf8(&b[s..*i]).ok()?.parse().ok().map(Json::Num)
        }
    }
}

/// JSON string literal.
pub fn quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o += "\\\"",
            '\\' => o += "\\\\",
            c if (c as u32) < 0x20 => o += &format!("\\u{:04x}", c as u32),
            c => o.push(c),
        }
    }
    o + "\""
}

/// Standard base64 with padding (the alphabet `+/`).
pub fn b64(d: &[u8]) -> String {
    let mut o = String::with_capacity(d.len().div_ceil(3) * 4);
    for c in d.chunks(3) {
        let v = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        o.push(B64[(v >> 18 & 63) as usize] as char);
        o.push(B64[(v >> 12 & 63) as usize] as char);
        o.push(if c.len() > 1 { B64[(v >> 6 & 63) as usize] as char } else { '=' });
        o.push(if c.len() > 2 { B64[(v & 63) as usize] as char } else { '=' });
    }
    o
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_caps_and_quote() {
        let j = Json::parse(r#" {"a":[1,-2.5e1,true,null],"b":"x\"é\n","c":{}} "#).unwrap();
        assert_eq!(j.get("a").unwrap().arr(), &[Json::Num(1.0), Json::Num(-25.0), Json::Bool(true), Json::Null]);
        assert_eq!(j.get("b").and_then(Json::str), Some("x\"\u{e9}\n"));
        assert_eq!(j.get("c"), Some(&Json::Obj(Vec::new())));
        assert!(Json::parse("{\"a\":1} x").is_none() && Json::parse("[1 2]").is_none());
        let deep = |n: usize| format!("{}1{}", "[".repeat(n), "]".repeat(n));
        assert!(Json::parse(&deep(crate::inlimits::JSON_MAX_DEPTH as usize - 1)).is_some());
        assert!(Json::parse(&deep(crate::inlimits::JSON_MAX_DEPTH as usize)).is_none());
        assert_eq!(quote("a\"b\\c\u{1}"), "\"a\\\"b\\\\c\\u0001\"");
        assert_eq!((b64(b"f"), b64(b"fo"), b64(b"foo"), b64(&[0xfb, 0xff])), ("Zg==".into(), "Zm8=".into(), "Zm9v".into(), "+/8=".into()));
    }
}
