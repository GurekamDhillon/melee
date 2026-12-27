//! The data behind the CSS quick-vault drawer (melee_modes nucleus_drawer.rs), the player's skin UI on a plain release
//! install (no CLI, no environment): a fighter's rows are its installed skins (skins_host, this run's costume table)
//! and the approved-list skins for it not installed yet; A on one of those queues its install here.
//!
//! The approved list: the site's (`GET /ladder/api/skins/approved`, skin_exchange::fetch_approved, asked once a launch
//! on a background thread and cached as `<mods>/.skins/approved.json`) WINS; else the copy cached from an earlier
//! launch; else the list built into the exe, `tools/rust-port/skins/alpha-seed.json` (the owner's seven Nucleus posts:
//! post id, file id, fighter, colour, SHA-256, no skin data). The site answers 404 until it serves the list: that is
//! the built-in list, quietly.
//!
//! Installs: one worker thread, one skin after another, through skin_store (download from Nucleus, SHA-256 verified,
//! staged as `<mods>/skins-nucleus-<sha16>` with its portrait and stock icon carried). NO NETWORK OR DISK WORK ON THE
//! GAME THREAD (it only takes a short lock to read the states and queue a request) AND NONE DURING A NETPLAY SESSION:
//! a request from the online select or while a rollback game is alive is refused, and the worker waits a session out
//! before each download. The costume table is fixed while the game runs, so an installed skin shows from the next
//! launch (the drawer says so).
//!
//! The mods folder: `mods_dir=` / `MELEE_MODS_DIR`, else `<exe dir>/mods` (skin_store::player_mods_dir), which the
//! first install makes and the next launch mounts (mods.rs).
use crate::skin_exchange::{ApprovedEntry, ApprovedList};
use melee_engine::skins_host::{self, SkinSource};
use melee_modes::tu::nucleus_drawer::{Ask, Host, Row, RowState};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;

/// The list built into the exe (data only: ids, fighters, colours, hashes).
const BUILTIN: &str = include_str!("../../../tools/rust-port/skins/alpha-seed.json");

/// Where the approved list came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListFrom {
    Site,
    Cached,
    Builtin,
}

/// The list the drawer offers: the site's when it answered, else the cached copy, else the built-in one.
pub fn pick_list(site: Option<ApprovedList>, cached: Option<ApprovedList>, builtin: ApprovedList) -> (ApprovedList, ListFrom) {
    match (site, cached) {
        (Some(s), _) => (s, ListFrom::Site),
        (None, Some(c)) => (c, ListFrom::Cached),
        (None, None) => (builtin, ListFrom::Builtin),
    }
}

/// The built-in list, parsed (a bad file is a build bug: the unit test parses it).
pub fn builtin() -> ApprovedList {
    ApprovedList::parse(BUILTIN).unwrap_or_default()
}

/// The log line for the site's answer, None when there is nothing worth a line (a 404: the site does not serve the
/// list yet, the built-in one stands).
pub fn site_note(r: &Result<ApprovedList, String>) -> Option<String> {
    match r {
        Ok(l) => Some(format!("skins: approved list from the site: {} skin(s), version {}", l.skins.len(), l.list_version)),
        // the site does not serve it yet; or a dev build without https (the real-net feature): the built-in list
        Err(e) if e.contains("HTTP 404") || e.contains("real-net") => None,
        Err(e) => Some(format!("skins: approved list not fetched ({e}): the saved or built-in list")),
    }
}

/// An approved entry's handle: the first 8 bytes of its SHA-256, mixed with its partner's (the same main file with
/// another partner is another entry); 0 is kept for "no source".
pub fn key_of(s: &SkinSource) -> u64 {
    let h = |b: &[u8; 32]| u64::from_be_bytes(b[..8].try_into().unwrap_or([0; 8]));
    let k = match s.partner {
        Some(p) => h(&s.sha256) ^ h(&p.sha256).rotate_left(29) ^ 0x9E37_79B9_7F4A_7C15,
        None => h(&s.sha256),
    };
    k.max(1)
}

