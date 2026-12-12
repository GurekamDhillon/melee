//! Unpacking a verified release archive (.zip on Windows, .tar.gz on Linux) into a staging folder, with the path
//! rules of design §1 #16: only regular files under `melee-rs/`, no `..`, absolute, drive or `:` paths, no reserved
//! names, no disc-type files, and only files listed in the archive's own `MANIFEST.sha256` (each hash checked).
use std::collections::BTreeMap;
use std::path::Path;

const ROOT: &str = "melee-rs/";
const MAX_FILE: usize = 256 << 20;
const MAX_FILES: usize = 64;
const DISC_EXT: &[&str] = &[".iso", ".gcm", ".rvz", ".ciso", ".gcz", ".wbfs", ".wia", ".dat", ".usd", ".hps", ".ssm", ".sem", ".thp", ".dol", ".gci", ".raw", ".sav"];

/// A path inside the archive as a relative path under the install dir, or why not.
pub fn safe_rel(name: &str) -> Result<String, String> {
    let rel = name.strip_prefix(ROOT).ok_or_else(|| format!("{name}: outside {ROOT}"))?;
    if rel.is_empty() || rel.contains('\\') || rel.contains(':') || rel.starts_with('/') {
        return Err(format!("{name}: bad path"));
    }
    for part in rel.split('/') {
        let up = part.to_ascii_uppercase();
        let stem = up.split('.').next().unwrap_or("");
        if part.is_empty() || part == "." || part == ".." || part.ends_with(' ') || part.ends_with('.')
            || matches!(stem, "CON" | "PRN" | "AUX" | "NUL" | "COM1" | "COM2" | "COM3" | "COM4" | "LPT1" | "LPT2" | "LPT3")
            || part.bytes().any(|b| b < 0x20 || b"<>\"|?*".contains(&b))
        {
            return Err(format!("{name}: bad path"));
        }
    }
    let low = rel.to_ascii_lowercase();
    if DISC_EXT.iter().any(|e| low.ends_with(e)) {
        return Err(format!("{name}: a disc-type file"));
    }
    // the updater's own folder is never written from an archive
    if low.starts_with(".update/") {
        return Err(format!("{name}: reserved"));
    }
    Ok(rel.to_string())
}

fn le16(b: &[u8], o: usize) -> Result<usize, String> {
    b.get(o..o + 2).map(|s| u16::from_le_bytes([s[0], s[1]]) as usize).ok_or_else(|| "truncated zip".into())
}
fn le32(b: &[u8], o: usize) -> Result<usize, String> {
    b.get(o..o + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap()) as usize).ok_or_else(|| "truncated zip".into())
}

/// Every file of a zip as (name, bytes).
pub fn read_zip(b: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    if b.len() < 22 {
        return Err("not a zip".into());
    }
    let lo = b.len().saturating_sub(22 + 0xFFFF);
    let eocd = (lo..=b.len() - 22).rev().find(|&o| le32(b, o).ok() == Some(0x0605_4b50)).ok_or("not a zip")?;
    let n = le16(b, eocd + 10)?;
    let mut o = le32(b, eocd + 16)?;
    if n > MAX_FILES {
        return Err("too many files".into());
    }
    let mut out = Vec::new();
    for _ in 0..n {
        if le32(b, o)? != 0x0201_4b50 {
            return Err("bad central directory".into());
        }
        let (method, csize, size, local) = (le16(b, o + 10)?, le32(b, o + 20)?, le32(b, o + 24)?, le32(b, o + 42)?);
        let (nl, el, cl) = (le16(b, o + 28)?, le16(b, o + 30)?, le16(b, o + 32)?);
        let name = String::from_utf8(b.get(o + 46..o + 46 + nl).ok_or("truncated zip")?.to_vec()).map_err(|_| "bad name")?;
        o += 46 + nl + el + cl;
        if name.ends_with('/') {
            continue;
        }
        if size > MAX_FILE || le32(b, local)? != 0x0403_4b50 {
            return Err(format!("{name}: bad entry"));
        }
        let start = local + 30 + le16(b, local + 26)? + le16(b, local + 28)?;
        let data = b.get(start..start + csize).ok_or("truncated zip")?;
        let d = match method {
            0 => data.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, MAX_FILE).map_err(|_| format!("{name}: bad deflate data"))?,
            m => return Err(format!("{name}: method {m}")),
        };
        if d.len() != size {
            return Err(format!("{name}: size mismatch"));
        }
        out.push((name, d));
    }
    Ok(out)
}

