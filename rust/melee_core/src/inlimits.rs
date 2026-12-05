//! Size and depth caps for text and messages that come from disk or the network (hardening): JSON documents
//! (settings, mod manifests, catalogs, server answers) and WebSocket messages. One place for the numbers, so every
//! reader refuses the same things.

/// Largest JSON document any reader accepts (bytes). The biggest real ones (a Nucleus catalog page, a boss IR file)
/// are a few hundred KB.
pub const JSON_MAX_BYTES: usize = 16 << 20;
/// Deepest JSON nesting (objects and arrays) any reader accepts. Real documents nest under 10; the recursive readers
/// would otherwise overflow the stack on `[[[[...` from a file or a server.
pub const JSON_MAX_DEPTH: u32 = 64;

/// Largest WebSocket frame payload a client reads (bytes); a longer frame is skipped unread, with a log line.
pub const WS_MAX_FRAME: u64 = 1 << 20;
/// Largest WebSocket message (bytes, all its fragments); a longer one is dropped with a log line.
pub const WS_MAX_MESSAGE: usize = 1 << 20;
/// Longest HTTP upgrade answer (status line and headers) a WebSocket client waits for.
pub const WS_MAX_HANDSHAKE: usize = 16 << 10;

/// `Err` when `len` bytes are more than [`JSON_MAX_BYTES`].
pub fn json_size_ok(len: usize) -> Result<(), String> {
    if len > JSON_MAX_BYTES {
        Err(format!("JSON input of {len} bytes is over the {JSON_MAX_BYTES}-byte cap"))
    } else {
        Ok(())
    }
}

/// Read a file of at most `max` bytes: an error (nothing read) when it is longer, so an oversized file never fills
/// memory first.
pub fn read_capped(path: &std::path::Path, max: usize) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let f = std::fs::File::open(path)?;
    let too_big = || std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{} is over the {max}-byte cap", path.display()));
    if f.metadata().is_ok_and(|m| m.len() > max as u64) {
        return Err(too_big());
    }
    let mut v = Vec::new();
    f.take(max as u64 + 1).read_to_end(&mut v)?;
    if v.len() > max {
        return Err(too_big());
    }
    Ok(v)
}

/// A JSON text file (UTF-8), at most [`JSON_MAX_BYTES`].
pub fn read_json_file(path: impl AsRef<std::path::Path>) -> std::io::Result<String> {
    let v = read_capped(path.as_ref(), JSON_MAX_BYTES)?;
    String::from_utf8(v).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    #[test]
    fn capped_read_refuses_long_files() {
        let dir = std::env::temp_dir().join(format!("inlimits-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("x.json");
        std::fs::write(&p, vec![b' '; 100]).unwrap();
        assert!(super::read_capped(&p, 100).is_ok());
        assert!(super::read_capped(&p, 99).is_err());
        assert!(super::json_size_ok(super::JSON_MAX_BYTES + 1).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
