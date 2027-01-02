//! The signed update manifest (design: _research/melee-rs-download-and-updater-2026-12-10.md §1 #4-5).
//!
//! `latest.json` is an envelope `{"schema":1,"key":"<id>","payload":"<manifest JSON as a string>","sig":"<base64>"}`.
//! The signature is Ed25519 over `MESSAGE_PREFIX + payload`, by the update key (keys.rs), never the mod key. One file,
//! so a mirror can never pair a new manifest with an old signature. Everything the client acts on (version, channel,
//! archive URL, size, sha256, required) is inside the signed payload; the envelope's other fields are hints only.
use melee_net::slippi_mm::Json;

/// Domain separation: a signature made for anything else (a mod, a ladder request) never verifies as a manifest.
pub const MESSAGE_PREFIX: &[u8] = b"melee-rs update v1\n";
pub const PRODUCT: &str = "melee-rs";
/// The largest envelope read (a manifest is a few KB; releases.json is never fetched by the game).
pub const MAX_ENVELOPE: usize = 64 << 10;

/// This build's platform key in `platforms`.
pub const PLATFORM: &str = if cfg!(windows) { "windows-x64" } else { "linux-x64" };

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Archive {
    pub file: String,
    pub url: String,
    pub size: u64,
    /// lowercase hex
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub channel: String,
    pub version: Version,
    pub date: String,
    /// monotonic per channel (unix seconds at signing): a replayed older manifest has a lower seq
    pub seq: u64,
    pub netplay_protocol: u32,
    pub min_netplay_version: Option<Version>,
    pub required: bool,
    pub notes: String,
    /// this platform's archive (None: the release has no build for this platform)
    pub archive: Option<Archive>,
}

/// A three-part release version (Hero's release-versioning.md: three integers, compared as integers).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    /// Exactly `a.b.c`, each 1-6 digits. Anything else (a suffix, a 4th part, an empty part) is not a release version.
    pub fn parse(s: &str) -> Option<Version> {
        let mut it = s.trim().split('.');
        let mut p = [0u32; 3];
        for slot in p.iter_mut() {
            let x = it.next()?;
            if x.is_empty() || x.len() > 6 || !x.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            *slot = x.parse().ok()?;
        }
        it.next().is_none().then_some(Version(p[0], p[1], p[2]))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// This build's release version (`rust/RELEASE_VERSION`, bumped by the release tool).
pub fn current() -> Version {
    Version::parse(include_str!("../../../RELEASE_VERSION")).unwrap_or(Version(0, 0, 0))
}

fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// Verify `envelope` against `keys` (raw Ed25519 public keys) and parse it for `channel`. Every refusal says why
/// (for the log; the player sees only "no update").
pub fn verify(envelope: &[u8], keys: &[[u8; 32]], channel: &str) -> Result<Manifest, String> {
    parse_payload(&payload(envelope, MAX_ENVELOPE, MESSAGE_PREFIX, keys)?, channel)
}

/// The signed text in an envelope of at most `max` bytes, for the use that `prefix` names.
pub fn payload(envelope: &[u8], max: usize, prefix: &[u8], keys: &[[u8; 32]]) -> Result<String, String> {
    if envelope.len() > max {
        return Err("manifest too large".into());
    }
    let text = std::str::from_utf8(envelope).map_err(|_| "manifest is not UTF-8")?;
    let env = Json::parse_capped(text, max).ok_or("manifest is not JSON")?;
    let payload = env.get("payload").and_then(Json::str).ok_or("manifest has no payload")?;
    let sig = env.get("sig").and_then(Json::str).and_then(b64_decode).ok_or("manifest has no signature")?;
    if sig.len() != 64 {
        return Err("bad signature length".into());
    }
    let msg = [prefix, payload.as_bytes()].concat();
    let ok = keys.iter().any(|k| ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, k).verify(&msg, &sig).is_ok());
    if !ok {
        return Err("bad signature".into());
    }
    Ok(payload.into())
}

