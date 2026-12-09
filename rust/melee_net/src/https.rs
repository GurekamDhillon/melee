//! A TLS client stream for one HTTPS request (the melee:// replay download, melee/src/links.rs). The TLS needs the
//! `real-net` feature (rustls + webpki roots, as `slippi_mm`'s wss://); without it [`connect`] says so and nothing is
//! sent. The caller speaks HTTP over the stream.
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

/// A connected request stream.
pub trait Stream: Read + Write + Send {}
impl<T: Read + Write + Send> Stream for T {}

/// Resolve `host`, connect to `port` with `timeout` (connect, read and write), and start TLS for `host` (SNI and the
/// certificate name). Only a public address is used: a name that resolves to a loopback, private or link-local address
/// is refused, so a link cannot aim the game at the player's own network.
pub fn connect(host: &str, port: u16, timeout: Duration) -> Result<Box<dyn Stream>, String> {
    connect_with(host, port, timeout, timeout, timeout)
}

/// [`connect`] with its own connect, write and read timeouts (the ladder's replay upload: a short connect, a write
/// that may stall for a while on a slow route, an answer that comes after the whole body went out).
pub fn connect_with(host: &str, port: u16, connect: Duration, write: Duration, read: Duration) -> Result<Box<dyn Stream>, String> {
    // without TLS nothing is resolved or contacted
    if !cfg!(feature = "real-net") {
        return Err("https:// needs a build with the `real-net` feature".into());
    }
    let addrs: Vec<_> = (host, port).to_socket_addrs().map_err(|e| format!("{host}: {e}"))?.collect();
    let addr = addrs.into_iter().find(|a| is_public(a.ip()));
    let addr = addr.ok_or_else(|| format!("{host}: no public address"))?;
    let s = TcpStream::connect_timeout(&addr, connect).map_err(|e| format!("{host}: {e}"))?;
    s.set_read_timeout(Some(read)).map_err(|e| e.to_string())?;
    s.set_write_timeout(Some(write)).map_err(|e| e.to_string())?;
    tls(host, s)
}

/// Whether `ip` is a public unicast address a link download may reach. Refused: this host, private and shared
/// address space (10/8, 172.16/12, 192.168/16, CGNAT and Tailscale 100.64/10), link-local, benchmarking (198.18/15),
/// documentation, IETF protocol assignments, multicast and reserved ranges; for IPv6 also unique-local, link- and
/// site-local, multicast, documentation and discard ranges, and every form that carries an IPv4 address (IPv4-mapped
/// `::ffff:a.b.c.d`, IPv4-compatible `::a.b.c.d`, NAT64 64:ff9b::/96 and 64:ff9b:1::/48, Teredo, 6to4 to a non-public
/// IPv4), so an AAAA record cannot reach a private IPv4 network the A rule refuses.
pub fn is_public(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v) => v4_public(v),
        std::net::IpAddr::V6(v) => {
            let s = v.segments();
            if let Some(m) = v.to_ipv4_mapped() {
                return v4_public(m);
            }
            if s[..6] == [0; 6] {
                return false; // ::, ::1 and the deprecated IPv4-compatible ::a.b.c.d
            }
            if s[0] == 0x2002 {
                // 6to4: the IPv4 address it tunnels to
                return v4_public(std::net::Ipv4Addr::new((s[1] >> 8) as u8, s[1] as u8, (s[2] >> 8) as u8, s[2] as u8));
            }
            !((s[0] == 0x64 && s[1] == 0xff9b && (s[2..6] == [0; 4] || s[2] == 1)) // NAT64 (well-known and local-use)
                || (s[0] == 0x100 && s[1..4] == [0; 3]) // discard-only 100::/64
                || (s[0] == 0x2001 && s[1] == 0) // Teredo 2001::/32
                || (s[0] == 0x2001 && s[1] == 0xdb8) // documentation
                || (s[0] & 0xfe00) == 0xfc00 // unique local fc00::/7
                || (s[0] & 0xffc0) == 0xfe80 // link-local fe80::/10
                || (s[0] & 0xffc0) == 0xfec0 // site-local fec0::/10 (deprecated)
                || (s[0] & 0xff00) == 0xff00) // multicast
        }
    }
}

fn v4_public(v: std::net::Ipv4Addr) -> bool {
    let [a, b, c, _] = v.octets();
    !(a == 0 // "this network" 0/8
        || a == 10
        || a == 127
        || (a == 100 && (b & 0xc0) == 64) // shared address space / CGNAT / Tailscale 100.64/10
        || (a == 169 && b == 254)
        || (a == 172 && (b & 0xf0) == 16)
        || (a == 192 && b == 168)
        || (a == 192 && b == 0 && (c == 0 || c == 2)) // IETF assignments 192.0.0/24, TEST-NET-1
        || (a == 192 && b == 88 && c == 99) // 6to4 relay anycast (deprecated)
        || (a == 198 && (b & 0xfe) == 18) // benchmarking 198.18/15
        || (a == 198 && b == 51 && c == 100) // TEST-NET-2
        || (a == 203 && b == 0 && c == 113) // TEST-NET-3
        || a >= 224) // multicast 224/4, reserved 240/4, broadcast
}

#[cfg(feature = "real-net")]
fn tls(host: &str, s: TcpStream) -> Result<Box<dyn Stream>, String> {
    use std::sync::Arc;
    let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|e| e.to_string())?;
    let c = rustls::ClientConnection::new(Arc::new(cfg), name).map_err(|e| e.to_string())?;
    Ok(Box::new(rustls::StreamOwned::new(c, s)))
}

#[cfg(not(feature = "real-net"))]
fn tls(_host: &str, _s: TcpStream) -> Result<Box<dyn Stream>, String> {
    Err("https:// needs a build with the `real-net` feature".into())
}

#[cfg(test)]
mod tests {
    use super::is_public;

    fn p(s: &str) -> bool {
        is_public(s.parse().unwrap())
    }

    /// Security audit L3: the ranges a link download must not reach, in every spelling.
    #[test]
    fn non_public_addresses_are_refused() {
        for a in [
            "0.0.0.0", "0.1.2.3", "10.0.0.5", "100.64.0.1", "100.100.100.100", "100.127.255.255", "127.0.0.1", "169.254.1.1",
            "172.16.0.1", "172.31.255.255", "192.0.0.8", "192.0.2.1", "192.168.1.1", "198.18.0.1", "198.19.255.255",
            "198.51.100.1", "203.0.113.9", "224.0.0.1", "239.1.1.1", "240.0.0.1", "255.255.255.255",
            "::", "::1", "::10.0.0.5", "::ffff:10.0.0.5", "::ffff:127.0.0.1", "::ffff:100.64.0.1", "::ffff:192.168.0.1",
            "64:ff9b::a00:5", "64:ff9b::808:808", "64:ff9b:1::1", "100::1", "2001::1", "2001:db8::1", "2002:a00:5::1",
            "2002:c0a8:101::1", "fc00::1", "fd12:3456::1", "fe80::1", "fec0::1", "ff02::1",
        ] {
            assert!(!p(a), "{a} must be refused");
        }
    }

    #[test]
    fn public_addresses_pass() {
        for a in ["1.1.1.1", "8.8.8.8", "100.63.255.255", "100.128.0.1", "172.15.0.1", "172.32.0.1", "198.17.0.1", "198.20.0.1",
            "223.255.255.254", "::ffff:8.8.8.8", "2002:808:808::1", "2606:4700:4700::1111", "2a00:1450:4001::200e"] {
            assert!(p(a), "{a} must pass");
        }
    }
}
