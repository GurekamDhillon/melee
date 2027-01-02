//! The per-file verdict cache of the skin checks run when the skins registry is built (skins_host.rs `read_doc`):
//! [`crate::archive::check_loadable`] (the costume load's parse / symbol / decode-cap checks) and the render check
//! (melee `skin_guard::check`, through [`crate::skins_host::RenderGuard`]). The skeleton judge (melee
//! `skin_share::judge`, `cosmetics::check`) keeps its own SHA-keyed cache (`<mods>/.skins/verdicts.json`).
//!
//! Keyed by the file's SHA-256 and the check's inputs (the symbols asked for, the fighter and joint). The hash itself
//! is kept under the file's path, size and mtime (as melee_data's `.netid-cache` does): reading hundreds of skins at
//! every boot takes seconds on a hard disk, and a file that was swapped has another size or time. Only the verdict is
//! kept: pass (with the render check's fallback-joint count) or refuse with its reason, so a refused skin stays refused
//! on a warm boot, with the same log line.
//!
//! The file, `<mods>/.skins/checks.txt`, beside the judge's verdicts.json:
//!
//! ```text
//! melee-skin-checks 1
//! version share<SHARE_RULE>-checks<CHECK_VERSION>
//! <sha256 hex>\t<check>\tpass\t<n>
//! <sha256 hex>\t<check>\trefuse\t<reason>
//! <sha256 hex>\t<size>\tfile <mtime ns>\t<path>
//! end <line count>
//! ```
//!
//! A file under another version, or one that is corrupt or truncated (no matching `end` line), or unreadable, is
//! discarded whole: every file is checked again and the cache is rewritten (temp file + rename).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// The check code's version, half of the cache's version (the other half is melee `skin_share::SHARE_RULE`).
/// BUMP IT whenever what passes changes in any cached check: [`crate::archive::check_loadable`] (or the decode it
/// runs), skins_host's `archive_has` / render-check call sites, or melee `skin_guard::check`. Every cached verdict
/// is then discarded and redone on the next boot.
/// 1 (Dec 13): first cached checks (archive::check_loadable, skin_guard::check after skin-envelope-crash).
/// 2 (Dec 27): skin_guard::check takes a first weight just under 1 as a blend, as the draw does.
/// 3 (Dec 27): names longer than the file, and particle pictures that run past the end of the data, are refused.
/// 4 (Dec 27): an archive has at most 2,048 names.
/// 5 (Dec 27): no two of them are the same.
/// 6 (Dec 27): skin_guard::check has the limits of `stage_check` and of the fighter code, and a costume's symbols have
/// to be a joint and a material's animation by their names.
pub const CHECK_VERSION: u32 = 6;

const MAGIC: &str = "melee-skin-checks 1";
/// The largest cache file read (a line per checked file; far under this).
const FILE_MAX: usize = 4 << 20;

/// The cache's version string for a skeleton rule.
pub fn version(share_rule: u32) -> String {
    format!("share{share_rule}-checks{CHECK_VERSION}")
}

/// The disc is not part of the key: the render check's PlXx.dat, like the judge's vanilla costumes (skin_share.rs),
/// is taken to be the one retail disc's. A verdict reached without its disc file is never cached.
///
/// A verdict: Ok(the render check's rest-pose fallback joints; 0 for the load check) or Err(why refused).
pub type Verdict = Result<usize, String>;

/// The size and mtime (ns) a file was hashed at; None: no usable mtime, so its hash is not kept.
type Stamp = (u64, u128);

fn stamp(path: &Path) -> Option<Stamp> {
    let md = std::fs::metadata(path).ok()?;
    let ns = md.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    (ns != 0).then_some((md.len(), ns))
}

#[derive(Default, Debug)]
struct Kept {
    entries: BTreeMap<(String, String), Verdict>,
    files: BTreeMap<PathBuf, (Stamp, [u8; 32])>,
}

/// One build's view of the cache: what was loaded, what this build added, and the hashes of the files read.
#[derive(Default)]
pub struct CheckStore {
    path: Option<PathBuf>,
    version: String,
    kept: Kept,
    shas: HashMap<PathBuf, [u8; 32]>,
    /// The entries this build asked for: a whole build writes only them back (a removed or re-exported skin's go).
    used: std::collections::BTreeSet<(String, String)>,
    dirty: bool,
    /// Checks answered from the cache / run this build.
    pub hits: u32,
    pub runs: u32,
    /// Files read to hash them this build.
    pub read: u32,
    /// Why the file on disk was not used (missing, other version, corrupt), for the build's log line.
    pub discarded: Option<String>,
}