fn same(a: &SkinSource, b: &SkinSource) -> bool {
    a.sha256 == b.sha256 && a.partner.map(|p| p.sha256) == b.partner.map(|p| p.sha256)
}

/// One install's progress.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Job {
    Queued,
    Running,
    Done,
    Failed(String),
}

/// The install queue (pure: the worker and the drawer drive it; unit tested).
#[derive(Default)]
pub struct Jobs {
    pub state: HashMap<u64, Job>,
    pub todo: VecDeque<SkinSource>,
}

impl Jobs {
    /// A on a not-installed row. `online`: a netplay session or the online select is up.
    pub fn request(&mut self, src: &SkinSource, online: bool) -> Ask {
        if online {
            return Ask::Online;
        }
        let k = key_of(src);
        match self.state.get(&k) {
            Some(Job::Queued | Job::Running | Job::Done) => Ask::Refused,
            _ => {
                self.state.insert(k, Job::Queued);
                self.todo.push_back(*src);
                Ask::Queued
            }
        }
    }
    /// The worker found a session up just before installing `src`: back to the front of the queue, queued again.
    pub fn requeue(&mut self, src: &SkinSource) {
        self.state.insert(key_of(src), Job::Queued);
        self.todo.push_front(*src);
    }
    /// The worker takes the next install.
    pub fn next(&mut self) -> Option<SkinSource> {
        let s = self.todo.pop_front()?;
        self.state.insert(key_of(&s), Job::Running);
        Some(s)
    }
    pub fn finish(&mut self, src: &SkinSource, r: Result<(), String>) {
        self.state.insert(key_of(src), match r {
            Ok(()) => Job::Done,
            Err(e) => Job::Failed(e),
        });
    }
    /// A not-installed approved row's state. `on_disk`: staged in the mods folder already (an earlier run, or this one).
    pub fn row_state(&self, src: &SkinSource, on_disk: bool) -> RowState {
        match self.state.get(&key_of(src)) {
            Some(Job::Queued | Job::Running) => RowState::Installing,
            Some(Job::Done) => RowState::Staged,
            Some(Job::Failed(_)) => RowState::Failed,
            None if on_disk => RowState::Staged,
            None => RowState::Get,
        }
    }
}

/// The retail colour's word (the menu font's ASCII), from the fighter's colour code.
fn colour_word(ck: i32, like: i32) -> &'static str {
    let fk = skins_host::ck_to_fk(ck);
    let code = usize::try_from(fk).ok().and_then(|f| crate::nucleus::catalog::FIGHTERS.get(f)).and_then(|f| f.colours.split(',').nth(usize::try_from(like).ok()?));
    match code.unwrap_or("") {
        "Nr" => "Default",
        "Re" => "Red",
        "Bu" => "Blue",
        "Gr" => "Green",
        "Ye" => "Yellow",
        "Wh" => "White",
        "Bk" => "Black",
        "Pi" => "Pink",
        "Aq" => "Aqua",
        "La" => "Purple",
        "Or" => "Orange",
        "Gy" => "Grey",
        _ => "",
    }
}

/// A row's title for the drawer: printable ASCII only (the menu font), runs of spaces collapsed; the drawer fits it
/// (nucleus_drawer::label).
pub fn row_title(title: &str) -> String {
    let t: String = title.chars().map(|c| if (' '..='~').contains(&c) { c } else { ' ' }).collect();
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A row's colour word: none for the default colour (the title alone reads as the skin's default look).
fn row_colour(ck: i32, like: i32) -> String {
    let w = colour_word(ck, like);
    if w == "Default" { String::new() } else { w.to_string() }
}

/// Whether an approved entry can install at all: a fighter whose costume needs its partner's (Ice Climbers -> Nana,
/// Zelda -> Sheik: skin_store::partner_of, the rule Store::install enforces) needs a named partner file; without one
/// the install is refused, so the drawer does not offer it (it would only ever show INSTALL FAILED).
pub fn installable(ck: i32, src: &SkinSource) -> bool {
    let fk = skins_host::ck_to_fk(ck);
    let needs = usize::try_from(fk).ok().and_then(crate::skin_store::partner_of).is_some();
    !needs || src.partner.is_some()
}

