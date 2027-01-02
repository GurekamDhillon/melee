//! Our own mods: a signed list on melee.rs that every game reads at launch, after the check for its own update. What is on
//! it is installed, updated, and taken away again when it leaves the list (docs/rust-port/notes/our-mods.md; the server's
//! side is tools/rust-port/release/mods.py).
//!
//! One of ours is an ordinary folder of the mods folder with its manifest in it ([`OURS`]), so the Mods page turns it on
//! and off like any. A new one goes in at once. An update waits in `.updates/<id>` for the next launch, because the running
//! game may read the folder. What a player removed stays away: `.ours.json` has every id that was ever put in.
use super::{archive, fetch, keys, manifest, IN_MATCH};
use crate::nucleus::install::{conflicts, enabled_edit, enabled_query, has, lock, put_dir, rmtree, subdirs, swap_dir, Files};
use crate::nucleus::{installed, queue::write_atomic};
use manifest::Version;
use melee_core::inlimits::{read_json_file, HttpCaps};
use melee_net::slippi_mm::Json;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;

const PREFIX: &[u8] = b"melee-rs mods v1\n";
const PRODUCT: &str = "melee-rs-mods";
const URL: &str = "https://melee.rs/download/mods";
const OURS: &str = ".ours";
const STATE: &str = ".ours.json";
const UPDATES: &str = ".updates";
// mods.py keeps to these
const MAX_LIST: usize = 1 << 20;
const MAX_FILE: usize = 64 << 20;
const MAX_FILES: usize = 2000;
/// One mod is in memory whole while it is put in.
const MAX_MOD: usize = 512 << 20;

struct Entry {
    id: String,
    name: String,
    min: Version,
    /// It arrives turned on.
    auto: bool,
    /// The hash of its manifest. "": it is on Nucleus, and the list has it only for the page.
    manifest: String,
}

struct File {
    path: String,
    size: usize,
    hash: String,
    packed: String,
    packed_size: usize,
}

/// Gets a file below [`URL`] of at most so many bytes.
type Get<'a> = &'a (dyn Fn(&str, usize) -> Result<Vec<u8>, String> + Sync);
/// Files fetched at a time: a line of skins is 75 small ones, each a connection of its own.
const AT_ONCE: usize = 6;
type Disc<'a> = &'a mut dyn FnMut(&str) -> Option<Vec<u8>>;

fn hash_of(j: &Json, key: &str) -> Option<String> {
    j.get(key)?.str().filter(|h| h.len() == 64 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))).map(str::to_string)
}

