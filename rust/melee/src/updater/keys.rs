//! The update signing key (Ed25519, raw public key). A key of its own: never the first-party mod key
//! (melee_modhost/src/trust.rs). The private half lives outside every repository
//! (`<workspace>/scratch/secrets/update-signing-ed25519.pem` or `$MELEE_UPDATE_SIGNING_KEY`, used by
//! tools/rust-port/release/release.py).
//! Replaced for 0.1.12 because the first private half was lost: builds up to 0.1.11 trust only that one, so they refuse
//! every later manifest and need one download by hand.
pub const RELEASE_KEY: [u8; 32] = [
    0x3f, 0xf2, 0x06, 0xf8, 0xbd, 0x0c, 0xde, 0x6c, 0x7d, 0xcd, 0x2b, 0x7b, 0xef, 0x7e, 0x39, 0xb8,
    0x6e, 0x05, 0x63, 0x64, 0xc2, 0x44, 0xdd, 0x24, 0x45, 0x57, 0xfa, 0x64, 0x79, 0xef, 0xf7, 0x19,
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