/// The rows of fighter `ck`: `installed` (this run's costume table, in cycle order), then the approved entries for
/// `ck` not among them, in list order.
pub fn rows_of(ck: i32, installed: &[skins_host::DrawerRow], list: &ApprovedList, jobs: &Jobs, on_disk: &[SkinSource]) -> Vec<Row> {
    // a blocked skin (skin_exchange::BLOCKED) is neither offered nor equipped
    let ok = |s: &SkinSource| crate::skin_exchange::blocked(s).is_none();
    let mut out: Vec<Row> = installed
        .iter()
        .filter(|r| r.source.as_ref().is_none_or(ok))
        .map(|r| Row { name: row_title(&r.name), colour: row_colour(ck, r.like), state: RowState::Installed { costume: r.costume }, safe: r.shareable, key: r.source.as_ref().map_or(0, key_of) })
        .collect();
    let mut seen: Vec<SkinSource> = installed.iter().filter_map(|r| r.source).collect();
    for e in list.skins.iter().filter(|e| i32::from(e.character) == ck) {
        if seen.iter().any(|s| same(s, &e.source)) {
            continue;
        }
        seen.push(e.source);
        if !ok(&e.source) || !installable(ck, &e.source) {
            continue;
        }
        let staged = on_disk.iter().any(|d| same(d, &e.source));
        // a skin installed during this run is not in the costume table: never online safe before the next launch's
        // verdict (and never under a rule older than skin_share::ONLINE_SAFE_RULE)
        out.push(Row { name: row_title(&e.title), colour: row_colour(ck, i32::from(e.colour)), state: jobs.row_state(&e.source, staged), safe: false, key: key_of(&e.source) });
    }
    disambiguate(&mut out);
    out
}

/// Rows that read the same in the list (the same title and colour from two posts or two files, or two titles whose
/// cut labels match: "Monochrome... Blue"): all but the first get " 2", " 3", ... after the colour word. Within such
/// a group the order is the skin's own key (its hash), not its row position, so a skin keeps its number when an
/// install moves it to the installed rows at the next launch; a number is skipped when that label is taken already.
pub fn disambiguate(rows: &mut [Row]) {
    use melee_modes::tu::nucleus_drawer::{label, NAME_MAX};
    let lab = |r: &Row| label(&r.name, &r.colour, NAME_MAX).to_ascii_lowercase();
    let mut taken: Vec<String> = rows.iter().map(lab).collect();
    let keys = taken.clone();
    let mut done = vec![false; rows.len()];
    for i in 0..rows.len() {
        if done[i] {
            continue;
        }
        let mut group: Vec<usize> = (i..rows.len()).filter(|&j| keys[j] == keys[i]).collect();
        for &j in &group {
            done[j] = true;
        }
        if group.len() < 2 {
            continue;
        }
        // a stable order: the hash key (0, a skin with no source, sorts by position after the keyed ones)
        group.sort_by_key(|&j| (rows[j].key == 0, rows[j].key, j));
        let mut n = 1;
        for &j in &group[1..] {
            let base = rows[j].colour.clone();
            loop {
                n += 1;
                let c = if base.is_empty() { n.to_string() } else { format!("{base} {n}") };
                let l = label(&rows[j].name, &c, NAME_MAX).to_ascii_lowercase();
                if !taken.contains(&l) {
                    taken.push(l);
                    rows[j].colour = c;
                    break;
                }
            }
        }
    }
}

// ---- the process state (system heap: a rollback never rewinds it) ----

#[derive(Default)]
struct St {
    mods: Option<PathBuf>,
    /// The site's answer this launch, or the cached copy (None: not read yet / none).
    site: Option<ApprovedList>,
    cached: Option<ApprovedList>,
    builtin: Option<ApprovedList>,
    on_disk: Vec<SkinSource>,
    jobs: Jobs,
    worker: bool,
}
static ST: melee_engine::arena::SysStatic<St> = melee_engine::arena::SysStatic::new(St::default);