/// The list's number, which only goes up, and its mods.
fn read_list(envelope: &[u8], keys: &[[u8; 32]], channel: &str) -> Result<(u64, Vec<Entry>), String> {
    let p = Json::parse_capped(&manifest::payload(envelope, MAX_LIST, PREFIX, keys)?, MAX_LIST).ok_or("the list is not JSON")?;
    let s = |k: &str| p.get(k).and_then(Json::str);
    if p.get("schema").and_then(Json::num) != Some(1.0) || s("product") != Some(PRODUCT) || s("channel") != Some(channel) {
        return Err("the list is not for this game".into());
    }
    let seq = p.get("seq").and_then(Json::num).filter(|n| *n >= 0.0 && n.fract() == 0.0).ok_or("the list has no number")? as u64;
    let entry = |j: &Json| {
        let s = |k: &str| j.get(k).and_then(Json::str);
        let id = s("id").filter(|i| (2..=40).contains(&i.len()) && i.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-')) && archive::plain(i))?;
        let manifest = if s("manifest")?.is_empty() { String::new() } else { hash_of(j, "manifest")? };
        Some(Entry { id: id.into(), name: s("name")?.into(), min: Version::parse(s("min")?)?, auto: j.get("auto")?.bool()?, manifest })
    };
    Ok((seq, p.get("mods").map_or(&[][..], Json::arr).iter().map(entry).collect::<Option<_>>().ok_or("the list has an entry that is not right")?))
}

fn read_manifest(text: &[u8], id: &str) -> Option<Vec<File>> {
    let j = Json::parse_capped(std::str::from_utf8(text).ok()?, MAX_LIST)?;
    let (mut seen, mut all) = (HashSet::new(), 0);
    let mut file = |j: &Json| {
        let size = |k: &str| j.get(k).and_then(Json::num).filter(|n| (0.0..=MAX_FILE as f64 * 1.01).contains(n) && n.fract() == 0.0).map(|n| n as usize);
        let f = File { path: j.get("p")?.str()?.into(), size: size("n")?, hash: hash_of(j, "h")?, packed: hash_of(j, "b")?, packed_size: size("bn")? };
        all += f.size;
        (archive::plain(&f.path) && f.path != OURS && seen.insert(f.path.to_ascii_lowercase()) && all <= MAX_MOD).then_some(f)
    };
    let files: Vec<File> = j.get("files")?.arr().iter().map(&mut file).collect::<Option<_>>()?;
    (j.get("schema")?.num() == Some(1.0) && j.get("id")?.str() == Some(id) && files.len() <= MAX_FILES).then_some(files)
}

/// A file of `size` bytes from its packed form: steps that copy from files of the player's disc and, for the rest, from what
/// was sent (mods.py `pack`).
fn unpack(packed: &[u8], size: usize, disc: Disc) -> Result<Vec<u8>, String> {
    let bad = "a packed file is not right";
    let raw = miniz_oxide::inflate::decompress_to_vec_with_limit(packed.strip_prefix(b"MRMP\x01").ok_or(bad)?, 2 * size + (1 << 20)).map_err(|_| bad)?;
    let mut at = &raw[..];
    let mut take = |n: usize| {
        let (a, b) = at.split_at_checked(n)?;
        at = b;
        Some(a)
    };
    let num = |b: &[u8]| b.iter().fold(0usize, |n, &b| n << 8 | b as usize);
    let mut from = Vec::new();
    for _ in 0..num(take(2).ok_or(bad)?) {
        let n = num(take(1).ok_or(bad)?);
        let name = std::str::from_utf8(take(n).ok_or(bad)?).map_err(|_| bad)?;
        from.push(disc(name).ok_or_else(|| format!("the disc has no {name}"))?);
    }
    let n = num(take(4).ok_or(bad)?);
    let steps = take(n.checked_mul(10).ok_or(bad)?).ok_or(bad)?;
    let mut out = Vec::with_capacity(size);
    for s in steps.chunks_exact(10) {
        let (f, src, n) = (num(&s[..2]), num(&s[2..6]), num(&s[6..]));
        let b = if f == 0xFFFF { take(n) } else { from.get(f).and_then(|d| d.get(src..)?.get(..n)) };
        out.extend_from_slice(b.filter(|b| out.len() + b.len() <= size).ok_or(bad)?);
    }
    Ok(out)
}

/// What this mods folder has seen: the last list's number for each channel, and every mod that was ever put in.
#[derive(Default)]
struct State {
    seq: HashMap<String, u64>,
    had: Vec<String>,
}

impl State {
    fn load(mods: &Path) -> State {
        let Some(j) = read_json_file(&mods.join(STATE)).ok().and_then(|t| Json::parse(&t)) else { return State::default() };
        let seq = ["stable", "test"].iter().filter_map(|c| Some((c.to_string(), j.get(c)?.num()? as u64))).collect();
        State { seq, had: j.get("had").map_or(&[][..], Json::arr).iter().filter_map(|i| Some(i.str()?.to_string())).collect() }
    }

    fn save(&self, mods: &Path) -> Result<(), String> {
        let seq: String = self.seq.iter().map(|(c, n)| format!("\"{c}\":{n},")).collect();
        let had: Vec<String> = self.had.iter().map(|i| format!("\"{i}\"")).collect();
        write_atomic(&mods.join(STATE), format!("{{{seq}\"had\":[{}]}}\n", had.join(",")).as_bytes()).map_err(|e| format!("{STATE}: {e}"))
    }
}

#[derive(PartialEq, Debug)]
enum Did {
    Nothing,
    New,
    Waits,
}

/// One mod of the list: in, or its update ready for the next launch.
fn one(mods: &Path, e: &Entry, st: &mut State, get: Get, disc: Disc) -> Result<Did, String> {
    let (dir, next) = (mods.join(&e.id), mods.join(UPDATES).join(&e.id));
    let have = std::fs::read(dir.join(OURS)).ok();
    let same = |m: &[u8]| archive::sha256_hex(m) == e.manifest;
    if have.as_deref().is_some_and(same) {
        rmtree(&next); // a version that was taken back
        return Ok(Did::Nothing);
    }
    // removed by the player, or being removed
    if !dir.exists() && has(&st.had, &e.id) || has(&installed::pending(mods), &e.id) || std::fs::read(next.join(OURS)).is_ok_and(|m| same(&m)) {
        return Ok(Did::Nothing);
    }
    if dir.exists() && have.is_none() {
        return Err("the folder of that name is not ours".into());
    }
    let text = get(&format!("b/{}.bin", e.manifest), MAX_LIST)?;
    if !same(&text) {
        return Err("its manifest is not the one of the list".into());
    }
    let list = read_manifest(&text, &e.id).ok_or("its manifest is not right")?;
    let old: HashMap<String, String> = have.and_then(|m| read_manifest(&m, &e.id)).into_iter().flatten().map(|f| (f.hash, f.path)).collect();
    let mut files: Files = Vec::new();
    for part in list.chunks(AT_ONCE) {
        // the bytes as they are in the folder, or packed from the site
        let fetch = |f: &File| match old.get(&f.hash).and_then(|p| std::fs::read(dir.join(p)).ok()).filter(|b| archive::sha256_hex(b) == f.hash) {
            Some(b) => Ok((true, b)),
            None => get(&format!("b/{}.bin", f.packed), f.packed_size).map(|b| (false, b)),
        };
        let got: Vec<_> = std::thread::scope(|s| {
            let all: Vec<_> = part.iter().map(|f| s.spawn(|| fetch(f))).collect();
            all.into_iter().map(|t| t.join().unwrap_or_else(|_| Err("a download stopped".into()))).collect()
        });
        for (f, got) in part.iter().zip(got) {
            let (whole, mut bytes) = got?;
            if !whole {
                if archive::sha256_hex(&bytes) != f.packed {
                    return Err(format!("{} did not arrive as it was sent", f.path));
                }
                bytes = unpack(&bytes, f.size, disc).map_err(|e| format!("{}: {e}", f.path))?;
            }
            if archive::sha256_hex(&bytes) != f.hash {
                return Err(format!("{} did not come out right", f.path));
            }
            files.push((f.path.clone(), bytes.into()));
        }
    }
    files.push((OURS.into(), text.into()));
    let _lock = lock(mods);
    if dir.exists() {
        return put_dir(&mods.join(UPDATES), &e.id, &files, &|_| Ok(())).map(|_| Did::Waits);
    }
    put_dir(mods, &e.id, &files, &|_| Ok(()))?;
    st.had.push(e.id.clone());
    st.save(mods)?;
    // ours never turns off a mod the player chose
    let on = e.auto && !conflicts(mods, &e.id).iter().any(|r| enabled_query(mods, r).unwrap_or(true));
    let id = std::slice::from_ref(&e.id);
    enabled_edit(mods, if on { id } else { &[] }, if on { &[] } else { id }).map_err(|e| e.to_string())?;
    Ok(Did::New)
}

fn sync(mods: &Path, channel: &str, running: Version, keys: &[[u8; 32]], get: Get, disc: Disc) -> Result<String, String> {
    let (seq, list) = read_list(&get(&format!("{channel}/list.json"), MAX_LIST)?, keys, channel)?;
    let mut st = State::load(mods);
    if st.seq.insert(channel.into(), seq).is_some_and(|last| seq < last) {
        return Err("the list is older than the last one".into());
    }
    let (mut new, mut waits, mut gone) = (0, 0, Vec::new());
    for e in list.iter().filter(|e| !e.manifest.is_empty() && e.min <= running) {
        let did = one(mods, e, &mut st, get, disc);
        match did {
            Ok(Did::Nothing) => continue,
            Ok(Did::New) => new += 1,
            Ok(Did::Waits) => waits += 1,
            Err(_) => {}
        }
        if did.is_ok() {
            super::wait_out_of_match();
            let dir = if did == Ok(Did::New) { mods.join(&e.id) } else { mods.join(UPDATES).join(&e.id) };
            // 15 ms a skin: the next launch held the game for 14 s after 29 new lines
            melee_engine::skins_host::check_ahead(melee_engine::skins_host::SkinMod { id: e.id.clone(), payload: dir.join("files"), dir });
        }
        super::log(&format!("our mods: {} ({}): {did:?}", e.id, e.name));
    }
    for id in subdirs(mods) {
        if mods.join(&id).join(OURS).is_file() && !list.iter().any(|e| e.id == id) && !has(&installed::pending(mods), &id) {
            super::log(&format!("our mods: {id} left the list"));
            st.had.retain(|h| *h != id); // should it come back
            gone.push(id);
        }
    }
    if !gone.is_empty() {
        installed::mark_removed(mods, &gone)?;
    }
    st.save(mods)?;
    let say = |n: usize, what: &str| (n > 0).then(|| format!("{n} {}{what}", if n == 1 { "mod" } else { "mods" }));
    Ok([say(new, " installed"), say(waits, " to update at the next start"), say(gone.len(), " withdrawn")].into_iter().flatten().collect::<Vec<_>>().join(", "))
}

/// The list, and all that follows from it. The updater's worker; nothing is fetched or written in a match. What was done,
/// for the player, or "".
pub fn check(mods: &Path, iso: Option<&str>, channel: &str) -> Result<String, String> {
    if !crate::data_home::may_write(mods) {
        return Ok(String::new());
    }
    let url = std::env::var("MELEE_OUR_MODS_URL").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| URL.into());
    let get = |path: &str, max: usize| loop {
        super::wait_out_of_match();
        match fetch::get(&format!("{url}/{path}"), &HttpCaps::new(max, 600), &mut |_, _| IN_MATCH.load(Relaxed)) {
            Err(_) if IN_MATCH.load(Relaxed) => {}
            r => break r,
        }
    };
    sync(mods, channel, manifest::current(), &keys::trusted(), &get, &mut crate::stage_looks::disc_of(iso))
}

