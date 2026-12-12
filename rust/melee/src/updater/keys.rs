//! The update signing key (Ed25519, raw public key). A key of its own: never the first-party mod key
//! (melee_modhost/src/trust.rs). The private half lives outside every repository
//! (`<workspace>/scratch/secrets/update-signing-ed25519.pem` or `$MELEE_UPDATE_SIGNING_KEY`, used by
//! tools/rust-port/release/release.py).
pub const RELEASE_KEY: [u8; 32] = [
    0xbd, 0xa4, 0xb1, 0xcd, 0x0f, 0xb0, 0x9b, 0x16, 0x17, 0x54, 0xe6, 0x32, 0x53, 0x96, 0x9c, 0x5e,
    0x70, 0xe5, 0x6e, 0xfe, 0x35, 0xa6, 0x80, 0x67, 0xbd, 0xaa, 0x1b, 0xa8, 0x18, 0xb1, 0xcf, 0x16,
];

/// The keys this build trusts: the release key, plus `MELEE_UPDATE_TEST_PUBKEY` (64 hex) in builds without `real-net`
/// only (agent and test builds; a player build never trusts anything but the release key).
pub fn trusted() -> Vec<[u8; 32]> {
    let mut v = vec![RELEASE_KEY];
    if !cfg!(feature = "real-net") {
        if let Some(k) = std::env::var("MELEE_UPDATE_TEST_PUBKEY").ok().and_then(|h| hex32(&h)) {
            v.push(k);
        }
    }
    v
}

pub fn hex32(h: &str) -> Option<[u8; 32]> {
    let h = h.trim();
    if h.len() != 64 {
        return None;
    }
    let mut k = [0u8; 32];
    for (i, b) in k.iter_mut().enumerate() {
        *b = u8::from_str_radix(h.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(k)
}