fn entry_of(st: &mut St, key: u64) -> Option<ApprovedEntry> {
    let find = |l: &ApprovedList| l.skins.iter().find(|e| key_of(&e.source) == key).cloned();
    if st.builtin.is_none() {
        st.builtin = Some(builtin());
    }
    st.site.as_ref().and_then(find).or_else(|| st.cached.as_ref().and_then(find)).or_else(|| if st.site.is_none() && st.cached.is_none() { st.builtin.as_ref().and_then(find) } else { None })
}

pub fn online() -> bool {
    melee_modes::tu::slippi_css::rollback_is_live() || melee_modes::tu::slippi_css::active()
}

/// The game thread, the drawer's rows for `ck`.
fn host_rows(ck: i32) -> Vec<Row> {
    let installed = skins_host::DrawerRowsCK(ck);
    ST.with(|st| {
        if st.builtin.is_none() {
            st.builtin = Some(builtin());
        }
        let list = match (&st.site, &st.cached) {
            (Some(s), _) => s,
            (None, Some(c)) => c,
            (None, None) => st.builtin.as_ref().expect("set above"),
        };
        rows_of(ck, &installed, list, &st.jobs, &st.on_disk)
    })
}

/// The game thread, A on a not-installed row: queue it for the worker.
fn host_install(_ck: i32, key: u64) -> Ask {
    let on = online();
    let r = ST.with(|st| {
        if st.mods.is_none() {
            return Ask::Refused;
        }
        let Some(e) = entry_of(st, key).filter(|e| crate::skin_exchange::blocked(&e.source).is_none() && installable(i32::from(e.character), &e.source)) else { return Ask::Refused };
        let a = st.jobs.request(&e.source, on);
        if a == Ask::Queued && !st.worker {
            st.worker = true;
            start_worker();
        }
        a
    });
    r
}

fn start_worker() {
    let _ = std::thread::Builder::new().name("skin installs".into()).spawn(|| {
        melee_engine::arena::mark_foreign_thread();
        loop {
            // never during a netplay session (nucleus/mod.rs): a session is waited out before each download
            crate::skin_exchange::wait_out_netplay(std::time::Duration::from_secs(24 * 3600));
            let (job, mods) = ST.with(|st| (st.jobs.next(), st.mods.clone()));
            let Some(src) = job else {
                std::thread::sleep(std::time::Duration::from_millis(250));
                continue;
            };
            // a session may have come up since the wait (the online select, a rollback game): not now
            if online() {
                ST.with(|s| s.jobs.requeue(&src));
                std::thread::sleep(std::time::Duration::from_millis(500));
                continue;
            }
            let st = crate::skin_store::Store::from_env(mods.clone());
            let r = st.install(&src).map(|_| ()).map_err(|e| e.to_string());
            match &r {
                Ok(()) => eprintln!("skins: {} installed from the quick vault", src.short()),
                Err(e) => eprintln!("skins: {} not installed: {e}", src.short()),
            }
            let disk = mods.as_deref().map(crate::skin_store::installed_sources).unwrap_or_default();
            ST.with(|s| {
                s.jobs.finish(&src, r);
                s.on_disk = disk;
            });
        }
    });
}

/// Refresh the on-disk installed source list (called after background seeding installs a skin).
pub(crate) fn note_installed_on_disk(mods: &std::path::Path) {
    let disk = crate::skin_store::installed_sources(mods);
    ST.with(|s| {
        s.on_disk = disk;
    });
}

