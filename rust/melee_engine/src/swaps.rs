//! Installed files that answer for a disc file from one match to the next.
//!
//! `Gcm`'s overlay (the mods mounted at boot) keeps a replaced file's bytes under the disc file's own entry number for
//! the whole run. A file set here has a number of its own instead, so the preload cache (lbdvd.c), which knows files by
//! number, sees a new file and drops the old one by its own rules. The numbers count down from the cache's largest
//! (it keeps them as s16); `Gcm` counts its own up from the end of the disc's table.
use crate::arena::SysStatic;
use std::sync::Arc;

/// One file of a mod, read and hashed by a worker.
#[derive(Clone, PartialEq, Debug)]
pub struct ModFile {
    pub mod_id: String,
    pub sha256: [u8; 32],
    pub bytes: Arc<[u8]>,
}

struct Row {
    path: String,
    entry: i32,
    file: ModFile,
}

#[derive(Default)]
struct Table {
    rows: Vec<Row>,
    /// Every (path, mod, content) that ever had a number. One is never used again for another.
    numbers: Vec<(String, String, [u8; 32])>,
    used: bool,
}

static TABLE: SysStatic<Table> = SysStatic::new(Table::default);

fn key(path: &str) -> &str {
    path.trim_start_matches(['/', '\\'])
}

fn find<'a>(t: &'a Table, path: &str) -> Option<&'a Row> {
    t.rows.iter().find(|r| r.path.eq_ignore_ascii_case(key(path)))
}

/// From now on `file` answers for disc file `path`. None: the disc's again, or what was mounted at boot. `at_load`: a
/// stage is about to load, so only a rollback session refuses it. Everyone else also waits for the match to end.
pub fn set(path: &str, file: Option<ModFile>, at_load: bool) -> Result<(), &'static str> {
    if at_load { crate::skins_host::no_session() } else { crate::skins_host::between_matches() }?;
    TABLE.with(|t| {
        t.rows.retain(|r| !r.path.eq_ignore_ascii_case(key(path)));
        if let Some(file) = file {
            let path = key(path).to_ascii_lowercase();
            let entry = number(t, &path, &file);
            t.rows.push(Row { path, entry, file });
        }
    });
    Ok(())
}

fn number(t: &mut Table, path: &str, f: &ModFile) -> i32 {
    let known = t.numbers.iter().position(|(p, m, sha)| p == path && *m == f.mod_id && *sha == f.sha256);
    let at = known.unwrap_or_else(|| {
        t.numbers.push((path.to_string(), f.mod_id.clone(), f.sha256));
        t.numbers.len() - 1
    });
    i16::MAX as i32 - at as i32
}

/// The number `file` has or will have for `path`, for a hint ahead of [`set`].
pub fn number_of(path: &str, file: &ModFile) -> i32 {
    TABLE.with(|t| number(t, &key(path).to_ascii_lowercase(), file))
}

/// The number of the file that answers for `path`.
pub fn entry(path: &str) -> Option<i32> {
    TABLE.with(|t| find(t, path).map(|r| r.entry))
}

pub fn bytes(entry: i32) -> Option<Arc<[u8]>> {
    TABLE.with(|t| t.rows.iter().find(|r| r.entry == entry).map(|r| r.file.bytes.clone()))
}

/// The form of a stage (`melee::stage_forms`) that the match after this one is on, and that this one is on.
static FORMS: SysStatic<[Option<[u8; 8]>; 2]> = SysStatic::new(Default::default);

pub fn next_form(id: Option<[u8; 8]>) {
    FORMS.with(|f| f[0] = id);
}

pub fn form() -> Option<[u8; 8]> {
    FORMS.with(|f| f[1])
}

/// The number of the match that is set up now or was last.
pub fn match_no() -> u32 {
    melee_hoststate::MATCHES.load(core::sync::atomic::Ordering::Relaxed)
}

/// There are mods that this table is for.
pub fn in_use() {
    TABLE.with(|t| t.used = true);
}

/// A stage was chosen or drawn. With mods in the table the preload cache registers its files again even when they are
/// the last match's: one may come from another mod now.
pub fn new_match() {
    melee_hoststate::MATCHES.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    FORMS.with(|f| *f = [None, f[0]]);
    if TABLE.with(|t| t.used) {
        unsafe { melee_runtime::tu::lbdvd::lbDvd_8001823C() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(id: &str, tag: u8) -> Option<ModFile> {
        Some(ModFile { mod_id: id.into(), sha256: [tag; 32], bytes: vec![tag; 8].into() })
    }

    #[test]
    fn another_file_is_another_entry() {
        let _g = crate::skins_host::tests::GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut disc = crate::gcm::Gcm::empty();
        disc.set_overlay(Box::new(|p| (p == "only/mods.dat").then(|| vec![9; 4])));
        assert_eq!((entry("/GrTest"), disc.entry_for_path("/GrTest.dat")), (None, -1));
        let mut seen = Vec::new();
        for (id, tag) in [("a", 1), ("b", 2), ("a", 1), ("a", 3)] {
            set("/GrTest.dat", file(id, tag), true).unwrap();
            let e = disc.entry_for_path("grtest.DAT");
            assert_eq!((entry("GrTest.dat"), disc.entry_len(e), disc.read_entry(e, 2, 3).unwrap()), (Some(e), Some(8), vec![tag; 3]));
            assert!(disc.read_entry(e, 6, 3).is_err());
            seen.push(e);
        }
        // a's first file has its number again; a's new file has a new one
        assert!(seen[0] == seen[2] && seen[0] != seen[1] && seen[3] != seen[0] && seen[3] != seen[1]);
        assert!(seen.iter().all(|&e| i16::try_from(e).is_ok()) && bytes(seen[1]).is_none());
        assert!(!seen.contains(&disc.entry_for_path("only/mods.dat")));
        set("GrTest.dat", None, true).unwrap();
        assert_eq!(disc.entry_for_path("GrTest.dat"), -1);
        // a plain disc, such as the installer's, has no mods
        set("GrTest.dat", file("a", 1), true).unwrap();
        assert_eq!(crate::gcm::Gcm::empty().entry_for_path("GrTest.dat"), -1);
        set("GrTest.dat", None, true).unwrap();
    }

    #[test]
    fn a_row_waits_for_the_match_to_end() {
        let _g = crate::skins_host::tests::GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        set("GrWait.dat", file("a", 1), false).unwrap();
        let was = entry("GrWait.dat");
        crate::skins_host::scene_color(0, 2, 0); // a scene that has launched
        assert_eq!(set("GrWait.dat", None, false), Err("in match"));
        assert_eq!(entry("GrWait.dat"), was);
        set("GrWait.dat", file("b", 2), true).unwrap();
        crate::skins_host::scene_ended();
        let was = entry("GrWait.dat");
        melee_hoststate::ROLLBACK_LIVE.fetch_add(1, core::sync::atomic::Ordering::SeqCst);
        assert_eq!([set("GrWait.dat", None, false), set("GrWait.dat", None, true)], [Err("online"); 2]);
        melee_hoststate::ROLLBACK_LIVE.fetch_sub(1, core::sync::atomic::Ordering::SeqCst);
        assert_eq!(entry("GrWait.dat"), was);
        set("GrWait.dat", None, false).unwrap();
    }
}
