//! First-party mods (security audit M4). A mod's capabilities used to be whatever its manifest declared, so any
//! `.wasm` in the mods folder could claim UI_HOST (relaunch into netplay or spectate any address, toggle other mods,
//! start Nucleus installs), keyboard capture or input injection. Those are now granted only to a first-party mod:
//! one carrying the first-party signature (tools/rust-port/modhost/sign_mod.py, run by build_mods.sh). Any other mod
//! loads with the safe capabilities ([`SENSITIVE`] removed, no keyboard capture).
//!
//! The signature is Ed25519 over the module's bytes, appended as a trailing custom section `gd_sig`
//! (`00 47 06 "gd_sig"` + 64 bytes), which the wasm runtime skips. The public key is compiled in here; the private key
//! never enters the repository.
//!
//! Without the `signed-only` feature (which the game's `real-net` turns on: every owner, candidate and player build)
//! an unsigned mod counts as first-party too, so agent and development builds keep loading a lane's own unsigned mod
//! builds as before; those builds never reach a real network or a player.
use crate::pres::{FEATURE_LAB_INPUT, FEATURE_UI_HOST, FEATURE_UI_SIM_INPUT};

/// Features only a first-party mod keeps: UI_HOST (host requests: netplay join / spectate, mod toggles, Nucleus),
/// UI_SIM_INPUT and LAB_INPUT (input injection). Keyboard capture (`CAP_KEYBOARD`) is checked separately.
pub const SENSITIVE: u32 = FEATURE_UI_HOST | FEATURE_UI_SIM_INPUT | FEATURE_LAB_INPUT;

/// A host-only bit in a loaded mod's feature word: the mod is first-party. Never declarable (manifests are masked to
/// the UI / Lab bits first).
pub const FIRST_PARTY: u32 = 1 << 31;

/// The first-party mod signing key (Ed25519, raw public key).
const PUBLIC_KEY: [u8; 32] = [
    0xc4, 0xee, 0x87, 0xd9, 0x8e, 0xe2, 0x48, 0xde, 0xfb, 0xa3, 0xad, 0x3e, 0xe7, 0x28, 0x74, 0xb7,
    0xa4, 0x46, 0xf8, 0x06, 0x3e, 0x9a, 0x80, 0xaa, 0x61, 0x7e, 0x9f, 0xc5, 0x96, 0xda, 0x55, 0xaa,
];

/// The trailing section's header: custom section id 0, size 71, name length 6, "gd_sig".
const TAG: [u8; 9] = [0x00, 0x47, 0x06, b'g', b'd', b'_', b's', b'i', b'g'];
const SIG_LEN: usize = 64;

/// Whether `bytes` (a whole `.wasm` file) is a first-party mod.
pub fn first_party(bytes: &[u8]) -> bool {
    signed(bytes, &PUBLIC_KEY) || !cfg!(feature = "signed-only")
}

/// Whether `bytes` ends in a `gd_sig` section holding a valid signature by `key` over everything before it.
pub fn signed(bytes: &[u8], key: &[u8; 32]) -> bool {
    let Some(at) = bytes.len().checked_sub(TAG.len() + SIG_LEN) else { return false };
    if bytes[at..at + TAG.len()] != TAG {
        return false;
    }
    let sig = &bytes[at + TAG.len()..];
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key).verify(&bytes[..at], sig).is_ok()
}

/// `features` as granted: the sensitive bits removed unless the mod is first-party, which is marked [`FIRST_PARTY`].
pub fn grant(features: u32, first_party: bool) -> u32 {
    if first_party {
        features | FIRST_PARTY
    } else {
        features & !SENSITIVE & !FIRST_PARTY
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::KeyPair;

    fn sign(body: &[u8], kp: &ring::signature::Ed25519KeyPair) -> Vec<u8> {
        let mut v = body.to_vec();
        v.extend_from_slice(&TAG);
        v.extend_from_slice(kp.sign(body).as_ref());
        v
    }

    #[test]
    fn signature_checks() {
        let rng = ring::rand::SystemRandom::new();
        let kp = ring::signature::Ed25519KeyPair::from_pkcs8(ring::signature::Ed25519KeyPair::generate_pkcs8(&rng).unwrap().as_ref()).unwrap();
        let key: [u8; 32] = kp.public_key().as_ref().try_into().unwrap();
        let body = b"\0asm\x01\0\0\0".to_vec();
        let s = sign(&body, &kp);
        assert!(signed(&s, &key));
        // the real key does not accept another key's signature
        assert!(!signed(&s, &PUBLIC_KEY));
        // a changed byte, a missing signature, a truncated file
        let mut t = s.clone();
        t[5] ^= 1;
        assert!(!signed(&t, &key));
        assert!(!signed(&body, &key));
        assert!(!signed(&s[..s.len() - 1], &key));
        assert!(!signed(&[], &key));
    }

    /// The mods build_mods.sh signed (sign_mod.py, openssl) verify against the compiled-in key; skipped when none is built
    /// or the machine has no signing key.
    #[test]
    fn built_mods_verify() {
        let d = concat!(env!("CARGO_MANIFEST_DIR"), "/../../build/mods");
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for p in rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "wasm")) {
            let b = std::fs::read(&p).unwrap();
            if b.len() > TAG.len() + SIG_LEN && b[b.len() - TAG.len() - SIG_LEN..b.len() - SIG_LEN] == TAG {
                assert!(signed(&b, &PUBLIC_KEY), "{}: signed, but not by the first-party key", p.display());
            }
        }
    }

    #[test]
    fn third_party_loses_sensitive_bits() {
        use crate::pres::{FEATURE_LAB, FEATURE_UI_DRAW, FEATURE_UI_SCENE};
        let asked = FEATURE_UI_DRAW | FEATURE_UI_SCENE | FEATURE_LAB | SENSITIVE;
        assert_eq!(grant(asked, false), FEATURE_UI_DRAW | FEATURE_UI_SCENE | FEATURE_LAB);
        assert_eq!(grant(asked | FIRST_PARTY, false) & FIRST_PARTY, 0);
        assert_eq!(grant(asked, true), asked | FIRST_PARTY);
    }
}
