//! The replay hash index: an incremental SHA-256 cache for `replay?sha256=` links in big replay folders
//! (docs/rust-port/notes/melee-links.md, "Replay hash index").
//!
//! One file, `<exe dir>/melee_data/links/replay_index.tsv` (`MELEE_REPLAY_INDEX` names another): a header line, then
//! one line per replay, `<sha256 hex>\t<size>\t<mtime ns>\t<path>`. An entry is trusted only while the file's
//! (path, size, mtime) still match; anything else is hashed again. Files that are gone are dropped when the index is
//! written back. The hash is the `.slp` bytes' (an `.slpz` hashed as the `.slp` it holds), as links.rs.
//!
//! The file is untrusted input (anyone could edit it): it is read with a size cap, each line with a length cap, at most
//! [`MAX_ENTRIES`] entries are kept, and a line that does not parse is dropped (that file is hashed again). A file that
//! is too big or has no header is ignored and rebuilt. A bad index is never an error: the worst case is a cold search.
//! It is written to a temporary file and renamed, so a crash leaves the old one or the new one.
use melee_links::Sha256;
use std::collections::HashMap;
use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const HEADER: &str = "melee-replay-index v1";
/// The largest index file read (larger: rebuilt).
pub const MAX_FILE_BYTES: u64 = 64 << 20;
/// The longest line read (a longer one is skipped).
pub const MAX_LINE: usize = 4096;
/// Entries kept at most (the replay search's own file cap).
pub const MAX_ENTRIES: usize = 200_000;

/// A file's identity for the cache: size and modification time (ns since 1970).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub size: u64,
    pub mtime_ns: u128,
}

impl Stamp {
    pub fn of(p: &Path) -> Option<Stamp> {
        let m = std::fs::metadata(p).ok()?;
        let mtime_ns = m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos();
        Some(Stamp { size: m.len(), mtime_ns })
    }
}

#[derive(Default)]
pub struct Index {
    map: HashMap<PathBuf, (Stamp, Sha256)>,
    /// Lines dropped while loading (bad, too long, over the cap) or the whole file ignored.
    pub dropped: usize,
    pub rebuilt: bool,
}

/// Where the index lives.
pub fn path() -> PathBuf {
    if let Some(p) = std::env::var_os("MELEE_REPLAY_INDEX").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    let dir = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("melee_data"))).unwrap_or_else(|| PathBuf::from("melee_data"));
    dir.join("links").join("replay_index.tsv")
}

fn parse_line(l: &str) -> Option<(PathBuf, Stamp, Sha256)> {
    let mut it = l.splitn(4, '\t');
    let h = Sha256::parse(it.next()?).ok()?;
    let size = it.next()?.parse().ok()?;
    let mtime_ns = it.next()?.parse().ok()?;
    let p = it.next()?;
    if p.is_empty() || p.contains(['\t', '\n', '\r']) {
        return None;
    }
    Some((PathBuf::from(p), Stamp { size, mtime_ns }, h))
}