fn parse_payload(payload: &str, channel: &str) -> Result<Manifest, String> {
    let p = Json::parse_capped(payload, MAX_ENVELOPE).ok_or("payload is not JSON")?;
    let s = |k: &str| p.get(k).and_then(Json::str);
    if p.get("schema").and_then(Json::num) != Some(1.0) {
        return Err("unknown manifest schema".into());
    }
    if s("product") != Some(PRODUCT) {
        return Err("manifest is for another product".into());
    }
    let ch = s("channel").ok_or("no channel")?;
    if ch != channel {
        return Err(format!("manifest is for channel {ch}, asked {channel}"));
    }
    let version = s("version").and_then(Version::parse).ok_or("bad version")?;
    let seq = p.get("seq").and_then(Json::num).filter(|n| *n >= 0.0 && n.fract() == 0.0).ok_or("bad seq")? as u64;
    let archive = match p.get("platforms").and_then(|x| x.get(PLATFORM)) {
        None => None,
        Some(a) => {
            let g = |k: &str| a.get(k).and_then(Json::str).map(str::to_string);
            let sha = g("sha256").filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())).ok_or("bad sha256")?.to_ascii_lowercase();
            let size = a.get("size").and_then(Json::num).filter(|n| *n > 0.0 && *n < 2e9 && n.fract() == 0.0).ok_or("bad size")? as u64;
            let file = g("file").filter(|f| safe_file_name(f)).ok_or("bad file name")?;
            let url = g("url").ok_or("no url")?;
            Some(Archive { file, url, size, sha256: sha })
        }
    };
    let notes: String = s("notes").unwrap_or("").chars().filter(|c| !c.is_control() || *c == '\n').take(2000).collect();
    Ok(Manifest {
        channel: ch.into(),
        version,
        date: s("date").unwrap_or("").chars().take(10).collect(),
        seq,
        netplay_protocol: p.get("netplay_protocol").and_then(Json::num).unwrap_or(0.0) as u32,
        min_netplay_version: s("min_netplay_version").and_then(Version::parse),
        required: p.get("required").and_then(Json::bool).unwrap_or(false),
        notes,
        archive,
    })
}

/// `melee-rs-<x.y.z>-<platform>.<zip|tar.gz>` only.
pub fn safe_file_name(f: &str) -> bool {
    let Some(rest) = f.strip_prefix("melee-rs-") else { return false };
    let Some((ver, tail)) = rest.split_once('-') else { return false };
    Version::parse(ver).is_some() && matches!(tail, "windows-x64.zip" | "linux-x64.tar.gz")
}

/// What the client does with a verified manifest, given the running version, the highest seq already seen on this
/// channel and a version already known to be bad (it failed to start here).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Offer {
    /// nothing newer (or the same version, or older: never offered)
    UpToDate,
    /// a replayed or frozen manifest (seq went backwards): ignored
    Stale,
    /// newer, but it failed to start on this PC before; wait for the next one
    KnownBad,
    /// newer, but no build for this platform
    NoBuild,
    Update { required: bool },
}