/// Startup (main.rs, every launch): the drawer's host, and one background thread that reads what is installed and asks
/// the site for its approved list.
pub fn init() {
    melee_modes::tu::nucleus_drawer::set_enabled(crate::cfg::flag("quick_vault", true));
    melee_modes::tu::nucleus_drawer::set_host(Host { rows: host_rows, install: host_install });
    if !melee_modes::tu::nucleus_drawer::enabled() {
        return;
    }
    let mods = crate::skin_store::player_mods_dir();
    ST.with(|st| st.mods = mods.clone());
    let _ = std::thread::Builder::new().name("skins approved".into()).spawn(move || {
        melee_engine::arena::mark_foreign_thread();
        let disk = mods.as_deref().map(crate::skin_store::installed_sources).unwrap_or_default();
        let cache = mods.as_ref().map(|m| m.join(".skins").join("approved.json"));
        let cached = cache.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| ApprovedList::parse(&t).ok());
        // the built-in list parsed here, off the game thread (host_rows parses it itself only if it is asked first)
        let b = builtin();
        ST.with(|st| {
            st.on_disk = disk;
            st.cached = cached;
            if st.builtin.is_none() {
                st.builtin = Some(b);
            }
        });
        if !crate::skin_exchange::wait_out_netplay(std::time::Duration::from_secs(3600)) {
            return;
        }
        let r = crate::skin_exchange::fetch_approved(&crate::ladder_api::base());
        if let Some(l) = site_note(&r) {
            eprintln!("{l}");
        }
        if let Ok(list) = r {
            // the cached copy for the next launch, and the exchange (skin_exchange::approved_now) reads it too
            if let Some(p) = &cache {
                let _ = std::fs::create_dir_all(p.parent().unwrap_or(p));
                let _ = crate::nucleus::queue::write_atomic(p, to_json(&list).as_bytes());
            }
            ST.with(|st| st.site = Some(list));
        }
    });
}