/// At launch, before the mods mount and with the folder to ourselves: the updates that waited take their places.
pub fn put_updates(mods: &Path) {
    let from = mods.join(UPDATES);
    for id in subdirs(&from) {
        let (new, old) = (from.join(&id), mods.join(&id));
        if !old.join(OURS).is_file() {
            rmtree(&new); // removed meanwhile
        } else if swap_dir(&new, &old) {
            super::log(&format!("our mods: {id} is updated"));
        }
    }
    let _ = std::fs::remove_dir(&from);
}

#[cfg(test)]
mod tests {
    use super::super::manifest::tests::{keypair, sealed};
    use super::*;
    use crate::nucleus::installed::tests::Tmp;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    fn hex(b: &[u8]) -> String {
        archive::sha256_hex(b)
    }

    /// mods.py `pack`: one step from the disc's GrA.dat, then the rest as sent.
    fn pack(from_disc: u32, rest: &[u8]) -> Vec<u8> {
        let mut b = b"\0\x01\x07GrA.dat\0\0\0\x02".to_vec();
        for (f, at, n) in [(0u16, 32u32, from_disc), (0xFFFF, 0, rest.len() as u32)] {
            b.extend(f.to_be_bytes().into_iter().chain(at.to_be_bytes()).chain(n.to_be_bytes()));
        }
        b.extend(rest);
        [b"MRMP\x01".to_vec(), miniz_oxide::deflate::compress_to_vec(&b, 6)].concat()
    }