/// Every regular file of a .tar.gz as (name, bytes). Links, devices and anything else are refused.
pub fn read_targz(b: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    if b.len() < 18 || b[0] != 0x1f || b[1] != 0x8b || b[2] != 8 {
        return Err("not a gzip".into());
    }
    let flg = b[3];
    let mut o = 10;
    if flg & 4 != 0 {
        o += 2 + le16(b, o)?;
    }
    for bit in [8u8, 16] {
        if flg & bit != 0 {
            o += b.get(o..).ok_or("truncated gzip")?.iter().position(|&c| c == 0).ok_or("truncated gzip")? + 1;
        }
    }
    if flg & 2 != 0 {
        o += 2;
    }
    let tar = miniz_oxide::inflate::decompress_to_vec_with_limit(b.get(o..b.len() - 8).ok_or("truncated gzip")?, MAX_FILE * 2)
        .map_err(|_| "bad gzip data")?;
    let mut out = Vec::new();
    let mut p = 0;
    while p + 512 <= tar.len() {
        let h = &tar[p..p + 512];
        if h.iter().all(|&c| c == 0) {
            break;
        }
        let field = |a: usize, n: usize| String::from_utf8_lossy(&h[a..a + n]).trim_end_matches('\0').to_string();
        let name = { let pre = field(345, 155); let n = field(0, 100); if pre.is_empty() { n } else { format!("{pre}/{n}") } };
        let size = usize::from_str_radix(field(124, 12).trim(), 8).map_err(|_| "bad tar size")?;
        let kind = h[156];
        p += 512;
        let data = tar.get(p..p + size).ok_or("truncated tar")?;
        p += size.div_ceil(512) * 512;
        match kind {
            b'0' | 0 => {
                if out.len() >= MAX_FILES {
                    return Err("too many files".into());
                }
                out.push((name, data.to_vec()));
            }
            b'5' => {}
            // pax headers carry only metadata here (the packager writes plain ustar)
            b'x' | b'g' => {}
            k => return Err(format!("{name}: tar entry type {}", k as char)),
        }
    }
    Ok(out)
}

pub fn sha256_hex(d: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, d).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// `MANIFEST.sha256` (sha256sum format) as rel path -> hash.
pub fn parse_manifest(t: &str) -> Result<BTreeMap<String, String>, String> {
    let mut m = BTreeMap::new();
    for l in t.lines().filter(|l| !l.trim().is_empty()) {
        let (h, f) = l.split_once("  ").or_else(|| l.split_once(" *")).ok_or("bad MANIFEST line")?;
        if h.len() != 64 || !h.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err("bad MANIFEST hash".into());
        }
        let rel = safe_rel(&format!("{ROOT}{f}"))?;
        m.insert(rel, h.to_ascii_lowercase());
    }
    Ok(m)
}

pub const EXE: &str = if cfg!(windows) { "melee.exe" } else { "melee" };