impl Index {
    /// Load `file`; a missing, oversized or headerless file gives an empty index (rebuilt), a bad line is dropped.
    pub fn load(file: &Path) -> Index {
        let mut ix = Index::default();
        let Ok(f) = std::fs::File::open(file) else { return ix };
        if f.metadata().map_or(true, |m| m.len() > MAX_FILE_BYTES) {
            ix.rebuilt = true;
            return ix;
        }
        let mut r = std::io::BufReader::new(f.take(MAX_FILE_BYTES));
        let mut first = true;
        let mut buf = Vec::with_capacity(512);
        loop {
            buf.clear();
            // at most MAX_LINE + 1 bytes of a line; the rest of a longer one is skipped
            let n = match (&mut r).take(MAX_LINE as u64 + 1).read_until(b'\n', &mut buf) {
                Ok(n) => n,
                Err(_) => {
                    ix.dropped += 1;
                    break;
                }
            };
            if n == 0 {
                break;
            }
            let complete = buf.last() == Some(&b'\n');
            if !complete && buf.len() > MAX_LINE {
                // too long: skip to the end of the line
                ix.dropped += 1;
                let mut rest = Vec::new();
                if (&mut r).take(MAX_FILE_BYTES).read_until(b'\n', &mut rest).is_err() {
                    break;
                }
                if first {
                    ix.rebuilt = true;
                    ix.map.clear();
                    return ix;
                }
                continue;
            }
            let line = std::str::from_utf8(&buf).ok().map(|s| s.trim_end_matches(['\n', '\r']));
            if first {
                first = false;
                if line != Some(HEADER) {
                    ix.rebuilt = true;
                    return ix;
                }
                continue;
            }
            match line.and_then(parse_line) {
                Some((p, st, h)) if ix.map.len() < MAX_ENTRIES => {
                    ix.map.insert(p, (st, h));
                }
                _ => ix.dropped += 1,
            }
        }
        if first {
            // empty file
            ix.rebuilt = true;
        }
        ix
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// The cached hash of `p` when its stamp still matches.
    pub fn get(&self, p: &Path, st: Stamp) -> Option<Sha256> {
        self.map.get(p).filter(|e| e.0 == st).map(|e| e.1)
    }

    pub fn put(&mut self, p: PathBuf, st: Stamp, h: Sha256) {
        if self.map.len() < MAX_ENTRIES || self.map.contains_key(&p) {
            self.map.insert(p, (st, h));
        }
    }

    /// Keep only the entries for `files` (the rest are gone or out of the folders).
    pub fn retain(&mut self, files: &std::collections::HashSet<&Path>) {
        self.map.retain(|p, _| files.contains(p.as_path()));
    }

    /// Write the index (a temporary file, then a rename). Paths that are not UTF-8 or hold a tab or newline are not
    /// stored (they are hashed on every search).
    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        use std::io::Write;
        if let Some(d) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(d)?;
        }
        let tmp = file.with_extension("tsv.part");
        let mut entries: Vec<(&PathBuf, &(Stamp, Sha256))> = self.map.iter().collect();
        entries.sort_by(|a, b| a.0.cmp(b.0));
        let mut w = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
        writeln!(w, "{HEADER}")?;
        for (p, (st, h)) in entries {
            let Some(s) = p.to_str().filter(|s| !s.contains(['\t', '\n', '\r'])) else { continue };
            let line = format!("{}\t{}\t{}\t{s}\n", h.hex(), st.size, st.mtime_ns);
            if line.len() <= MAX_LINE + 1 {
                w.write_all(line.as_bytes())?;
            }
        }
        w.flush()?;
        drop(w);
        std::fs::rename(&tmp, file).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }
}

/// What a search did (log, tests, timings).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub files: usize,
    /// Answered from the index.
    pub cached: usize,
    /// Read and hashed.
    pub hashed: usize,
    /// Entries dropped (gone, or bad lines).
    pub pruned: usize,
}