    fn disc(name: &str) -> Option<Vec<u8>> {
        (name == "GrA.dat").then(|| (0..=255).collect())
    }

    struct Site {
        key: Ed25519KeyPair,
        files: HashMap<String, Vec<u8>>,
        asked: Vec<String>,
    }

    impl Site {
        /// (id, its files' own bytes) behind 64 bytes of the disc's each, and whether it arrives on.
        fn list(&mut self, seq: u64, mods: &[(&str, &[(&str, &str)], bool)]) {
            let all: Vec<String> = mods.iter().map(|(id, files, auto)| {
                let one = |(p, own): &(&str, &str)| {
                    let (z, whole) = (pack(64, own.as_bytes()), [&disc("GrA.dat").unwrap()[32..96], own.as_bytes()].concat());
                    self.files.insert(format!("b/{}.bin", hex(&z)), z.clone());
                    format!(r#"{{"p":"{p}","n":{},"h":"{}","b":"{}","bn":{}}}"#, whole.len(), hex(&whole), hex(&z), z.len())
                };
                let m = format!(r#"{{"schema":1,"id":"{id}","ver":"1.0.0","files":[{}]}}"#, files.iter().map(one).collect::<Vec<_>>().join(","));
                self.files.insert(format!("b/{}.bin", hex(m.as_bytes())), m.clone().into());
                format!(r#"{{"id":"{id}","name":"N","min":"0.1.0","auto":{auto},"manifest":"{}"}}"#, hex(m.as_bytes()))
            }).collect();
            let p = format!(r#"{{"schema":1,"product":"{PRODUCT}","channel":"stable","seq":{seq},"mods":[{}]}}"#, all.join(","));
            self.files.insert("stable/list.json".into(), sealed(&self.key, &p, PREFIX));
        }

        fn sync(&mut self, t: &Tmp) -> Result<String, String> {
            let key = self.key.public_key().as_ref().try_into().unwrap();
            let asked = std::sync::Mutex::new(vec![]);
            let get = |p: &str, max: usize| {
                asked.lock().unwrap().push(p.into());
                self.files.get(p).filter(|b| b.len() <= max).cloned().ok_or("404".to_string())
            };
            let did = sync(&t.0, "stable", Version(0, 1, 0), &[key], &get, &mut disc);
            self.asked = asked.into_inner().unwrap();
            did
        }
    }

    fn site() -> Site {
        Site { key: keypair(), files: HashMap::new(), asked: vec![] }
    }

    fn read(t: &Tmp, p: &str) -> String {
        std::fs::read(t.0.join(p)).map(|b| String::from_utf8_lossy(&b[64..]).into_owned()).unwrap_or_default()
    }

    #[test]
    fn in_updated_at_launch_and_off_the_list() {
        let (t, mut s) = (Tmp::new("ours"), site());
        s.list(5, &[("grass", &[(".forms/a.dat", "one"), (".forms/b.dat", "two")], true), ("sky", &[("files/GrB.dat", "x")], false)]);
        assert_eq!(s.sync(&t).unwrap(), "2 mods installed");
        assert_eq!((read(&t, "grass/.forms/a.dat"), read(&t, "sky/files/GrB.dat")), ("one".into(), "x".into()));
        assert_eq!(["grass", "sky"].map(|id| enabled_query(&t.0, id).unwrap()), [true, false]);
        assert_eq!((s.sync(&t).unwrap(), s.asked.len()), (String::new(), 1));
        // only the changed file is fetched, and the folder changes at the next launch
        s.list(6, &[("grass", &[(".forms/a.dat", "one"), (".forms/b.dat", "three")], true), ("sky", &[("files/GrB.dat", "x")], false)]);
        assert_eq!((s.sync(&t).unwrap(), s.asked.len()), ("1 mod to update at the next start".into(), 3));
        assert_eq!((s.sync(&t).unwrap(), read(&t, "grass/.forms/b.dat")), (String::new(), "two".into()));
        put_updates(&t.0);
        assert_eq!((read(&t, "grass/.forms/a.dat"), read(&t, "grass/.forms/b.dat")), ("one".into(), "three".into()));
        assert!(!t.0.join(UPDATES).exists() && enabled_query(&t.0, "grass").unwrap());
        // an old list again
        s.list(5, &[]);
        assert!(s.sync(&t).unwrap_err().contains("older"));
        s.list(7, &[("sky", &[("files/GrB.dat", "x")], false)]);
        assert_eq!(s.sync(&t).unwrap(), "1 mod withdrawn");
        assert_eq!((installed::pending(&t.0), enabled_query(&t.0, "grass").unwrap()), (vec!["grass".to_string()], false));
    }

    #[test]
    fn what_the_player_did_stays() {
        let (t, mut s) = (Tmp::new("ours-player"), site());
        t.put("mine/files/GrB.dat", "mine");
        t.put("sky/files/GrC.dat", "a folder of the player's own");
        let list: &[(&str, &[(&str, &str)], bool)] = &[("grass", &[("files/GrB.dat", "x")], true), ("sky", &[("files/GrD.dat", "x")], true), ("sea", &[("files/GrE.dat", "x")], true)];
        s.list(1, list);
        assert_eq!(s.sync(&t).unwrap(), "2 mods installed");
        assert_eq!(["mine", "grass", "sky", "sea"].map(|id| enabled_query(&t.0, id).unwrap()), [true, false, true, true]);
        assert!(!t.0.join("sky/files/GrD.dat").exists());
        // removed, and the next launch moved it away
        installed::mark_removed(&t.0, &["sea".into()]).unwrap();
        assert_eq!(s.sync(&t).unwrap(), "");
        rmtree(&t.0.join("sea"));
        assert_eq!(s.sync(&t).unwrap(), "");
        assert!(!t.0.join("sea").exists());
    }

    #[test]
    fn nothing_wrong_goes_in() {
        let (t, mut s) = (Tmp::new("ours-wrong"), site());
        let list: &[(&str, &[(&str, &str)], bool)] = &[("grass", &[("files/GrB.dat", "x")], true)];
        s.list(3, list);
        let good = s.files.clone();
        // a file that is not the one that was signed for
        for b in s.files.iter_mut().filter(|f| f.1.starts_with(b"MRMP")) {
            *b.1.last_mut().unwrap() ^= 1;
        }
        assert_eq!(s.sync(&t).unwrap(), "");
        assert!(!t.0.join("grass").exists());
        // another key; then the right one, and it does go in
        s.files = good.clone();
        let right = std::mem::replace(&mut s.key, keypair());
        assert_eq!(s.sync(&t).unwrap_err(), "bad signature");
        s.key = right;
        assert_eq!(s.sync(&t).unwrap(), "1 mod installed");
        for (id, file) in [("nul", "files/a"), ("Grass", "a"), ("x/../y", "a"), ("ok", "../a"), ("ok", "a/../../b"), ("ok", "C:/a"), ("ok", ".ours")] {
            s.list(4, &[(id, &[(file, "x")], true), ("grass", list[0].1, true)]);
            assert!(s.sync(&t).map_or(true, |did| did.is_empty()), "{id} {file}");
            assert_eq!(subdirs(&t.0), ["grass"], "{id} {file}");
        }
        for z in [&b"MRMP\x01"[..], b"", &pack(5000, b""), &pack(64, b"long")] {
            assert!(unpack(z, 64, &mut disc).is_err());
        }
        assert!(unpack(&pack(64, b""), 64, &mut |_| None).unwrap_err().contains("GrA.dat"));
    }
}