/// The list as the §4 document (the cached copy).
pub fn to_json(l: &ApprovedList) -> String {
    use crate::nucleus::catalog::q;
    let h = skins_host::hex32;
    let es: Vec<String> = l
        .skins
        .iter()
        .map(|e| {
            let (pf, ps) = match e.source.partner {
                Some(p) => (p.nucleus_file.to_string(), q(&h(&p.sha256))),
                None => ("null".into(), "null".into()),
            };
            format!(
                "{{\"nucleus_mod\": {}, \"nucleus_file\": {}, \"sha256\": {}, \"partner_file\": {pf}, \"partner_sha256\": {ps}, \"character\": {}, \"colour\": {}, \"title\": {}, \"author\": {}, \"page_url\": {}, \"seed\": {}}}",
                e.source.nucleus_mod,
                e.source.nucleus_file,
                q(&h(&e.source.sha256)),
                e.character,
                e.colour,
                q(&e.title),
                q(&e.author),
                q(&e.page_url),
                e.seed
            )
        })
        .collect();
    format!("{{\"v\": 1, \"list_version\": {}, \"skins\": [\n{}\n]}}\n", l.list_version, es.join(",\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use melee_engine::skins_host::{DrawerRow, PartnerSource};

    fn src(n: u8) -> SkinSource {
        SkinSource { nucleus_mod: 16967, nucleus_file: 14000 + n as i64, sha256: [n; 32], partner: None }
    }
    fn entry(n: u8, ck: u8, colour: u8) -> ApprovedEntry {
        ApprovedEntry { source: src(n), character: ck, colour, title: format!("Skin {n}"), author: String::new(), page_url: String::new(), seed: true }
    }
    fn list(v: i64, es: Vec<ApprovedEntry>) -> ApprovedList {
        ApprovedList { list_version: v, skins: es }
    }

    #[test]
    fn builtin_list_is_the_owners_seven_posts() {
        let l = builtin();
        assert_eq!(l.list_version, 1);
        // 137 entries, 137 distinct hashes (as of 652ad4761)
        assert_eq!(l.skins.len(), 137);
        let mut posts: Vec<i64> = l.skins.iter().map(|e| e.source.nucleus_mod).collect();
        posts.sort();
        posts.dedup();
        assert_eq!(posts, [16054, 16086, 16284, 16421, 16967, 16969, 17331]);
        assert_eq!(l.skins.iter().filter(|e| e.source.partner.is_some()).count(), 5);
        // data only: no skin bytes in the repo's list
        assert!(BUILTIN.len() < 200_000 && !BUILTIN.contains("base64"));
    }

    #[test]
    fn the_sites_list_wins_then_the_cache_then_builtin() {
        let (site, cached, b) = (list(9, vec![entry(1, 2, 1)]), list(5, vec![entry(2, 2, 1)]), list(1, vec![entry(3, 2, 1)]));
        assert_eq!(pick_list(Some(site.clone()), Some(cached.clone()), b.clone()), (site, ListFrom::Site));
        assert_eq!(pick_list(None, Some(cached.clone()), b.clone()), (cached, ListFrom::Cached));
        assert_eq!(pick_list(None, None, b.clone()), (b, ListFrom::Builtin));
    }

    #[test]
    fn a_404_is_quiet_other_errors_say_so() {
        assert_eq!(site_note(&Err("approved list: HTTP 404".into())), None);
        assert!(site_note(&Err("approved list: HTTP 500".into())).is_some());
        assert!(site_note(&Err("connection refused".into())).is_some());
        assert_eq!(site_note(&Err("https:// needs a build with the `real-net` feature".into())), None);
        assert!(site_note(&Ok(list(2, vec![]))).unwrap().contains("version 2"));
    }

    #[test]
    fn cached_copy_round_trips() {
        let mut e = entry(4, 14, 2);
        e.source.partner = Some(PartnerSource { nucleus_file: 99, sha256: [7; 32] });
        e.title = "Quote \" and \\ back".into();
        let l = list(3, vec![e, entry(5, 2, 0)]);
        assert_eq!(ApprovedList::parse(&to_json(&l)).unwrap(), l);
    }

    #[test]
    fn install_queue_states() {
        let mut j = Jobs::default();
        let s = src(1);
        assert_eq!(j.row_state(&s, false), RowState::Get);
        assert_eq!(j.row_state(&s, true), RowState::Staged, "already in the mods folder");
        // never during a netplay session or from the online select
        assert_eq!(j.request(&s, true), Ask::Online);
        assert!(j.todo.is_empty());
        assert_eq!(j.request(&s, false), Ask::Queued);
        assert_eq!(j.row_state(&s, false), RowState::Installing);
        assert_eq!(j.request(&s, false), Ask::Refused, "queued once");
        assert_eq!(j.next(), Some(s));
        assert_eq!(j.row_state(&s, false), RowState::Installing);
        assert_eq!(j.next(), None);
        j.finish(&s, Err("offline".into()));
        assert_eq!(j.row_state(&s, false), RowState::Failed);
        // a failed one can be asked again
        assert_eq!(j.request(&s, false), Ask::Queued);
        assert_eq!(j.next(), Some(s));
        j.finish(&s, Ok(()));
        assert_eq!(j.row_state(&s, false), RowState::Staged);
        assert_eq!(j.request(&s, false), Ask::Refused, "done");
        // a session came up between the take and the install: queued again, first
        let (a, b) = (src(2), src(3));
        j.request(&a, false);
        j.request(&b, false);
        assert_eq!(j.next(), Some(a));
        j.requeue(&a);
        assert_eq!(j.row_state(&a, false), RowState::Installing);
        assert_eq!(j.next(), Some(a));
    }

    #[test]
    fn partner_variants_have_their_own_keys() {
        let mut a = src(4);
        let plain = key_of(&a);
        a.partner = Some(PartnerSource { nucleus_file: 1, sha256: [8; 32] });
        let p8 = key_of(&a);
        a.partner = Some(PartnerSource { nucleus_file: 2, sha256: [9; 32] });
        assert!(plain != p8 && p8 != key_of(&a));
        assert_ne!(key_of(&SkinSource { sha256: [0; 32], ..src(0) }), 0);
    }

    #[test]
    fn rows_installed_first_then_approved_not_installed() {
        let inst = vec![DrawerRow { costume: 6, name: "Skin 1".into(), shareable: true, like: 1, source: Some(src(1)) }, DrawerRow { costume: 7, name: "Local".into(), shareable: false, like: 0, source: None }];
        // ck 2 = Fox (colours Nr, Or, La, Gr)
        let l = list(1, vec![entry(1, 2, 1), entry(2, 2, 3), entry(3, 9, 0), entry(4, 2, 0)]);
        let mut jobs = Jobs::default();
        jobs.request(&src(4), false);
        let r = rows_of(2, &inst, &l, &jobs, &[src(2)]);
        let got: Vec<(String, RowState, bool)> = r.iter().map(|r| (melee_modes::tu::nucleus_drawer::full_name(&r.name, &r.colour), r.state, r.safe)).collect();
        assert_eq!(
            got,
            [
                ("Skin 1 Orange".to_string(), RowState::Installed { costume: 6 }, true),
                ("Local".to_string(), RowState::Installed { costume: 7 }, false),
                ("Skin 2 Green".to_string(), RowState::Staged, false),
                ("Skin 4".to_string(), RowState::Installing, false),
            ]
        );
        assert_eq!(r[2].key, key_of(&src(2)));
        assert_eq!(r[1].key, 0);
    }

    #[test]
    fn blocked_skin_is_not_offered_or_equipped() {
        let bad = SkinSource { nucleus_mod: 17331, nucleus_file: 15904, sha256: SkinSource::parse_hex(crate::skin_exchange::BLOCKED[0].0).unwrap(), partner: None };
        // installed already (an earlier run) and on the list: no row either way
        let inst = vec![DrawerRow { costume: 5, name: "Funky".into(), shareable: false, like: 0, source: Some(bad) }];
        let mut l = list(1, vec![entry(1, 1, 1)]);
        l.skins.push(ApprovedEntry { source: bad, ..entry(2, 1, 0) });
        let r = rows_of(1, &inst, &l, &Jobs::default(), &[]);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].key, key_of(&src(1)));
        // the built-in list names it (the crash skin is one of the owner's posts): the drawer drops it
        let b = builtin();
        assert!(b.skins.iter().any(|e| e.source.sha256 == bad.sha256));
        assert!(rows_of(1, &[], &b, &Jobs::default(), &[]).iter().all(|r| r.key != key_of(&bad)));
    }

    #[test]
    fn every_row_reads_differently() {
        // two posts' Default Fox skins with the same title, one installed with that title too, and a Blue
        let mut es = vec![entry(1, 2, 0), entry(2, 2, 0), entry(3, 2, 3), entry(4, 2, 0)];
        for e in &mut es {
            e.title = "Monochrome Animelee".into();
        }
        let inst = vec![DrawerRow { costume: 4, name: "Monochrome  Animelee".into(), shareable: false, like: 0, source: None }];
        let r = rows_of(2, &inst, &list(1, es), &Jobs::default(), &[]);
        let names: Vec<String> = r.iter().map(|r| melee_modes::tu::nucleus_drawer::full_name(&r.name, &r.colour)).collect();
        // numbered by the skins' keys; the installed local skin (no source, key 0) last
        assert_eq!(names, ["Monochrome Animelee 4", "Monochrome Animelee", "Monochrome Animelee 2", "Monochrome Animelee Green", "Monochrome Animelee 3"]);
        // two titles that cut to the same label
        let mut a = vec![entry(5, 2, 1), entry(6, 2, 1)];
        a[0].title = "Monochrome Animelee".into();
        a[1].title = "Monochrome Project".into();
        let r2 = rows_of(2, &[], &list(1, a), &Jobs::default(), &[]);
        let l2: Vec<String> = r2.iter().map(|r| melee_modes::tu::nucleus_drawer::label(&r.name, &r.colour, 20)).collect();
        assert_eq!(l2, ["Monochrome... Orange", "Monochro... Orange 2"], "the number costs the title two characters");
        // a generated number never lands on a real name: "Foo", "Foo", and a real "Foo 2"
        let mut c = vec![entry(7, 2, 0), entry(8, 2, 0), entry(9, 2, 0)];
        c[0].title = "Foo".into();
        c[1].title = "Foo".into();
        c[2].title = "Foo 2".into();
        let r3 = rows_of(2, &[], &list(1, c), &Jobs::default(), &[]);
        let n3: Vec<String> = r3.iter().map(|r| melee_modes::tu::nucleus_drawer::full_name(&r.name, &r.colour)).collect();
        assert_eq!(n3, ["Foo", "Foo 3", "Foo 2"]);
        // the number follows the skin, not the row: the same two skins in the other order keep their names
        let mut d = vec![entry(10, 2, 0), entry(11, 2, 0)];
        d[0].title = "Bar".into();
        d[1].title = "Bar".into();
        let k = |r: &[Row]| r.iter().map(|r| (r.key, melee_modes::tu::nucleus_drawer::full_name(&r.name, &r.colour))).collect::<std::collections::BTreeMap<_, _>>();
        let fwd = k(&rows_of(2, &[], &list(1, d.clone()), &Jobs::default(), &[]));
        d.reverse();
        assert_eq!(k(&rows_of(2, &[], &list(1, d), &Jobs::default(), &[])), fwd);
        // and their cut labels too
        let labels: Vec<String> = r.iter().map(|r| melee_modes::tu::nucleus_drawer::label(&r.name, &r.colour, 20)).collect();
        for (i, a) in labels.iter().enumerate() {
            for b in &labels[i + 1..] {
                assert_ne!(a, b);
            }
        }
        // the built-in list: every fighter's rows read differently
        let b = builtin();
        for ck in 0..26 {
            let r = rows_of(ck, &[], &b, &Jobs::default(), &[]);
            let l: Vec<String> = r.iter().map(|r| melee_modes::tu::nucleus_drawer::label(&r.name, &r.colour, melee_modes::tu::nucleus_drawer::NAME_MAX)).collect();
            for (i, a) in l.iter().enumerate() {
                assert!(!l[i + 1..].contains(a), "ck {ck}: two rows read {a:?}");
            }
        }
    }

    #[test]
    fn partner_fighters_without_a_partner_file_are_hidden() {
        // ck 14 Ice Climbers (Popo needs Nana), ck 18 Zelda (needs Sheik), ck 2 Fox (no partner)
        let mut with = entry(1, 14, 0);
        with.source.partner = Some(PartnerSource { nucleus_file: 9, sha256: [9; 32] });
        let l = list(1, vec![entry(2, 14, 1), with.clone(), entry(3, 18, 0), entry(4, 2, 0)]);
        assert_eq!(rows_of(14, &[], &l, &Jobs::default(), &[]).iter().map(|r| r.key).collect::<Vec<_>>(), [key_of(&with.source)]);
        assert!(rows_of(18, &[], &l, &Jobs::default(), &[]).is_empty());
        assert_eq!(rows_of(2, &[], &l, &Jobs::default(), &[]).len(), 1);
        assert!(!installable(14, &src(2)) && installable(14, &with.source) && installable(2, &src(4)));
        // the built-in list: its four Ice Climbers entries have no Nana file (the owner's item): none offered; its
        // Zelda entries name their Sheik files: all five offered
        let b = builtin();
        assert_eq!(b.skins.iter().filter(|e| e.character == 14 && e.source.partner.is_none()).count(), 4);
        assert!(rows_of(14, &[], &b, &Jobs::default(), &[]).is_empty());
        assert_eq!(rows_of(18, &[], &b, &Jobs::default(), &[]).len(), 5);
    }

    #[test]
    fn names_keep_their_colour() {
        assert_eq!(row_title("  Cloud \u{e9} Aerith "), "Cloud Aerith");
        assert_eq!(row_title("DBZ Pack | Goku"), "DBZ Pack | Goku");
        // ck 2 = Fox: Nr, Or, La, Gr
        assert_eq!(row_colour(2, 0), "");
        assert_eq!(row_colour(2, 2), "Purple");
    }
}