fn clean(s: &str) -> String {
    s.chars().map(|c| if c == '\t' || c == '\n' || c == '\r' { ' ' } else { c }).collect()
}

impl CheckStore {
    /// No cache: every check runs, nothing is written.
    pub fn off() -> CheckStore {
        CheckStore::default()
    }

    /// The cache at `path` under `version`; empty (and rewritten when the build adds to it) when the file is missing,
    /// unreadable, corrupt, truncated or of another version.
    pub fn load(path: &Path, version: &str) -> CheckStore {
        let mut s = CheckStore { path: Some(path.to_path_buf()), version: version.to_string(), ..Default::default() };
        match melee_core::inlimits::read_capped(path, FILE_MAX) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => s.discarded = Some("none yet".into()),
            Err(e) => s.discarded = Some(format!("unreadable ({e})")),
            Ok(b) => match parse(&b, version) {
                Ok(k) => s.kept = k,
                Err(why) => {
                    s.discarded = Some(why);
                    // rewritten at the end of the build even when nothing new is checked
                    s.dirty = true;
                }
            },
        }
        s
    }

    pub fn enabled(&self) -> bool {
        self.path.is_some()
    }

    /// The SHA-256 of `path` (at most `max` bytes): the kept one while its size and mtime are the same, else read, once
    /// a build.
    pub fn sha(&mut self, path: &Path, max: usize) -> std::io::Result<[u8; 32]> {
        if let Some(h) = self.shas.get(path) {
            return Ok(*h);
        }
        let now = stamp(path).filter(|t| self.enabled() && t.0 <= max as u64);
        let h = match self.kept.files.get(path) {
            Some((t, h)) if now == Some(*t) => *h,
            _ => {
                let h = melee_data::sysfiles::sha256(&melee_core::inlimits::read_capped(path, max)?);
                self.read += 1;
                if let Some(t) = now {
                    self.kept.files.insert(path.to_path_buf(), (t, h));
                    self.dirty = true;
                }
                h
            }
        };
        self.shas.insert(path.to_path_buf(), h);
        Ok(h)
    }

    /// The verdict of `check` on `file`: the cached one when the file's hash has one, else `run()`'s (cached when
    /// `run` says it may be: a verdict that depends on something other than the file, such as a disc that could not
    /// be read, is not). With the cache off, or a file that cannot be hashed, `run` always runs.
    pub fn verdict(&mut self, file: &Path, max: usize, check: &str, run: impl FnOnce() -> (Verdict, bool)) -> Verdict {
        let key = if self.enabled() { self.sha(file, max).ok().map(|h| (crate::skins_host::hex32(&h), clean(check))) } else { None };
        if let Some(k) = &key {
            self.used.insert(k.clone());
            if let Some(v) = self.kept.entries.get(k) {
                self.hits += 1;
                return v.clone();
            }
        }
        self.runs += 1;
        let (v, cacheable) = run();
        if let (Some(k), true) = (key, cacheable) {
            self.kept.entries.insert(k, v.clone());
            self.dirty = true;
        }
        v
    }

    /// Write the cache when this build changed it (temp file + rename; a failed write leaves the old file, which is
    /// only a cache). `prune` drops the entries it did not ask for: only for a build that read every skin.
    pub fn save(&mut self, prune: bool) {
        let stale = prune && (self.kept.entries.len() != self.used.len() || self.kept.files.keys().any(|p| !self.shas.contains_key(p)));
        if stale {
            self.kept.entries.retain(|k, _| self.used.contains(k));
            self.kept.files.retain(|p, _| self.shas.contains_key(p));
        }
        let Some(path) = self.path.as_ref().filter(|_| self.dirty || stale) else { return };
        let mut t = format!("{MAGIC}\nversion {}\n", self.version);
        for ((sha, check), v) in &self.kept.entries {
            match v {
                Ok(n) => t += &format!("{sha}\t{check}\tpass\t{n}\n"),
                Err(e) => t += &format!("{sha}\t{check}\trefuse\t{}\n", clean(e)),
            }
        }
        let mut n = self.kept.entries.len();
        for (path, ((size, ns), sha)) in &self.kept.files {
            if let Some(p) = path.to_str().filter(|p| clean(p) == **p) {
                t += &format!("{}\t{size}\tfile {ns}\t{p}\n", crate::skins_host::hex32(sha));
                n += 1;
            }
        }
        t += &format!("end {n}\n");
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let tmp = path.with_extension(format!("tmp{}", std::process::id()));
        let ok = std::fs::write(&tmp, t).is_ok() && std::fs::rename(&tmp, path).is_ok();
        if !ok {
            let _ = std::fs::remove_file(&tmp);
        }
        self.dirty = false;
    }
}