/// Find the file among `files` (newest first) whose replay hash is `want`, using and updating the index at `index`.
/// The index is consulted first for every file whose stamp matches; then the new or changed files are hashed, newest
/// first, until the match. The updated index is written back whatever the outcome.
pub fn find(want: &Sha256, files: &[PathBuf], index: &Path, hash: impl Fn(&Path) -> Option<Sha256>) -> (Option<PathBuf>, Stats) {
    let mut ix = Index::load(index);
    let before = ix.len();
    let mut st = Stats { files: files.len(), pruned: ix.dropped, ..Stats::default() };
    {
        let set: std::collections::HashSet<&Path> = files.iter().map(PathBuf::as_path).collect();
        ix.retain(&set);
    }
    st.pruned += before - ix.len();
    let stamps: Vec<Option<Stamp>> = files.iter().map(|p| Stamp::of(p)).collect();
    let mut hit = None;
    let mut todo = Vec::new();
    for (p, s) in files.iter().zip(&stamps) {
        let Some(s) = *s else { continue };
        match ix.get(p, s) {
            Some(h) => {
                st.cached += 1;
                if h == *want && hit.is_none() {
                    hit = Some(p.clone());
                }
            }
            None => todo.push((p, s)),
        }
    }
    if hit.is_none() {
        for (p, s) in todo {
            st.hashed += 1;
            if let Some(h) = hash(p) {
                // the stamp from before the read: a file changed while being read is hashed again next time
                ix.put(p.clone(), s, h);
                if h == *want {
                    hit = Some(p.clone());
                    break;
                }
            }
        }
    }
    if st.hashed > 0 || st.pruned > 0 || ix.rebuilt {
        if let Err(e) = ix.save(index) {
            eprintln!("links: the replay index {} was not saved: {e}", index.display());
        }
    }
    (hit, st)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("melee-replay-index-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn h(d: &[u8]) -> Sha256 {
        crate::links::sha256(d)
    }

    fn hash_file(p: &Path) -> Option<Sha256> {
        std::fs::read(p).ok().map(|d| h(&d))
    }

    #[test]
    fn incremental_prune_and_change() {
        let d = tmp("inc");
        let ixf = d.join("ix").join("replay_index.tsv");
        let files: Vec<PathBuf> = (0..5).map(|i| d.join(format!("g{i}.slp"))).collect();
        for (i, f) in files.iter().enumerate() {
            std::fs::write(f, format!("replay {i}")).unwrap();
        }
        // cold: a miss hashes everything and writes the index
        let (hit, st) = find(&h(b"none"), &files, &ixf, hash_file);
        assert_eq!((hit, st.hashed, st.cached), (None, 5, 0));
        assert_eq!(Index::load(&ixf).len(), 5);
        // warm: nothing is read
        let (hit, st) = find(&h(b"replay 3"), &files, &ixf, |_| panic!("warm search read a file"));
        assert_eq!((hit.as_deref(), st.hashed, st.cached), (Some(files[3].as_path()), 0, 5));
        // a changed file (size differs) is hashed again; a new one too; a deleted one is pruned
        std::fs::write(&files[1], "replay 1, longer now").unwrap();
        std::fs::remove_file(&files[4]).unwrap();
        let mut now: Vec<PathBuf> = files[..4].to_vec();
        let extra = d.join("g9.slpz");
        std::fs::write(&extra, "replay 9").unwrap();
        now.push(extra.clone());
        let (hit, st) = find(&h(b"replay 1, longer now"), &now, &ixf, hash_file);
        assert_eq!(hit.as_deref(), Some(files[1].as_path()));
        assert_eq!((st.cached, st.pruned), (3, 1), "{st:?}");
        assert!(st.hashed >= 1 && st.hashed <= 2, "{st:?}");
        let (hit, st) = find(&h(b"replay 9"), &now, &ixf, hash_file);
        assert_eq!(hit.as_deref(), Some(extra.as_path()));
        assert_eq!(st.hashed, if st.cached == 5 { 0 } else { 1 });
        let (_, st) = find(&h(b"none"), &now, &ixf, |_| panic!("everything is indexed"));
        assert_eq!((st.cached, st.hashed, st.pruned), (5, 0, 0));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn corrupt_or_hostile_index_is_rebuilt_not_fatal() {
        let d = tmp("bad");
        let ixf = d.join("replay_index.tsv");
        let f = d.join("a.slp");
        std::fs::write(&f, "replay a").unwrap();
        let files = vec![f.clone()];
        let want = h(b"replay a");
        let st = Stamp::of(&f).unwrap();
        let good = format!("{}\t{}\t{}\t{}\n", want.hex(), st.size, st.mtime_ns, f.display());
        // no header, binary junk, an empty file, a lying entry for a file with a different stamp
        for junk in [b"garbage\n".to_vec(), vec![0xFF, 0x00, 0x13, b'\n', 0x80], Vec::new(), format!("{HEADER}\n{}\t1\t2\t{}\n", h(b"x").hex(), f.display()).into_bytes()] {
            std::fs::write(&ixf, &junk).unwrap();
            let (hit, s) = find(&want, &files, &ixf, hash_file);
            assert_eq!(hit.as_deref(), Some(f.as_path()));
            assert_eq!(s.hashed, 1);
            assert_eq!(Index::load(&ixf).len(), 1);
        }
        // a huge line and malformed lines are skipped, the good line is kept
        let mut t = format!("{HEADER}\n").into_bytes();
        t.extend(std::iter::repeat_n(b'z', MAX_LINE * 3));
        t.push(b'\n');
        t.extend_from_slice(b"nothex\t1\t2\t/x\n");
        t.extend_from_slice(format!("{}\t-1\t2\t/x\n", want.hex()).as_bytes());
        t.extend_from_slice(format!("{}\t1\t2\t\n", want.hex()).as_bytes());
        t.extend_from_slice(good.as_bytes());
        std::fs::write(&ixf, &t).unwrap();
        let ix = Index::load(&ixf);
        assert_eq!((ix.len(), ix.dropped), (1, 4));
        let (hit, s) = find(&want, &files, &ixf, |_| panic!("the good line answers"));
        assert_eq!((hit.as_deref(), s.cached), (Some(f.as_path()), 1));
        // too big a file is ignored and rebuilt
        let big = std::fs::File::create(&ixf).unwrap();
        big.set_len(MAX_FILE_BYTES + 1).unwrap();
        drop(big);
        assert!(Index::load(&ixf).rebuilt);
        let (hit, _) = find(&want, &files, &ixf, hash_file);
        assert!(hit.is_some());
        assert!(std::fs::metadata(&ixf).unwrap().len() < 4096, "rewritten small");
        // a folder where the index should be: the search still answers
        let dir_ix = d.join("dir_ix");
        std::fs::create_dir_all(&dir_ix).unwrap();
        assert!(find(&want, &files, &dir_ix, hash_file).0.is_some());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn entry_cap_and_unstorable_paths() {
        let mut ix = Index::default();
        let st = Stamp { size: 1, mtime_ns: 2 };
        for i in 0..MAX_ENTRIES + 10 {
            ix.put(PathBuf::from(format!("/r/{i}.slp")), st, Sha256([0; 32]));
        }
        assert_eq!(ix.len(), MAX_ENTRIES);
        let d = tmp("cap");
        let ixf = d.join("ix.tsv");
        let mut small = Index::default();
        small.put(PathBuf::from("/r/tab\there.slp"), st, Sha256([1; 32]));
        small.put(PathBuf::from("/r/ok.slp"), st, Sha256([2; 32]));
        small.save(&ixf).unwrap();
        let back = Index::load(&ixf);
        assert_eq!(back.len(), 1);
        assert_eq!(back.get(Path::new("/r/ok.slp"), st), Some(Sha256([2; 32])));
        assert_eq!(back.get(Path::new("/r/ok.slp"), Stamp { size: 1, mtime_ns: 3 }), None, "a new mtime misses");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Cold vs warm search over a real replay folder: `MELEE_INDEX_BENCH_DIR=<folder> cargo test -p melee --release
    /// replay_index::tests::bench -- --ignored --nocapture` (the folder is given at test time only).
    #[test]
    #[ignore]
    fn bench() {
        let Some(dir) = std::env::var_os("MELEE_INDEX_BENCH_DIR") else { return };
        let dirs = vec![PathBuf::from(dir)];
        let d = tmp("bench");
        let ixf = d.join("replay_index.tsv");
        let t = std::time::Instant::now();
        let files = crate::links::replay_files_for_bench(&dirs);
        let list_ms = t.elapsed().as_millis();
        let bytes: u64 = files.iter().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum();
        let want = h(b"not a replay in that folder");
        let t = std::time::Instant::now();
        let (_, cold) = find(&want, &files, &ixf, crate::links::replay_hash);
        let cold_ms = t.elapsed().as_millis();
        let t = std::time::Instant::now();
        let (_, warm) = find(&want, &files, &ixf, crate::links::replay_hash);
        let warm_ms = t.elapsed().as_millis();
        let ix_bytes = std::fs::metadata(&ixf).map_or(0, |m| m.len());
        println!("bench: {} files, {} MB; listing {list_ms} ms; cold miss {cold_ms} ms ({cold:?}); warm miss {warm_ms} ms ({warm:?}); index {} KB", files.len(), bytes >> 20, ix_bytes >> 10);
        assert_eq!(warm.hashed, 0);
        let _ = std::fs::remove_dir_all(&d);
    }
}