/// Check every file of `files` against the archive's MANIFEST.sha256 and write them under `dest` (made fresh).
/// Returns the manifest (rel path -> hash, MANIFEST.sha256 itself included under its own hash).
pub fn stage(files: Vec<(String, Vec<u8>)>, dest: &Path) -> Result<BTreeMap<String, String>, String> {
    let mut by: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for (n, d) in files {
        let rel = safe_rel(&n)?;
        if by.insert(rel, d).is_some() {
            return Err(format!("{n}: twice in the archive"));
        }
    }
    let man_bytes = by.remove("MANIFEST.sha256").ok_or("no MANIFEST.sha256 in the archive")?;
    let mut man = parse_manifest(std::str::from_utf8(&man_bytes).map_err(|_| "MANIFEST is not text")?)?;
    if !man.contains_key(EXE) {
        return Err("the archive has no game executable".into());
    }
    for (rel, d) in &by {
        let want = man.get(rel).ok_or_else(|| format!("{rel}: not in MANIFEST.sha256"))?;
        if &sha256_hex(d) != want {
            return Err(format!("{rel}: hash differs from MANIFEST.sha256"));
        }
    }
    if let Some(missing) = man.keys().find(|k| !by.contains_key(*k)) {
        return Err(format!("{missing}: listed but not in the archive"));
    }
    let _ = std::fs::remove_dir_all(dest);
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    for (rel, d) in &by {
        let p = dest.join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&p, d).map_err(|e| format!("{rel}: {e}"))?;
        #[cfg(unix)]
        if rel == EXE {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755));
        }
    }
    std::fs::write(dest.join("MANIFEST.sha256"), &man_bytes).map_err(|e| e.to_string())?;
    man.insert("MANIFEST.sha256".into(), sha256_hex(&man_bytes));
    Ok(man)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A stored (method 0) zip of `files`.
    pub fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for (n, d) in files {
            let off = out.len() as u32;
            let crc = 0u32;
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(d.len() as u32).to_le_bytes());
            out.extend_from_slice(&(d.len() as u32).to_le_bytes());
            out.extend_from_slice(&(n.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(n.as_bytes());
            out.extend_from_slice(d);
            cd.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            cd.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            cd.extend_from_slice(&crc.to_le_bytes());
            cd.extend_from_slice(&(d.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(d.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(n.len() as u16).to_le_bytes());
            cd.extend_from_slice(&[0; 12]);
            cd.extend_from_slice(&off.to_le_bytes());
            cd.extend_from_slice(n.as_bytes());
        }
        let cdo = out.len() as u32;
        out.extend_from_slice(&cd);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(cd.len() as u32).to_le_bytes());
        out.extend_from_slice(&cdo.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out
    }

    pub fn release(exe: &[u8]) -> Vec<(String, Vec<u8>)> {
        let man = format!("{}  {EXE}\n{}  version.txt\n", sha256_hex(exe), sha256_hex(b"v"));
        vec![(format!("melee-rs/{EXE}"), exe.to_vec()), ("melee-rs/version.txt".into(), b"v".to_vec()), ("melee-rs/MANIFEST.sha256".into(), man.into_bytes())]
    }

    #[test]
    fn paths() {
        assert_eq!(safe_rel("melee-rs/melee.exe").unwrap(), "melee.exe");
        for bad in ["melee.exe", "melee-rs/../x", "melee-rs//x", "melee-rs/C:x", "melee-rs/a\\b", "melee-rs/CON.txt", "melee-rs/game.iso", "melee-rs/x.dat", "melee-rs/.update/x", "/melee-rs/x"] {
            assert!(safe_rel(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn zip_roundtrip_and_stage() {
        let files = release(b"EXE1");
        let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, d)| (n.as_str(), d.as_slice())).collect();
        let z = zip(&refs);
        let got = read_zip(&z).unwrap();
        assert_eq!(got.len(), 3);
        let d = std::env::temp_dir().join(format!("upd_stage_{}", std::process::id()));
        let m = stage(got, &d).unwrap();
        assert_eq!(std::fs::read(d.join(EXE)).unwrap(), b"EXE1");
        assert!(m.contains_key("MANIFEST.sha256"));
        // a file whose bytes differ from the MANIFEST, and an extra unlisted file
        let mut bad = release(b"EXE1");
        bad[0].1 = b"EVIL".to_vec();
        assert!(stage(bad, &d).unwrap_err().contains("hash differs"));
        let mut extra = release(b"EXE1");
        extra.push(("melee-rs/extra.txt".into(), b"x".to_vec()));
        assert!(stage(extra, &d).unwrap_err().contains("not in MANIFEST"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