/// The entries of a cache file's bytes, or why the whole file is discarded.
fn parse(b: &[u8], version: &str) -> Result<Kept, String> {
    let t = std::str::from_utf8(b).map_err(|_| "corrupt (not UTF-8)".to_string())?;
    let mut lines = t.split('\n');
    if lines.next() != Some(MAGIC) {
        return Err("corrupt (no header)".into());
    }
    let v = lines.next().and_then(|l| l.strip_prefix("version ")).ok_or("corrupt (no version)")?;
    if v != version {
        return Err(format!("version {v}, this build's is {version}"));
    }
    let mut m = Kept::default();
    for l in lines {
        if let Some(n) = l.strip_prefix("end ") {
            return if n.parse::<usize>().ok() == Some(m.entries.len() + m.files.len()) { Ok(m) } else { Err("corrupt (entry count)".into()) };
        }
        let f: Vec<&str> = l.splitn(4, '\t').collect();
        let [sha, check, kind, rest] = f[..] else { return Err("corrupt (line)".into()) };
        if sha.len() != 64 || !sha.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) || check.is_empty() {
            return Err("corrupt (key)".into());
        }
        if let Some(ns) = kind.strip_prefix("file ") {
            let t = check.parse().ok().zip(ns.parse().ok()).ok_or("corrupt (file)")?;
            m.files.insert(rest.into(), (t, crate::skins_host::SkinSource::parse_hex(sha).ok_or("corrupt (key)")?));
            continue;
        }
        let v = match kind {
            "pass" => Ok(rest.parse::<usize>().map_err(|_| "corrupt (count)".to_string())?),
            "refuse" => Err(rest.to_string()),
            _ => return Err("corrupt (verdict)".into()),
        };
        m.entries.insert((sha.to_string(), check.to_string()), v);
    }
    Err("truncated (no end line)".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("skin_checks_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn round_trip_and_damage() {
        let d = tmp("rt");
        let (f, c) = (d.join("a.dat"), d.join(".skins").join("checks.txt"));
        std::fs::write(&f, b"bytes").unwrap();
        let mut s = CheckStore::load(&c, "v1");
        assert_eq!(s.verdict(&f, 1 << 20, "load\tj", || (Err("bad\nthing".into()), true)), Err("bad\nthing".into()));
        assert_eq!(s.verdict(&f, 1 << 20, "guard 0 j", || (Ok(3), true)), Ok(3));
        assert_eq!(s.verdict(&f, 1 << 20, "guard 1 j", || (Ok(0), false)), Ok(0));
        s.save(true);
        let mut w = CheckStore::load(&c, "v1");
        assert!(w.discarded.is_none());
        // the reason as written (tabs / newlines flattened), the uncacheable one run again
        assert_eq!(w.verdict(&f, 1 << 20, "load\tj", || panic!("re-checked")), Err("bad thing".into()));
        assert_eq!(w.verdict(&f, 1 << 20, "guard 0 j", || panic!("re-checked")), Ok(3));
        assert_eq!(w.verdict(&f, 1 << 20, "guard 1 j", || (Ok(0), true)), Ok(0));
        assert_eq!((w.hits, w.runs, w.read), (2, 1, 0));
        // other bytes of the same size: the time tells
        std::fs::write(&f, b"bytez").unwrap();
        let mut x = CheckStore::load(&c, "v1");
        assert_eq!(x.verdict(&f, 1 << 20, "guard 0 j", || (Ok(4), true)), Ok(4));
        assert_eq!((x.hits, x.read), (0, 1));
        // every truncation of the file is discarded whole, never half-read
        let full = std::fs::read(&c).unwrap();
        for n in 0..full.len() - 1 {
            assert!(parse(&full[..n], "v1").is_err(), "{n}");
        }
        assert!(parse(&full, "v2").is_err());
        let k = parse(&full, "v1").unwrap();
        assert_eq!((k.entries.len(), k.files.len()), (2, 1));
        let _ = std::fs::remove_dir_all(&d);
    }
}