pub fn decide(m: &Manifest, running: Version, seen_seq: u64, bad: Option<Version>) -> Offer {
    if m.seq < seen_seq {
        return Offer::Stale;
    }
    if m.version <= running {
        return Offer::UpToDate;
    }
    if bad == Some(m.version) {
        return Offer::KnownBad;
    }
    if m.archive.is_none() {
        return Offer::NoBuild;
    }
    let below_min = m.min_netplay_version.is_some_and(|min| running < min);
    Offer::Update { required: m.required || below_min }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ring::signature::KeyPair;

    pub fn keypair() -> ring::signature::Ed25519KeyPair {
        let rng = ring::rand::SystemRandom::new();
        ring::signature::Ed25519KeyPair::from_pkcs8(ring::signature::Ed25519KeyPair::generate_pkcs8(&rng).unwrap().as_ref()).unwrap()
    }

    fn b64(d: &[u8]) -> String {
        const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut s = String::new();
        for c in d.chunks(3) {
            let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
            for i in 0..4 {
                if i <= c.len() {
                    s.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
                } else {
                    s.push('=');
                }
            }
        }
        s
    }

    pub fn payload(ver: &str, ch: &str, seq: u64, required: bool) -> String {
        format!(
            r#"{{"schema":1,"product":"melee-rs","channel":"{ch}","version":"{ver}","date":"2026-12-10","seq":{seq},"netplay_protocol":9,"min_netplay_version":"0.1.0","required":{required},"notes":"n","platforms":{{"{PLATFORM}":{{"file":"melee-rs-{ver}-{PLATFORM}.{ext}","url":"https://example.org/a","size":10,"sha256":"{h}"}}}}}}"#,
            ext = if cfg!(windows) { "zip" } else { "tar.gz" },
            h = "ab".repeat(32)
        )
    }

    pub fn envelope(kp: &ring::signature::Ed25519KeyPair, payload: &str) -> Vec<u8> {
        sealed(kp, payload, MESSAGE_PREFIX)
    }

    pub fn sealed(kp: &ring::signature::Ed25519KeyPair, payload: &str, prefix: &[u8]) -> Vec<u8> {
        let sig = kp.sign(&[prefix, payload.as_bytes()].concat());
        let esc = payload.replace('\\', "\\\\").replace('"', "\\\"");
        format!(r#"{{"schema":1,"key":"t","payload":"{esc}","sig":"{}"}}"#, b64(sig.as_ref())).into_bytes()
    }

    #[test]
    fn versions() {
        assert_eq!(Version::parse("0.9.100"), Some(Version(0, 9, 100)));
        assert!(Version(0, 9, 100) > Version(0, 9, 99) && Version(0, 9, 100) < Version(1, 0, 0));
        for bad in ["", "1.2", "1.2.3.4", "1.2.3-rc1", "v1.2.3", "1..3", "a.b.c", "1.2.3 x"] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn signature_and_fields() {
        let kp = keypair();
        let key: [u8; 32] = kp.public_key().as_ref().try_into().unwrap();
        let other: [u8; 32] = keypair().public_key().as_ref().try_into().unwrap();
        let e = envelope(&kp, &payload("0.1.1", "stable", 5, false));
        let m = verify(&e, &[key], "stable").unwrap();
        assert_eq!(m.version, Version(0, 1, 1));
        assert_eq!(m.archive.as_ref().unwrap().size, 10);
        // another key, the wrong channel, a changed byte in the payload
        assert_eq!(verify(&e, &[other], "stable").unwrap_err(), "bad signature");
        assert!(verify(&e, &[key], "test").is_err());
        let t = String::from_utf8(e.clone()).unwrap().replace("0.1.1", "0.1.2").into_bytes();
        assert_eq!(verify(&t, &[key], "stable").unwrap_err(), "bad signature");
        // a signature made without the prefix (e.g. a raw signature of the payload) is refused
        let raw = kp.sign(payload("0.1.1", "stable", 5, false).as_bytes());
        let forged = String::from_utf8(e).unwrap();
        let at = forged.find("\"sig\":\"").unwrap() + 7;
        let forged = format!("{}{}\"}}", &forged[..at], b64(raw.as_ref()));
        assert_eq!(verify(forged.as_bytes(), &[key], "stable").unwrap_err(), "bad signature");
    }

    #[test]
    fn offers() {
        let kp = keypair();
        let key: [u8; 32] = kp.public_key().as_ref().try_into().unwrap();
        let m = verify(&envelope(&kp, &payload("0.1.1", "stable", 5, false)), &[key], "stable").unwrap();
        assert_eq!(decide(&m, Version(0, 1, 0), 0, None), Offer::Update { required: false });
        // same version, older: never offered
        assert_eq!(decide(&m, Version(0, 1, 1), 0, None), Offer::UpToDate);
        assert_eq!(decide(&m, Version(0, 2, 0), 0, None), Offer::UpToDate);
        // a replayed manifest
        assert_eq!(decide(&m, Version(0, 1, 0), 6, None), Offer::Stale);
        assert_eq!(decide(&m, Version(0, 1, 0), 0, Some(Version(0, 1, 1))), Offer::KnownBad);
        // below the netplay minimum: required even without the flag
        assert_eq!(decide(&m, Version(0, 0, 9), 0, None), Offer::Update { required: true });
        let r = verify(&envelope(&kp, &payload("0.1.1", "stable", 5, true)), &[key], "stable").unwrap();
        assert_eq!(decide(&r, Version(0, 1, 0), 0, None), Offer::Update { required: true });
    }

    #[test]
    fn file_names() {
        assert!(safe_file_name("melee-rs-0.1.1-windows-x64.zip") && safe_file_name("melee-rs-1.0.0-linux-x64.tar.gz"));
        for bad in ["../melee-rs-0.1.1-windows-x64.zip", "melee-rs-0.1-windows-x64.zip", "melee-rs-0.1.1-windows-x64.exe", "x.zip"] {
            assert!(!safe_file_name(bad), "{bad}");
        }
    }
}
