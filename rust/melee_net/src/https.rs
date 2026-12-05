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
    // without TLS nothing is resolved or contacted
    if !cfg!(feature = "real-net") {
        return Err("https:// needs a build with the `real-net` feature".into());
    }
    let addrs: Vec<_> = (host, port).to_socket_addrs().map_err(|e| format!("{host}: {e}"))?.collect();
    let addr = addrs.into_iter().find(|a| match a.ip() {
        std::net::IpAddr::V4(v) => !(v.is_loopback() || v.is_private() || v.is_link_local() || v.is_unspecified() || v.is_broadcast()),
        std::net::IpAddr::V6(v) => !(v.is_loopback() || v.is_unspecified() || (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80),
    });
    let addr = addr.ok_or_else(|| format!("{host}: no public address"))?;
    let s = TcpStream::connect_timeout(&addr, timeout).map_err(|e| format!("{host}: {e}"))?;
    s.set_read_timeout(Some(timeout)).map_err(|e| e.to_string())?;
    s.set_write_timeout(Some(timeout)).map_err(|e| e.to_string())?;
    tls(host, s)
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
