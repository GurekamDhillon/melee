//! The skin registry: the port of pc/platform/gw_skins_core.h (the pure logic: rows, order, the 255 cap, team colours,
//! part visibility, Kirby hat rows, the netplay wire costume) and gw_skins_boot.inc (the engine half: every mounted
//! mod of kind "skin" has its mod.json read with Geno's strict JSON reader, its costume files are stat'ed, and the rows
//! are handed to the core). A costume with a `source` (its Nucleus ids and SHA-256) has its file read once here, at
//! build, and hashed: a row whose bytes do not match is refused.
//!
//! A skin costume is one row appended to a fighter's own costume list (retail, m-ex or a Geno define: target
//! `{"geno": "<define key>"}`). The game asks through the `Skins_*` callees (ftdata's costume tables, gm_1601's costume
//! counts and team colours, mex_data's part visibility and Kirby hat rows) and through the define queries in
//! geno_host (`DefineCostumeCount`, `DefineCostumeName`, `DefineHasArt`, `DefineArtOpen`).
//!
//! Nothing here is simulation state: costumes are cosmetic, and a skin the other side lacks is shown as the default.
//! The C folds nothing of a skin into the netplay identity (gw_mexid.c), and neither does this.
#![allow(non_snake_case, static_mut_refs)]

use melee_script::geno::json::{Doc, Ty};

pub const SK_FK_MAX: usize = 160;
pub const SK_CAP: i32 = 255;
pub const SK_WIRE_TAG: i32 = 0x4000_0000;
pub const SK_WIRE_MASK: i32 = 0x3FFF_FFFF;
const SK_PATH: usize = 160;
const SK_SYM: usize = 96;
const SK_NAME: usize = 24;
const SK_ID: usize = 64;

/// `sk_costume`.
#[derive(Clone, Debug, Default)]
pub struct Costume {
    pub fk: i32,
    pub mod_id: String,
    pub entry: i32,
    pub order: i32,
    pub name: String,
    pub file: String,
    pub joint: String,
    pub matanim: String,
    pub csp: Option<Art>,
    pub stock: Option<Art>,
    pub team: i32,
    pub like: i32,
    pub kirby_hat: i32,
    pub partner: bool,
    pub pfile: String,
    pub pjoint: String,
    pub pmat: String,
    pub id: u64,
    pub index: i32,
    pub partner_row: bool,
    /// The mod's payload folder (files/).
    pub payload: std::path::PathBuf,
    /// The skin's identity (mod.json costume key `source`): its Nucleus mod and file ids plus the SHA-256 of `file` as
    /// installed, checked when the row is read. None: a skin whose mod.json names none.
    pub source: Option<SkinSource>,
    /// The SHA-256 of `file`, with or without a `source`. For this machine's own use, like [`SkinSource::local`].
    pub sha256: Option<[u8; 32]>,
    /// The skeleton verdict (skin_share.rs, [`set_shareable`]): `file`'s `*_Share_joint` tree equals its `like` colour's
    /// vanilla costume's, so the row may leave this machine (reports, the exchange, overrides). False until set.
    pub shareable: bool,
}

/// A skin's own portrait or stock icon: its path in the mod's files/ and its .gxtex bytes, read once with the row.
pub type Art = std::sync::Arc<(String, Vec<u8>)>;

/// A skin's identity: the Nucleus mod and file ids plus the SHA-256 of the costume DAT as installed. Two Nucleus files
/// with identical bytes stay two identities (the ids differ); the hash alone never names a skin. A skin that did not
/// come from Nucleus has ids 0 ([`SkinSource::local`]): that identity is for this machine only and is never sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SkinSource {
    pub nucleus_mod: i64,
    pub nucleus_file: i64,
    pub sha256: [u8; 32],
    /// The partner file (Ice Climbers' Nana, Zelda's Sheik): its own Nucleus file id (same post) and SHA-256. A skin
    /// that names one is one unit with it: fetched, verified, installed and shown together, or not at all.
    pub partner: Option<PartnerSource>,
}

/// A skin's partner file: `partner_file` and `partner_sha256` in every JSON shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PartnerSource {
    pub nucleus_file: i64,
    pub sha256: [u8; 32],
}

/// The `nucleus_mod` of a skin from our own mods (melee.rs/mods), which has no post: a peer that has the mod shows it, and
/// one that does not, or an older game, stays retail.
pub const OURS: i64 = u32::MAX as i64;

impl SkinSource {
    pub fn is_ours(&self) -> bool {
        self.nucleus_mod == OURS
    }
    pub fn local(sha256: [u8; 32], partner: Option<[u8; 32]>) -> Self {
        SkinSource { nucleus_mod: 0, nucleus_file: 0, sha256, partner: partner.map(|sha256| PartnerSource { nucleus_file: 0, sha256 }) }
    }
    pub fn is_local(&self) -> bool {
        self.nucleus_mod == 0 && self.nucleus_file == 0
    }
    /// Its ids are all at least 1 (Nucleus), or all 0 (local).
    pub fn ids_ok(&self) -> bool {
        let ids = [self.nucleus_mod, self.nucleus_file, self.partner.map_or(self.nucleus_file, |p| p.nucleus_file)];
        ids.iter().all(|&i| i >= 1) || ids == [0; 3]
    }
    /// The display form: `sk1-` and the first 16 hex digits of the hash.
    pub fn short(&self) -> String {
        format!("sk1-{}", &self.hex()[..16])
    }
    /// The whole hash, lowercase hex.
    pub fn hex(&self) -> String {
        hex32(&self.sha256)
    }
    /// 64 hex digits (either case) -> the hash; None for anything else.
    pub fn parse_hex(s: &str) -> Option<[u8; 32]> {
        let b = s.as_bytes();
        if b.len() != 64 {
            return None;
        }
        let nib = |c: u8| (c as char).to_digit(16).map(|v| v as u8);
        let mut out = [0u8; 32];
        for (i, o) in out.iter_mut().enumerate() {
            *o = nib(b[2 * i])? << 4 | nib(b[2 * i + 1])?;
        }
        Some(out)
    }
}

pub fn hex32(h: &[u8; 32]) -> String {
    h.iter().map(|b| format!("{b:02x}")).collect()
}

/// The largest costume file a sourced row hashes (a retail costume is well under 1 MiB).
const SK_SOURCE_MAX: usize = 8 << 20;
// one read cap for a costume file: the check cache's hash memo (skin_checks.rs) serves both readers
const _: () = assert!(SK_SOURCE_MAX == COSTUME_FILE_MAX);

/// The largest costume file the registry's symbol check reads (any skin row; over it the row is refused, logged), and
/// the mods overlay's check of a retail costume replacement (melee mods.rs `guard_costumes`).
pub const COSTUME_FILE_MAX: usize = 8 << 20;

/// `sk_registry`.
pub struct Reg {
    pub c: Vec<Costume>,
    pub base: [i32; SK_FK_MAX],
    pub first: [i32; SK_FK_MAX],
    pub added: [i32; SK_FK_MAX],
    pub refused: i32,
    pub finalized: bool,
    /// sk_sink: the messages (the engine logs them; the tests read them)
    pub log: Vec<String>,
    /// The per-file check verdicts (skin_checks.rs) and the render check, while the registry is built; off (every
    /// check runs, no render check) for a registry built by hand.
    pub checks: crate::skin_checks::CheckStore,
    pub guard: Option<&'static RenderGuard>,
    /// The checks the last build answered from the cache / ran.
    pub check_hits: u32,
    pub check_runs: u32,
}
impl Default for Reg {
    fn default() -> Self {
        Reg { c: Vec::new(), base: [0; SK_FK_MAX], first: [-1; SK_FK_MAX], added: [0; SK_FK_MAX], refused: 0, finalized: false, log: Vec::new(), checks: Default::default(), guard: None, check_hits: 0, check_runs: 0 }
    }
}

/// snprintf into a char[cap] (ASCII-safe truncation at a char boundary).
fn capped(s: &str, cap: usize) -> String {
    if s.len() < cap {
        return s.to_string();
    }
    let mut e = cap - 1;
    while e > 0 && !s.is_char_boundary(e) {
        e -= 1;
    }
    s[..e].to_string()
}

fn sk_mix(mut h: u64, v: u64) -> u64 {
    h ^= v;
    h = h.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h ^= h >> 31;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 29;
    h
}

/// `sk_identity(mod, entry, stamp)`.
pub fn sk_identity(m: &str, entry: i32, stamp: &str) -> u64 {
    let mut h = 0x534B_494E_0000_0001u64;
    for &b in m.as_bytes() {
        h = sk_mix(h, b.to_ascii_lowercase() as u64);
    }
    h = sk_mix(h, 0xFF);
    h = sk_mix(h, entry as u32 as u64);
    h = sk_mix(h, 0xFE);
    for &b in stamp.as_bytes() {
        h = sk_mix(h, b as u64);
    }
    h
}

fn strcasecmp(a: &str, b: &str) -> core::cmp::Ordering {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    for i in 0.. {
        let x = a.get(i).copied().unwrap_or(0).to_ascii_lowercase();
        let y = b.get(i).copied().unwrap_or(0).to_ascii_lowercase();
        if x != y {
            return x.cmp(&y);
        }
        if x == 0 {
            break;
        }
    }
    core::cmp::Ordering::Equal
}

/// `sk_cmp`: (fk, partner row, order, mod id case-folded then exact, entry).
fn sk_cmp(a: &Costume, b: &Costume) -> core::cmp::Ordering {
    a.fk.cmp(&b.fk)
        .then(a.partner_row.cmp(&b.partner_row))
        .then(a.order.cmp(&b.order))
        .then_with(|| strcasecmp(&a.mod_id, &b.mod_id))
        .then_with(|| a.mod_id.as_bytes().cmp(b.mod_id.as_bytes()))
        .then(a.entry.cmp(&b.entry))
}

/// `sk_partner_of`: Popo -> Nana, Zelda -> Sheik.
fn sk_partner_of(fk: i32) -> i32 {
    match fk {
        10 => 11,
        19 => 7,
        _ => -1,
    }
}
fn sk_is_partner_kind(fk: i32) -> bool {
    fk == 11 || fk == 7
}

impl Costume {
    /// This row for the skeleton judge, on a fighter with `base` colours of its own. None: no `source`.
    fn share_row(&self, base: i32) -> Option<ShareRow> {
        Some(ShareRow {
            source: self.source?,
            fk: self.fk,
            index: self.index,
            like: if (0..base).contains(&self.like) { self.like } else { 0 },
            file: self.payload.join(&self.file),
            partner_fk: sk_partner_of(self.fk),
            pfile: self.partner.then(|| self.payload.join(&self.pfile)),
        })
    }
}

impl Reg {
    fn say(&mut self, m: String) {
        self.log.push(m);
    }

    /// `sk_add`: a copy of a validated row; -1 for a FighterKind outside the table.
    pub fn add(&mut self, s: &Costume) -> i32 {
        if s.fk < 0 || s.fk as usize >= SK_FK_MAX {
            return -1;
        }
        let mut r = s.clone();
        r.partner_row = false;
        r.index = -1;
        self.c.push(r);
        0
    }

    fn fighter_name(fk: i32, name_fn: &dyn Fn(i32) -> Option<String>) -> String {
        match name_fn(fk) {
            Some(n) if !n.is_empty() => n,
            _ => format!("fighter {fk}"),
        }
    }

    /// `sk_finalize(base_fn, name_fn)`: order the rows, give indices after each fighter's own costumes, refuse past
    /// SK_CAP, resolve team claims, generate the partner rows. Idempotent.
    pub fn finalize(&mut self, base_fn: &dyn Fn(i32) -> i32, name_fn: &dyn Fn(i32) -> Option<String>) {
        if self.finalized {
            return;
        }
        self.finalized = true;
        for fk in 0..SK_FK_MAX {
            self.base[fk] = base_fn(fk as i32);
        }
        let mut rows = core::mem::take(&mut self.c);
        rows.sort_by(sk_cmp);
        let mut out: Vec<Costume> = Vec::with_capacity(rows.len() * 2 + 1);
        let mut seen = [0i32; SK_FK_MAX];
        for s in &rows {
            let fk = s.fk;
            let f = fk as usize;
            if sk_is_partner_kind(fk) {
                let m = format!(
                    "skins: {}/{}: {} takes its main fighter's skins - target {} instead",
                    s.mod_id, s.entry, Self::fighter_name(fk, name_fn), if fk == 11 { "popo" } else { "zelda" }
                );
                self.say(m);
                self.refused += 1;
                continue;
            }
            if self.base[f] <= 0 {
                let m = format!("skins: {}/{}: {} has no costume list - skipped", s.mod_id, s.entry, Self::fighter_name(fk, name_fn));
                self.say(m);
                self.refused += 1;
                continue;
            }
            let idx = self.base[f] + seen[f];
            if idx >= SK_CAP {
                self.refused += 1;
                seen[f] += 1;
                if idx == SK_CAP {
                    let m = format!("skins: {} is at {} costumes - refused {} (and any later ones)", Self::fighter_name(fk, name_fn), SK_CAP, s.mod_id);
                    self.say(m);
                }
                continue;
            }
            seen[f] += 1;
            let mut r = s.clone();
            r.index = idx;
            out.push(r);
            self.added[f] += 1;
            let partner = sk_partner_of(fk);
            if partner >= 0 && self.base[partner as usize] == self.base[f] {
                let mut p = out.last().unwrap().clone();
                p.fk = partner;
                p.partner_row = true;
                p.team = -1;
                if p.partner {
                    p.file = p.pfile.clone();
                    p.joint = p.pjoint.clone();
                    p.matanim = p.pmat.clone();
                } else {
                    // the installer copies the partner's costume 0
                    p.file.clear();
                    p.joint.clear();
                    p.matanim.clear();
                }
                p.csp = None;
                p.stock = None;
                self.added[partner as usize] += 1;
                out.push(p);
            } else if partner >= 0 {
                let m = format!(
                    "skins: {}/{}: the partner kind has {} costumes against {} - it keeps its default",
                    s.mod_id, s.entry, self.base[partner as usize], self.base[f]
                );
                self.say(m);
            }
        }
        out.sort_by(|a, b| a.fk.cmp(&b.fk).then(a.index.cmp(&b.index)));
        self.c = out;
        self.first = [-1; SK_FK_MAX];
        for i in 0..self.c.len() {
            let f = self.c[i].fk as usize;
            if self.first[f] < 0 {
                self.first[f] = i as i32;
            }
            // a team colour is claimed once; the first row in order keeps it
            if self.c[i].team >= 0 {
                for j in self.first[f] as usize..i {
                    if self.c[j].team == self.c[i].team {
                        let t = self.c[i].team;
                        let m = format!(
                            "skins: {}/{}: team {} is already costume {} - ignored",
                            self.c[i].mod_id, self.c[i].entry, if t == 0 { "red" } else if t == 1 { "blue" } else { "green" }, self.c[j].index
                        );
                        self.say(m);
                        self.c[i].team = -1;
                        break;
                    }
                }
            }
        }
        // two skins of one fighter with the same 30-bit wire identity would show each other's costume on a peer
        let n = self.c.len();
        for i in 0..n {
            let mut j = i + 1;
            while j < n && self.c[j].fk == self.c[i].fk {
                if (self.c[j].id & SK_WIRE_MASK as u64) == (self.c[i].id & SK_WIRE_MASK as u64) {
                    let m = format!(
                        "skins: {}/{} and {}/{} share a netplay identity (cosmetic only)",
                        self.c[i].mod_id, self.c[i].entry, self.c[j].mod_id, self.c[j].entry
                    );
                    self.say(m);
                }
                j += 1;
            }
        }
    }

    fn valid(fk: i32) -> bool {
        fk >= 0 && (fk as usize) < SK_FK_MAX
    }
    pub fn base_of(&self, fk: i32) -> i32 {
        if Self::valid(fk) { self.base[fk as usize] } else { 0 }
    }
    pub fn added_of(&self, fk: i32) -> i32 {
        if Self::valid(fk) { self.added[fk as usize] } else { 0 }
    }
    /// `sk_total`: the costume count with the skins.
    pub fn total(&self, fk: i32) -> i32 {
        if Self::valid(fk) { self.base[fk as usize] + self.added[fk as usize] } else { 0 }
    }
    /// `sk_row`: the row of absolute costume `idx`, None for an original costume or none at all.
    pub fn row(&self, fk: i32, idx: i32) -> Option<&Costume> {
        if !Self::valid(fk) || self.first[fk as usize] < 0 || idx < self.base[fk as usize] {
            return None;
        }
        let j = self.first[fk as usize] + (idx - self.base[fk as usize]);
        let r = self.c.get(usize::try_from(j).ok()?)?;
        (r.fk == fk && r.index == idx).then_some(r)
    }
    /// `sk_team`: the costume a skin declared team colour `t`, or -1.
    pub fn team(&self, fk: i32, t: i32) -> i32 {
        if !Self::valid(fk) || self.first[fk as usize] < 0 {
            return -1;
        }
        self.c[self.first[fk as usize] as usize..].iter().take_while(|r| r.fk == fk).find(|r| r.team == t).map_or(-1, |r| r.index)
    }
    fn row_mut(&mut self, fk: i32, idx: i32) -> Option<&mut Costume> {
        let j = self.row(fk, idx).map(|r| r as *const Costume)?;
        self.c.iter_mut().find(|r| core::ptr::eq(*r, j))
    }
    /// The skeleton verdict of costume `idx` (and of its partner row, which shows the same skin on Nana / Sheik).
    pub fn set_shareable(&mut self, fk: i32, idx: i32, ok: bool) {
        if let Some(r) = self.row_mut(fk, idx) {
            r.shareable = ok;
        }
        let p = sk_partner_of(fk);
        if p >= 0 {
            if let Some(r) = self.row_mut(p, idx).filter(|r| r.partner_row) {
                r.shareable = ok;
            }
        }
    }
    /// Every sourced main row, for the skeleton judge.
    pub fn share_rows(&self) -> Vec<ShareRow> {
        self.c
            .iter()
            .filter(|r| !r.partner_row)
            .filter_map(|r| r.share_row(self.base[r.fk as usize]))
            .collect()
    }
    /// Run `judge` over the sourced rows and keep its verdicts.
    pub fn judge_shareable(&mut self, judge: &dyn Fn(&[ShareRow]) -> Vec<bool>) {
        let rows = self.share_rows();
        if rows.is_empty() {
            return;
        }
        let v = judge(&rows);
        for (r, ok) in rows.iter().zip(v) {
            self.set_shareable(r.fk, r.index, ok);
        }
    }
    /// The lowest index of `fk` whose source hash is `sha` (rows are in index order after finalize).
    pub fn find_by_sha(&self, fk: i32, sha: &[u8; 32]) -> Option<i32> {
        if !Self::valid(fk) || self.first[fk as usize] < 0 {
            return None;
        }
        self.c[self.first[fk as usize] as usize..].iter().take_while(|r| r.fk == fk).find(|r| r.source.is_some_and(|s| &s.sha256 == sha)).map(|r| r.index)
    }
    /// `sk_like`.
    pub fn like(&self, fk: i32, idx: i32) -> i32 {
        let Some(r) = self.row(fk, idx) else { return -1 };
        if r.like >= 0 && r.like < self.base[fk as usize] { r.like } else { 0 }
    }
    /// `sk_kirby_row`.
    pub fn kirby_row(&self, fk: i32, idx: i32) -> i32 {
        let Some(r) = self.row(fk, idx) else { return -1 };
        if (0..=5).contains(&r.kirby_hat) {
            return r.kirby_hat;
        }
        self.like(fk, idx) % 6
    }
    /// `sk_to_wire`.
    pub fn to_wire(&self, fk: i32, idx: i32) -> i32 {
        if idx < 0 {
            return 0;
        }
        if idx < self.base_of(fk) {
            return idx;
        }
        if let Some(r) = self.row(fk, idx) {
            return SK_WIRE_TAG | (r.id as i32 & SK_WIRE_MASK);
        }
        if idx < SK_CAP { idx } else { 0 }
    }
    /// `sk_from_wire`: a peer's wire value -> this install's index (unknown: 0, the default).
    pub fn from_wire(&self, fk: i32, wire: i32) -> i32 {
        if wire < 0 {
            return 0;
        }
        if wire & SK_WIRE_TAG == 0 {
            let b = self.base_of(fk);
            if b <= 0 {
                return if wire < SK_CAP { wire } else { 0 };
            }
            return if wire < b { wire } else { 0 };
        }
        if !Self::valid(fk) || self.first[fk as usize] < 0 {
            return 0;
        }
        self.c[self.first[fk as usize] as usize..]
            .iter()
            .take_while(|r| r.fk == fk)
            .find(|r| (r.id as i32 & SK_WIRE_MASK) == (wire & SK_WIRE_MASK) && !r.partner_row)
            .map_or(0, |r| r.index)
    }
}

// ---- the engine half (gw_skins_boot.inc) ----

/// How a skin target resolves (the host's fighter tables); a trait so the tests can stand in.
pub trait Targets {
    /// gw_Geno_DefineResolve: a define's CK, or < 1.
    fn define_resolve(&self, key: &str) -> i32;
    fn define_base_kind(&self, kind: i32) -> i32;
    fn define_costume_count_native(&self, kind: i32) -> i32;
    /// gn_kind_for_file: this install's FighterKind for a Pl file, -1 when not installed.
    fn kind_for_file(&self, pl: &str) -> i32;
}

/// `sk_fighter_label`.
fn fighter_label(fk: i32) -> Option<String> {
    use melee_script::geno::registry::VANILLA;
    if (0..27).contains(&fk) {
        return Some(VANILLA[fk as usize].1.to_string());
    }
    if fk < 0 || fk as usize >= SK_FK_MAX {
        return Some("?".into());
    }
    Some(format!("fighter {fk}"))
}

/// `sk_safe_path`: a plain relative path inside a mod's files/.
fn safe_path(p: &str) -> bool {
    let n = p.len();
    if n == 0 || n >= SK_PATH || p.starts_with('/') || p.contains('\\') || p.contains(':') {
        return false;
    }
    if p.bytes().any(|c| c < 32) {
        return false;
    }
    !p.contains("..")
}
fn printable(s: &str, min: usize, max: usize) -> bool {
    let n = s.len();
    n >= min && n <= max && s.bytes().all(|c| (32..=126).contains(&c))
}
fn file_exists(payload: &std::path::Path, rel: &str) -> bool {
    std::fs::File::open(payload.join(rel)).is_ok()
}

struct Rd<'a> {
    d: &'a Doc,
    id: &'a str,
    log: Vec<String>,
}
impl Rd<'_> {
    fn say(&mut self, m: String) {
        self.log.push(m);
    }
    /// `sk_strkey`: 1 set, 0 absent (and optional), -1 refused.
    fn strkey(&mut self, obj: i32, key: &str, out: &mut String, cap: usize, what: &str, required: bool) -> i32 {
        let v = self.d.get(obj, key);
        out.clear();
        if v < 0 {
            if required {
                let m = format!("skins: {}: {} needs \"{}\"", self.id, what, key);
                self.say(m);
            }
            return if required { -1 } else { 0 };
        }
        let n = &self.d.n[v as usize];
        if n.ty != Ty::Str || n.str.len() >= cap {
            let m = format!("skins: {}: {} \"{}\" must be a string of at most {} characters", self.id, what, key, cap - 1);
            self.say(m);
            return -1;
        }
        *out = String::from_utf8_lossy(&n.str).into_owned();
        1
    }
    fn known_keys(&mut self, obj: i32, keys: &[&str], what: &str) -> bool {
        for c in self.d.kids(obj) {
            let k = &self.d.n[c as usize].key;
            if !keys.iter().any(|x| x.as_bytes() == k.as_slice()) {
                let m = format!("skins: {}: {} has a key \"{}\" this build does not know - the mod is skipped", self.id, what, String::from_utf8_lossy(k));
                self.say(m);
                return false;
            }
        }
        true
    }
    /// `sk_int`: Ok(value, def when absent) or Err (logged).
    fn int(&mut self, obj: i32, key: &str, lo: i32, hi: i32, def: i32, what: &str) -> Result<i32, ()> {
        let v = self.d.get(obj, key);
        if v < 0 {
            return Ok(def);
        }
        let n = &self.d.n[v as usize];
        if n.ty != Ty::Num || n.num != (n.num as i32) as f64 || n.num < lo as f64 || n.num > hi as f64 {
            let m = format!("skins: {}: {} \"{}\" must be a whole number {}..{}", self.id, what, key, lo, hi);
            self.say(m);
            return Err(());
        }
        Ok(n.num as i32)
    }

    /// A costume's `source` object: Some((identity, partner hash)) or None (logged). The hashes are checked by the caller.
    fn source(&mut self, p: i32, what: &str) -> Option<SkinSource> {
        let id = self.id;
        if !self.d.is(p, Ty::Obj) || !self.known_keys(p, &["nucleus_mod", "nucleus_file", "sha256", "partner_file", "partner_sha256"], "source") {
            self.say(format!("skins: {id}: {what} source must be an object of nucleus_mod, nucleus_file, sha256, partner_file, partner_sha256"));
            return None;
        }
        let has_pf = self.d.get(p, "partner_file") >= 0;
        let mut ids = [0i64; 3];
        for (k, key) in ["nucleus_mod", "nucleus_file", "partner_file"].iter().enumerate() {
            if k == 2 && !has_pf {
                break;
            }
            let v = self.d.get(p, key);
            // a whole number 0..2^53 (the JSON reader's numbers are doubles)
            let ok = v >= 0 && {
                let n = &self.d.n[v as usize];
                n.ty == Ty::Num && n.num >= 0.0 && n.num <= 9_007_199_254_740_992.0 && n.num.fract() == 0.0
            };
            if !ok {
                self.say(format!("skins: {id}: {what} source.{key} must be a whole number"));
                return None;
            }
            ids[k] = self.d.n[v as usize].num as i64;
        }
        let mut hash = |key: &str, required: bool| -> Result<Option<[u8; 32]>, ()> {
            let v = self.d.get(p, key);
            if v < 0 && !required {
                return Ok(None);
            }
            let h = (v >= 0 && self.d.is(v, Ty::Str)).then(|| SkinSource::parse_hex(&String::from_utf8_lossy(&self.d.n[v as usize].str))).flatten();
            match h {
                Some(h) => Ok(Some(h)),
                None => {
                    self.log.push(format!("skins: {id}: {what} source.{key} must be 64 hex digits"));
                    Err(())
                }
            }
        };
        let sha = hash("sha256", true).ok()??;
        let psha = hash("partner_sha256", false).ok()?;
        let partner = match (has_pf, psha) {
            (true, Some(h)) => Some(PartnerSource { nucleus_file: ids[2], sha256: h }),
            (false, None) => None,
            _ => {
                self.say(format!("skins: {id}: {what} source.partner_file and source.partner_sha256 go together"));
                return None;
            }
        };
        let src = SkinSource { nucleus_mod: ids[0], nucleus_file: ids[1], sha256: sha, partner };
        if !src.ids_ok() {
            self.say(format!("skins: {id}: {what} source ids must all be at least 1, or all 0 (a local skin)"));
            return None;
        }
        Some(src)
    }

    /// Whether `payload/rel` hashes to `want` (read once, at most SK_SOURCE_MAX bytes); a refusal is logged with `key`.
    fn hash_matches(&mut self, ck: &mut crate::skin_checks::CheckStore, payload: &std::path::Path, rel: &str, want: &[u8; 32], what: &str, key: &str) -> bool {
        let id = self.id;
        // the hash is read once a build per file (the check cache keys on it too)
        match ck.sha(&payload.join(rel), SK_SOURCE_MAX) {
            Ok(got) => {
                if &got == want {
                    return true;
                }
                self.say(format!("skins: {id}: {what} {rel} does not match source.{key} (it hashes to {}) - refused", hex32(&got)));
            }
            Err(e) => self.say(format!("skins: {id}: {what} {rel} cannot be hashed for source.{key} ({e}) - refused")),
        }
        false
    }

    /// Whether `payload/rel` is an archive the game's costume load takes and names every non-empty symbol in `syms`
    /// ((mod.json key, symbol)): [`crate::archive::check_loadable`], the parse, symbol and decode-cap checks the load
    /// (ftdata.c load_costume -> lbArchive_80017040) would otherwise assert on (lbarchive.c:24 / :87). A refused row
    /// leaves the fighter its retail costumes. A refusal is logged.
    /// The verdict is cached by the file's SHA-256 (skin_checks.rs; a change to what passes bumps CHECK_VERSION).
    fn archive_has(&mut self, ck: &mut crate::skin_checks::CheckStore, payload: &std::path::Path, rel: &str, syms: &[(&str, &str)], what: &str) -> bool {
        let id = self.id;
        let f = payload.join(rel);
        let check = std::iter::once("load".to_string()).chain(syms.iter().map(|(k, v)| format!("{k}={v}"))).collect::<Vec<_>>().join(" ");
        let v = ck.verdict(&f, COSTUME_FILE_MAX, &check, || match melee_core::inlimits::read_capped(&f, COSTUME_FILE_MAX) {
            // a read error is not a verdict on the bytes: not cached
            Err(e) => (Err(format!("cannot be read ({e})")), false),
            Ok(b) => {
                // the decode reads a symbol as what its name says
                let other = |(k, v): &&(&str, &str)| {
                    let want = if k.ends_with("joint") { "HSD_Joint" } else { "HSD_MatAnimJoint" };
                    crate::dat_types::type_of(v).is_some_and(|t| !matches!(t, crate::dat_types::RootType::Record(t) if t == want))
                };
                let typed = syms.iter().find(other).map_or(Ok(0), |(k, v)| Err(format!("has \"{v}\" for its {k}, which is something else")));
                (crate::archive::check_loadable(&b, syms).and(typed), true)
            }
        });
        let why = match v {
            Ok(_) => return true,
            Err(e) => e,
        };
        self.say(format!("skins: {id}: {what} {rel} {why} - refused, the fighter keeps its retail costumes"));
        false
    }

    /// `sk_resolve_target`: the FighterKind a target names, or -1 (logged).
    fn target(&mut self, t: i32, tg: &dyn Targets) -> i32 {
        let id = self.id;
        if !self.d.is(t, Ty::Obj) {
            self.say(format!("skins: {id}: skin.target must be an object"));
            return -1;
        }
        if !self.known_keys(t, &["retail", "mex", "geno"], "skin.target") {
            return -1;
        }
        let kids = self.d.kids(t);
        if kids.len() != 1 {
            self.say(format!("skins: {id}: skin.target names exactly one of retail, mex, geno"));
            return -1;
        }
        let c = &self.d.n[kids[0] as usize];
        let key = String::from_utf8_lossy(&c.key).into_owned();
        if c.ty != Ty::Str || c.str.len() >= SK_PATH {
            self.say(format!("skins: {id}: skin.target.{key} must be a string"));
            return -1;
        }
        let name = String::from_utf8_lossy(&c.str).into_owned();
        if key == "geno" {
            let ck = tg.define_resolve(&name);
            if ck < 1 {
                self.say(format!("skins: {id}: Geno define \"{name}\" is not installed - skipped"));
                return -1;
            }
            if tg.define_base_kind(ck - 1) >= 0 && tg.define_costume_count_native(ck - 1) == 0 {
                self.say(format!("skins: {id}: define \"{name}\" wears Mario's costumes - its skins are installed as Mario's"));
                return 0;
            }
            return ck - 1;
        }
        if key == "retail" {
            let pl = melee_script::geno::registry::target_file(&name);
            let fk = if pl.is_empty() { -1 } else { tg.kind_for_file(&pl) };
            if !(0..27).contains(&fk) {
                self.say(format!("skins: {id}: \"{name}\" is not a retail fighter (mario, fox, captain, ...)"));
                return -1;
            }
            return fk;
        }
        // mex: the fighter's Pl file
        let pl = if name.len() > 4 && name[name.len() - 4..].eq_ignore_ascii_case(".dat") { name.clone() } else { format!("{name}.dat") };
        let fk = tg.kind_for_file(&pl);
        if fk < melee_script::geno::registry::GN_MEX_KIND0 {
            self.say(format!("skins: {id}: m-ex fighter {pl} is not installed - skipped"));
            return -1;
        }
        fk
    }
}

/// `sk_read_text(id, payload, text)`: one skin mod's mod.json -> rows added to `reg`. The number of costumes taken.
pub fn read_text(reg: &mut Reg, id: &str, payload: &std::path::Path, text: &[u8], tg: &dyn Targets) -> i32 {
    const COS_KEYS: [&str; 13] = ["target", "name", "file", "joint", "matanim", "team", "like", "kirby_hat", "csp", "stock", "icon", "partner", "source"];
    let (d, root) = Doc::parse(text);
    let mut r = Rd { d: &d, id, log: Vec::new() };
    let taken = read_doc(&mut r, reg, root, payload, tg, &COS_KEYS);
    reg.log.append(&mut r.log);
    taken
}

fn read_doc(r: &mut Rd, reg: &mut Reg, root: i32, payload: &std::path::Path, tg: &dyn Targets, cos_keys: &[&str]) -> i32 {
    let (d, id) = (r.d, r.id);
    if root < 0 || !d.is(root, Ty::Obj) {
        let e = if d.err.is_empty() { "?" } else { d.err };
        r.say(format!("skins: {id}: mod.json is not valid JSON ({e})"));
        return 0;
    }
    let sk = d.get(root, "skin");
    if !d.is(sk, Ty::Obj) {
        r.say(format!("skins: {id}: kind \"skin\" needs a \"skin\" object"));
        return 0;
    }
    let str_of = |k: &str, cap: usize| {
        let v = d.get(root, k);
        if d.is(v, Ty::Str) { capped(&d.text(v), cap) } else { String::new() }
    };
    let mut stamp = str_of("hash", 96);
    if stamp.is_empty() {
        stamp = str_of("version", 96);
    }
    let modname = str_of("name", SK_NAME * 2);
    if !r.known_keys(sk, &["format", "target", "order", "costumes"], "skin") {
        return 0;
    }
    let Ok(format) = r.int(sk, "format", 1, 1_000_000, 1, "skin") else { return 0 };
    if format != 1 {
        r.say(format!("skins: {id}: skin format {format} is newer than this build reads (1) - skipped"));
        return 0;
    }
    let Ok(order) = r.int(sk, "order", -1_000_000, 1_000_000, 0, "skin") else { return 0 };
    // the fighter of every costume that names none of its own (a mod for the whole cast)
    let all = d.get(sk, "target");
    let all_fk = if all >= 0 { r.target(all, tg) } else { -1 };
    if all >= 0 && all_fk < 0 {
        return 0;
    }
    let c = d.get(sk, "costumes");
    if !d.is(c, Ty::Arr) || d.n[c as usize].first < 0 {
        r.say(format!("skins: {id}: skin.costumes must list at least one costume"));
        return 0;
    }
    let kids = d.kids(c);
    let ncost = kids.len();
    let mut taken = 0;
    for (entry, &v) in kids.iter().enumerate() {
        let entry = entry as i32;
        let what = format!("costume {}", entry + 1);
        let mut s = Costume {
            fk: all_fk,
            mod_id: capped(id, SK_ID),
            entry,
            order,
            team: -1,
            kirby_hat: -1,
            payload: payload.to_path_buf(),
            ..Default::default()
        };
        if !d.is(v, Ty::Obj) {
            r.say(format!("skins: {id}: {what} must be an object"));
            continue;
        }
        if !r.known_keys(v, cos_keys, &what) {
            continue;
        }
        let own = d.get(v, "target");
        if own >= 0 || all < 0 {
            s.fk = r.target(own, tg);
            if s.fk < 0 {
                continue;
            }
        }
        let fk = s.fk;
        let mut bad = r.strkey(v, "name", &mut s.name, SK_NAME, &what, false) < 0;
        if !bad && !s.name.is_empty() && !printable(&s.name, 1, SK_NAME - 1) {
            r.say(format!("skins: {id}: {what} name must be printable ASCII, 1..{} characters", SK_NAME - 1));
            bad = true;
        }
        if !bad && s.name.is_empty() {
            let cut = |t: &str, n: usize| -> String { capped(t, n + 1) };
            s.name = if !modname.is_empty() && ncost == 1 {
                cut(&modname, 23)
            } else if !modname.is_empty() {
                capped(&format!("{} {}", cut(&modname, 18), entry + 1), SK_NAME)
            } else {
                capped(&format!("{} {}", cut(id, 18), entry + 1), SK_NAME)
            };
        }
        if !bad && r.strkey(v, "file", &mut s.file, SK_PATH, &what, true) < 0 {
            bad = true;
        }
        if !bad && !safe_path(&s.file) {
            r.say(format!("skins: {id}: {what} file \"{}\" must be a plain relative path inside files/", s.file));
            bad = true;
        }
        if !bad && !file_exists(payload, &s.file) {
            r.say(format!("skins: {id}: {what} file {} is not in the mod's files/ - skipped", s.file));
            bad = true;
        }
        if !bad && r.strkey(v, "joint", &mut s.joint, SK_SYM, &what, true) < 0 {
            bad = true;
        }
        if !bad && r.strkey(v, "matanim", &mut s.matanim, SK_SYM, &what, false) < 0 {
            bad = true;
        }
        if !bad && !r.archive_has(&mut reg.checks, payload, &s.file, &[("joint", &s.joint), ("matanim", &s.matanim)], &what) {
            reg.refused += 1;
            bad = true;
        }
        if !bad {
            let p = d.get(v, "team");
            if p >= 0 {
                let t = if d.is(p, Ty::Str) { d.n[p as usize].str.as_slice() } else { b"" };
                s.team = match t {
                    b"red" => 0,
                    b"blue" => 1,
                    b"green" => 2,
                    _ => {
                        bad = true;
                        -1
                    }
                };
                if bad {
                    r.say(format!("skins: {id}: {what} team must be \"red\", \"blue\" or \"green\""));
                }
            }
        }
        if !bad {
            match r.int(v, "like", 0, 254, 0, &what) {
                Ok(x) => s.like = x,
                Err(()) => bad = true,
            }
        }
        if !bad {
            match r.int(v, "kirby_hat", 0, 5, -1, &what) {
                Ok(x) => s.kirby_hat = x,
                Err(()) => bad = true,
            }
        }
        if !bad {
            for key in ["csp", "stock"] {
                let mut dst = String::new();
                if r.strkey(v, key, &mut dst, SK_PATH, &what, false) < 0 {
                    bad = true;
                    break;
                }
                if !dst.is_empty() && !safe_path(&dst) {
                    r.say(format!("skins: {id}: {what} {key} \"{dst}\" must be a plain relative path"));
                    bad = true;
                    break;
                }
                if dst.is_empty() {
                    continue;
                }
                match melee_core::inlimits::read_capped(&payload.join(&dst), COSTUME_FILE_MAX) {
                    Ok(b) => *(if key == "csp" { &mut s.csp } else { &mut s.stock }) = Some(Art::new((dst, b))),
                    Err(e) => r.say(format!("skins: {id}: {what} {key} {dst} cannot be read ({e}) - default art")),
                }
            }
        }
        if !bad {
            let p = d.get(v, "partner");
            if p >= 0 {
                if !d.is(p, Ty::Obj) || !r.known_keys(p, &["file", "joint", "matanim"], "partner") {
                    bad = true;
                } else {
                    // the C's || chain: stops at the first failing step
                    let ok = r.strkey(p, "file", &mut s.pfile, SK_PATH, "partner", true) >= 0
                        && safe_path(&s.pfile)
                        && file_exists(payload, &s.pfile)
                        && r.strkey(p, "joint", &mut s.pjoint, SK_SYM, "partner", true) >= 0
                        && r.strkey(p, "matanim", &mut s.pmat, SK_SYM, "partner", false) >= 0;
                    if !ok {
                        r.say(format!("skins: {id}: {what} partner needs file (inside files/), joint, optional matanim"));
                        bad = true;
                    } else if !r.archive_has(&mut reg.checks, payload, &s.pfile, &[("partner joint", &s.pjoint), ("partner matanim", &s.pmat)], &what) {
                        reg.refused += 1;
                        bad = true;
                    } else {
                        s.partner = true;
                    }
                }
            }
        }
        if !bad {
            let p = d.get(v, "source");
            if p >= 0 {
                match r.source(p, &what) {
                    None => bad = true,
                    Some(src) => {
                        // the hash of the bytes we hold, never the declared one alone (MU recomputes too:
                        // melee-unlocked docs/cosmetic-imports.md:332-333)
                        let main_ok = r.hash_matches(&mut reg.checks, payload, &s.file, &src.sha256, &what, "sha256");
                        // one unit: a named partner must be there and verify, or the whole row is refused; a sourced
                        // Popo / Zelda skin must name one (never a skinned Popo with a retail Nana, here or on the wire)
                        let partner_ok = match src.partner {
                            None if sk_partner_of(fk) >= 0 => {
                                r.say(format!("skins: {id}: {what} is a {} skin with a source but no partner_file / partner_sha256 - refused", if fk == 10 { "Popo" } else { "Zelda" }));
                                false
                            }
                            None => true,
                            Some(_) if !s.partner => {
                                r.say(format!("skins: {id}: {what} source.partner_sha256 needs a partner file - refused"));
                                false
                            }
                            Some(ps) => r.hash_matches(&mut reg.checks, payload, &s.pfile, &ps.sha256, &what, "partner_sha256"),
                        };
                        if main_ok && partner_ok {
                            s.source = Some(src);
                        } else {
                            reg.refused += 1;
                            bad = true;
                        }
                    }
                }
            }
        }
        // the render check (melee skin_guard.rs), main file and partner: refuse only what cannot be drawn without
        // the retail envelope halt; the retail costume stays. Never part of the skeleton verdict (judge_shareable).
        if !bad {
            if let Some(g) = reg.guard {
                let mut files = vec![(fk, payload.join(&s.file), s.joint.clone())];
                if s.partner && sk_partner_of(fk) >= 0 {
                    files.push((sk_partner_of(fk), payload.join(&s.pfile), s.pjoint.clone()));
                }
                for (k, f, joint) in files {
                    match reg.checks.verdict(&f, COSTUME_FILE_MAX, &format!("guard fk={k} joint={joint}"), || g(k, &f, &joint)) {
                        Ok(0) => {}
                        Ok(n) => r.say(format!("skins: {id}: {what}: {n} joint(s) the retail metal/cloak mesh weights lack an inverse bind matrix in {}; drawn with their rest-pose inverse", f.file_name().map_or(String::new(), |x| x.to_string_lossy().into_owned()))),
                        Err(e) => {
                            r.say(format!("skins: {id}: {what} refused by the render check: {e} - the retail costume stays"));
                            reg.refused += 1;
                            bad = true;
                            break;
                        }
                    }
                }
            }
        }
        if bad {
            continue;
        }
        s.id = sk_identity(id, entry, &stamp);
        s.sha256 = reg.checks.sha(&payload.join(&s.file), COSTUME_FILE_MAX).ok();
        if reg.add(&s) == 0 {
            taken += 1;
        }
    }
    taken
}

/// A mounted mod of kind "skin": its id, its folder (mod.json) and its payload (files/).
#[derive(Clone)]
pub struct SkinMod {
    pub id: String,
    pub dir: std::path::PathBuf,
    pub payload: std::path::PathBuf,
}

/// `gw_Skins_Build`'s body: every skin mod's mod.json, sk_finalize, then the skeleton judge. Returns the registry with
/// its summary line.
pub fn build(mods: &[SkinMod], base_fn: &dyn Fn(i32) -> i32, tg: &dyn Targets) -> Reg {
    CHECKS.with(|k| {
        let mut r = build_with(mods, base_fn, tg, k.store(), k.guard);
        if let Some(j) = &k.judge {
            r.judge_shareable(j);
        }
        r
    })
}

/// One skin mod's mod.json -> rows added to `reg`. The number of costumes taken.
fn read_mod(reg: &mut Reg, m: &SkinMod, tg: &dyn Targets) -> i32 {
    // gn_read_file: at most 1 MiB
    match melee_core::inlimits::read_capped(&m.dir.join("mod.json"), 1 << 20) {
        Ok(t) => read_text(reg, &m.id, &m.payload, &t, tg),
        Err(_) => {
            reg.log.push(format!("skins: {}: mod.json cannot be read", m.id));
            0
        }
    }
}

/// [`build`] with the check cache and the render check given (tests: a cache file of their own).
pub fn build_with(mods: &[SkinMod], base_fn: &dyn Fn(i32) -> i32, tg: &dyn Targets, checks: crate::skin_checks::CheckStore, guard: Option<&'static RenderGuard>) -> Reg {
    let t0 = std::time::Instant::now();
    let mut reg = Reg { checks, guard, ..Reg::default() };
    let (mut read, mut bad) = (0, 0);
    for m in mods {
        read += 1;
        let n = read_mod(&mut reg, m, tg);
        if n == 0 {
            bad += 1;
        }
    }
    reg.end_checks(true);
    reg.finalize(base_fn, &fighter_label);
    let (mut fighters, mut costumes) = (0, 0);
    for fk in 0..SK_FK_MAX {
        if reg.added[fk] > 0 {
            fighters += 1;
            costumes += reg.added[fk];
        }
    }
    if read > 0 || costumes > 0 {
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        reg.log.push(format!(
            "skins: {read} skin mod(s) read ({bad} with nothing usable), {costumes} costume(s) on {fighters} fighter(s), {} refused, {ms:.1} ms",
            reg.refused
        ));
    }
    reg
}

impl Reg {
    /// Every file is checked: write the cache back (`prune`: this was a whole build) and say what ran.
    fn end_checks(&mut self, prune: bool) {
        let mut ck = std::mem::take(&mut self.checks);
        self.guard = None;
        ck.save(prune);
        if ck.hits + ck.runs > 0 {
            self.log.push(format!(
                "skins: file checks: {} cached, {} run, {} files read{}",
                ck.hits,
                ck.runs,
                ck.read,
                ck.discarded.as_ref().map(|d| format!(" (cache file not used: {d})")).unwrap_or_default()
            ));
        }
        self.check_hits = ck.hits;
        self.check_runs = ck.runs;
    }
}

/// A sourced skin row as the skeleton judge (skin_share.rs) sees it.
#[derive(Clone, Debug)]
pub struct ShareRow {
    pub fk: i32,
    pub index: i32,
    /// The retail colour the skin stands in for (`like`, clamped to the fighter's own costumes).
    pub like: i32,
    pub file: std::path::PathBuf,
    /// Nana / Sheik for Popo / Zelda, else -1.
    pub partner_fk: i32,
    pub pfile: Option<std::path::PathBuf>,
    pub source: SkinSource,
}

/// The skeleton judge: one verdict (true = shareable) per row, in order.
pub type ShareJudge = Box<dyn Fn(&[ShareRow]) -> Vec<bool> + Send + Sync>;

// ---- the process registry and the gw_Skins_* queries ----

static mut MODS: Vec<SkinMod> = Vec::new();
static mut REG: Option<Reg> = None;
static mut SUSPENDED: bool = false;

/// What a skin's files are checked with. Its lock is held for the whole of a check: the installer, the seed run and
/// the game's boot check on their own threads, and the check cache on disk is read and rewritten whole.
#[derive(Default)]
struct Checks {
    cache: Option<(std::path::PathBuf, String)>,
    judge: Option<ShareJudge>,
    guard: Option<&'static RenderGuard>,
}
static CHECKS: crate::arena::SysStatic<Checks> = crate::arena::SysStatic::new(Checks::default);
impl Checks {
    fn store(&self) -> crate::skin_checks::CheckStore {
        self.cache.as_ref().map_or_else(crate::skin_checks::CheckStore::off, |(p, v)| crate::skin_checks::CheckStore::load(p, v))
    }
}

/// The per-file check cache (skin_checks.rs) at `path`, its version from melee's skeleton rule `share_rule` and
/// [`crate::skin_checks::CHECK_VERSION`]; None: every check runs every build. Set with the mods, before the first query.
pub fn set_check_cache(path: Option<std::path::PathBuf>, share_rule: u32) {
    CHECKS.with(|k| k.cache = path.map(|p| (p, crate::skin_checks::version(share_rule))));
    unsafe { REG = None };
}

/// The render check of one costume file (melee skin_guard.rs): (fighter kind, file, its joint symbol) -> Ok(joints
/// drawn through the rest-pose fallback) or Err(why it is refused), and whether that verdict may be cached by the file's
/// hash (false when it rests on something else that failed, such as a disc file that could not be read).
pub type RenderGuard = Box<dyn Fn(i32, &std::path::Path, &str) -> (Result<usize, String>, bool) + Send + Sync>;

/// The render check run on every skin costume when the registry is built (main.rs). Set with the mods, before the
/// first query; None: no check (the draw-time fallback still stands).
pub fn set_render_guard(g: Option<RenderGuard>) {
    // leaked: a [`Reg`] borrows it while it is built, and it is set a few times a run at most
    CHECKS.with(|k| k.guard = g.map(|g| &*Box::leak(Box::new(g))));
    unsafe { REG = None };
}

/// The mounted skin mods (main.rs, from the mods folder's active set, mount order). Before the first query.
pub fn set_mods(mods: Vec<SkinMod>) {
    unsafe {
        MODS = mods;
        REG = None;
    }
}

/// The skeleton judge run over the sourced rows when the registry is built (main.rs: skin_share's disc check). Set with
/// the mods, before the first query; None: every row stays local only.
pub fn set_share_judge(j: Option<ShareJudge>) {
    CHECKS.with(|k| k.judge = j);
    unsafe { REG = None };
}

/// The engine's answers for a skin target (the Geno registry, the m-ex slots).
struct HostTargets;
impl Targets for HostTargets {
    fn define_resolve(&self, key: &str) -> i32 {
        crate::geno_host::DefineResolve(key)
    }
    fn define_base_kind(&self, kind: i32) -> i32 {
        crate::geno_host::DefineBaseKind(kind)
    }
    fn define_costume_count_native(&self, kind: i32) -> i32 {
        crate::geno_host::DefineCostumeCountNative(kind)
    }
    fn kind_for_file(&self, pl: &str) -> i32 {
        melee_script::geno::Registry::kind_for_file(pl, &crate::mex_host::GenoEnv { dir: std::path::PathBuf::new() })
    }
}

/// gw_mex_ftfunction_runtime.c `gw_costume_native_count`: a fighter's own costume count before any skin (the retail
/// table, or the disc's m-ex row when it gives a retail fighter more; an m-ex slot's row; a Geno define's declared
/// list, a donor-based one Mario's; the skins255 fixture). 0 = no costume list.
pub fn costume_native_count(fk: i32) -> i32 {
    const MEX0: i32 = 0x21;
    if fk < 0 {
        return 0;
    }
    if fk < MEX0 {
        let have = unsafe { melee_fighter::tu::ftdata::CostumeListsForeachCharacter[fk as usize].numCostumes } as i32;
        let n = crate::mex_host::FtCostumeCount(fk);
        let mut n = if n > have && fk < 27 { n } else { have };
        if fk == 0 {
            let t = melee_fighter::tu::ftdata::ext::Skins255_TestCount();
            if t > n {
                n = t;
            }
        }
        return n;
    }
    if fk < MEX0 + 94 {
        if crate::geno_host::DefineBaseKind(fk) >= 0 {
            let n = crate::geno_host::DefineCostumeCountNative(fk);
            return if n != 0 { n } else { costume_native_count(0) };
        }
        let k = crate::mex_host::SlotInternal(fk - MEX0);
        return if k >= 0 { crate::mex_host::FtCostumeCount(k) } else { 0 };
    }
    0
}

/// `sk_ensure`: the registry, built on first use. The retail costume table is the C's static initialiser; here it is
/// installed at engine start (melee_link), so a query before that answers empty without building.
fn reg() -> Option<&'static Reg> {
    unsafe {
        if REG.is_none() {
            if melee_fighter::tu::ftdata::CostumeListsForeachCharacter[0].numCostumes == 0 {
                return None;
            }
            // process-lifetime data: on the system heap, never in a match arena a rollback rewinds
            crate::snap_host::host_heap(|| {
                let r = build(&MODS, &costume_native_count, &HostTargets);
                for l in &r.log {
                    eprintln!("{l}");
                }
                // mex_data's part-visibility / Kirby hat readers answer from the same rows
                melee_runtime::tu::mex_data::SKINS = Some(melee_runtime::tu::mex_data::SkinRegistry {
                    base: r.base.to_vec(),
                    rows: r.c.iter().map(|c| melee_runtime::tu::mex_data::SkinRow { fk: c.fk, index: c.index, like: c.like, kirby_hat: c.kirby_hat }).collect(),
                });
                REG = Some(r);
            });
            BOOTED.store(true, core::sync::atomic::Ordering::Release);
        }
        REG.as_ref()
    }
}
fn live() -> Option<&'static Reg> {
    if unsafe { SUSPENDED } { None } else { reg() }
}

/// gw_Skins_RebuildForTest's stand-in (tests only): install a finalized registry (None: back to "not built").
pub fn install_for_test(r: Option<Reg>) {
    unsafe { REG = r };
}

/// gw_Skins_Suspend: tests that install a throw-away define on a kind a mounted skin also targets.
pub fn Suspend(on: bool) {
    unsafe { SUSPENDED = on };
}
/// The registry has been built (the engine has its costume table).
pub fn built() -> bool {
    unsafe { REG.is_some() }
}
static BOOTED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// The first registry of this run was built. Any thread.
pub fn booted() -> bool {
    BOOTED.load(core::sync::atomic::Ordering::Acquire)
}
/// Any skin mod mounted or added (the boot then builds the registry eagerly).
pub fn has_mods() -> bool {
    unsafe { !MODS.is_empty() }
}
/// mex_data's `SKINS_ENSURE`: build before a part-visibility read.
pub fn Ensure() {
    reg();
}
pub fn Added(fk: i32) -> i32 { live().map_or(0, |r| r.added_of(fk)) }
pub fn Base(fk: i32) -> i32 { reg().map_or(0, |r| r.base_of(fk)) }
pub fn Total(fk: i32) -> i32 {
    match (reg(), unsafe { SUSPENDED }) {
        (Some(r), true) => r.base_of(fk),
        (Some(r), false) => r.total(fk),
        _ => 0,
    }
}
pub fn Count() -> i32 { reg().map_or(0, |r| r.added.iter().sum()) }
/// gw_Skins_String(fk, c, which): 0 file, 1 joint, 2 matanim; None for empty (a partner row without files).
pub fn String_(fk: i32, c: i32, which: i32) -> Option<&'static str> {
    let r = live()?.row(fk, c)?;
    let s = match which {
        0 => &r.file,
        1 => &r.joint,
        _ => &r.matanim,
    };
    (!s.is_empty()).then_some(s.as_str())
}
fn interned(s: Option<&'static str>) -> *const core::ffi::c_char {
    // the rows live for the process: hand out NUL-terminated copies that stay put
    static mut POOL: Vec<(usize, Box<[u8]>)> = Vec::new();
    let Some(s) = s else { return core::ptr::null() };
    unsafe {
        let key = s.as_ptr() as usize;
        if let Some(x) = POOL.iter().find(|x| x.0 == key) {
            return x.1.as_ptr() as *const _;
        }
        let mut b = s.as_bytes().to_vec();
        b.push(0);
        let b = b.into_boxed_slice();
        let p = b.as_ptr();
        POOL.push((key, b));
        p as *const _
    }
}
pub fn StringPtr(fk: i32, c: i32, which: i32) -> *const core::ffi::c_char { interned(String_(fk, c, which)) }

/// gw_SceneLaunch_CKindToFKind.
pub fn ck_to_fk(ck: i32) -> i32 {
    const CK_TO_FK: [i8; 0x21] = [
        2, 3, 1, 24, 4, 5, 6, 17, 0, 18, 16, 8, 9, 12, 10, 15, 13, 14, 19, 7, 22, 20, 21, 26, 23, 25, 27, 29, 30, 31, 28, 32, 10,
    ];
    if (0x22..0x22 + 94).contains(&ck) {
        return 0x21 + (ck - 0x22);
    }
    if (0..0x21).contains(&ck) { CK_TO_FK[ck as usize] as i32 } else { -1 }
}
fn sk_fk(ck: i32) -> i32 {
    if ck >= 0 { ck_to_fk(ck) } else { -1 }
}

/// gw_Skins_CostumeCountCK: the count with skins, 0 when the fighter has none (the caller keeps its answer).
pub fn CostumeCountCK(ck: i32) -> i32 {
    let fk = sk_fk(ck);
    match live() {
        Some(r) if fk >= 0 && r.added_of(fk) > 0 => r.total(fk),
        _ => 0,
    }
}
pub fn TeamCostumeCK(ck: i32, team: i32) -> i32 {
    let fk = sk_fk(ck);
    match live() {
        Some(r) if fk >= 0 => r.team(fk, team),
        _ => -1,
    }
}
/// gw_Skins_NameCK: a skin costume's own name.
pub fn NameCK(ck: i32, costume: i32) -> Option<&'static str> {
    let fk = sk_fk(ck);
    if fk < 0 {
        return None;
    }
    live()?.row(fk, costume).map(|r| r.name.as_str())
}
/// One skin row of a fighter, for the looks lists.
#[derive(Clone, Debug, PartialEq)]
pub struct SkinRow {
    /// The absolute costume index (the door's costume when worn).
    pub costume: u8,
    pub name: String,
    /// The skeleton verdict (and its rule clamp, skin_share.rs): may leave this machine.
    pub shareable: bool,
    /// The retail colour it stands in for.
    pub like: i32,
    pub source: Option<SkinSource>,
}

/// The skin rows of `ck` in cycle order: the looks list's installed ones. Empty without skins for that fighter.
pub fn SkinRowsCK(ck: i32) -> Vec<SkinRow> {
    let fk = sk_fk(ck);
    let Some(r) = live().filter(|_| fk >= 0) else { return Vec::new() };
    (0..r.total(fk))
        .filter_map(|i| r.row(fk, i).map(|c| SkinRow { costume: i.clamp(0, 255) as u8, name: c.name.clone(), shareable: c.shareable && c.source.is_some(), like: c.like, source: c.source }))
        .collect()
}
pub fn ToWireCK(ck: i32, color: i32) -> i32 {
    let fk = sk_fk(ck);
    let Some(r) = reg() else { return color };
    if fk >= 0 { r.to_wire(fk, color) } else { color }
}
pub fn FromWireCK(ck: i32, wire: i32) -> i32 {
    let fk = sk_fk(ck);
    if fk < 0 || reg().is_none() {
        return if (0..SK_CAP).contains(&wire) { wire } else { 0 };
    }
    reg().unwrap().from_wire(fk, wire)
}
pub fn Like(fk: i32, c: i32) -> i32 { reg().map_or(-1, |r| r.like(fk, c)) }
/// Set a costume's skeleton verdict (skin_share.rs; tests). Its partner row follows.
pub fn set_shareable(fk: i32, idx: i32, ok: bool) {
    if let Some(r) = unsafe { REG.as_mut() } {
        r.set_shareable(fk, idx, ok);
    }
}
/// Whether costume `idx` is a sourced skin whose skeleton equals its `like` colour's (it may leave this machine).
pub fn Shareable(fk: i32, idx: i32) -> bool {
    live().and_then(|r| r.row(fk, idx)).is_some_and(|r| r.shareable && r.source.is_some())
}
/// Whether this install has the skin `src` as one unit: a sourced row with the same SHA-256 and the same partner
/// (file id and hash), on any fighter, and its skeleton verdict shareable.
pub fn installed_unit(src: &SkinSource) -> bool {
    live().is_some_and(|r| r.c.iter().any(|c| c.shareable && c.source.is_some_and(|s| s.sha256 == src.sha256 && s.partner == src.partner)))
}

/// The retail colour costume `color` of character `ck` stands in for: a skin row's `like` colour, else `color` itself.
/// What the .slp Game Start records (slp_export::game_info), so other readers never see a skin index.
pub fn RetailColorCK(ck: i32, color: i32) -> i32 {
    let fk = sk_fk(ck);
    match live() {
        Some(r) if fk >= 0 && r.row(fk, color).is_some() => r.like(fk, color),
        _ => color,
    }
}
/// The identity of the skin costume `color` of `ck` shows, when it may leave this machine: never a local skin's.
pub fn ShownSourceCK(ck: i32, color: i32) -> Option<SkinSource> {
    OwnSourceCK(ck, color).filter(|s| !s.is_local())
}
/// The identity of the skin costume `color` of `ck` shows, when this machine may show it online (sourced, and its
/// skeleton passed): local skins too.
pub fn OwnSourceCK(ck: i32, color: i32) -> Option<SkinSource> {
    let fk = sk_fk(ck);
    if fk < 0 {
        return None;
    }
    let r = live()?.row(fk, color)?;
    r.source.filter(|_| r.shareable)
}
/// A skin costume's identity (None: an original costume, or a local skin without `source`).
pub fn Source(fk: i32, idx: i32) -> Option<SkinSource> {
    live()?.row(fk, idx)?.source
}
/// The SHA-256 of a skin costume's file, also without a `source` (None: an original costume).
pub fn FileSha(fk: i32, idx: i32) -> Option<[u8; 32]> {
    live()?.row(fk, idx)?.sha256
}
/// The lowest costume index of `fk` whose source hash is `sha` (two Nucleus ids with identical bytes: the first).
pub fn FindBySha(fk: i32, sha: &[u8; 32]) -> Option<i32> {
    live()?.find_by_sha(fk, sha)
}
pub fn KirbyRow(fk: i32, c: i32) -> i32 { reg().map_or(-1, |r| r.kirby_row(fk, c)) }

/// gw_SceneLaunch_PlayerColor's wire step: a color of 255 or more in port `n`'s match setup is a peer's wire costume.
/// Then the per-port presentation override ([`set_port_override`]): a retail `color` becomes the override's skin row
/// when this install has that skin, its skeleton verdict is shareable, and its `like` colour is `color`.
pub fn scene_color(n: i32, ck: i32, color: i32) -> i32 {
    static mut SAID: [i32; 6] = [0; 6];
    unsafe { LAUNCHED = true };
    if (0..4).contains(&n) && (0..255).contains(&color) {
        if let Some(c) = override_color(n, ck, color) {
            return c;
        }
    }
    if color < 255 || !(0..6).contains(&n) {
        return color;
    }
    let c = if ck >= 0 { FromWireCK(ck, color) } else { 0 };
    unsafe {
        if SAID[n as usize] != color {
            SAID[n as usize] = color;
            eprintln!(
                "skins: p{} wire costume {:08x} -> costume {c} here{}",
                n + 1,
                color as u32,
                if c == 0 { " (the default: this install lacks that skin)" } else { "" }
            );
        }
    }
    c
}

// ---- the per-port presentation override (skins everywhere, Task 3) ----

/// Port 1..4's skin for the next scene launch (presentation only: it picks which costume row draws; the sim never
/// reads it). Set before the launch, read only by [`scene_color`].
static mut PORT_OVERRIDE: [Option<SkinSource>; 4] = [None; 4];
/// The last override line logged per port (port, costume, retail colour), so a launch logs once.
static mut OV_SAID: [Option<([u8; 32], i32, i32)>; 4] = [None; 4];

/// A scene was launched with costumes from this registry and has not ended ([`scene_ended`]): the indices are in use.
static mut LAUNCHED: bool = false;

/// The match scene is over (scenario::uninstall): the registry may be rebuilt again, and the presentation override,
/// which is for one launch's setup, is cleared so it can never reach a later match (an online one above all).
pub fn scene_ended() {
    unsafe {
        LAUNCHED = false;
    }
    set_port_override([None; 4]);
    crate::own_fx::clear_match();
    crate::props::clear_match();
    // a between-matches point for staged skins (kept quietly while a rollback game is still alive)
    let _ = drain_pending();
}

/// The per-port presentation override (index 0 = port 1). `set_port_override([None; 4])` clears it.
pub fn set_port_override(ov: [Option<SkinSource>; 4]) {
    unsafe {
        PORT_OVERRIDE = ov;
        OV_SAID = [None; 4];
    }
}
/// Port `n`'s (0-based) override.
pub fn PortOverride(n: i32) -> Option<SkinSource> {
    if (0..4).contains(&n) { unsafe { PORT_OVERRIDE[n as usize] } } else { None }
}

/// The override's row for port `n`, or None (the retail colour stands).
fn override_color(n: i32, ck: i32, color: i32) -> Option<i32> {
    let ov = PortOverride(n)?;
    let r = live()?;
    let fk = sk_fk(ck);
    let pick = r.override_pick_src(fk, &ov, color);
    unsafe {
        let key = (ov.sha256, *pick.as_ref().unwrap_or(&-1), color);
        if OV_SAID[n as usize] != Some(key) {
            OV_SAID[n as usize] = Some(key);
            match &pick {
                Ok(c) => eprintln!("skins: p{} override {} -> costume {c}", n + 1, ov.short()),
                Err(why) => eprintln!("skins: p{} stays retail: {why} ({})", n + 1, ov.short()),
            }
        }
    }
    pick.ok()
}

impl Reg {
    /// The row an override of hash `sha` takes on `fk` for retail colour `color`: the lowest index with that hash,
    /// when it is shareable and stands in for `color`.
    pub fn override_row(&self, fk: i32, sha: &[u8; 32], color: i32) -> Option<i32> {
        self.override_pick(fk, sha, color).ok()
    }
    /// [`Reg::override_row`], or why the port stays retail. A fighter with a partner (Popo / Nana, Zelda / Sheik) takes
    /// the skin only as one unit with its partner file: never a skinned Popo with a retail Nana.
    pub fn override_pick(&self, fk: i32, sha: &[u8; 32], color: i32) -> Result<i32, String> {
        self.pick(fk, sha, None, color)
    }
    /// [`Reg::override_pick`] for a whole identity: when `src` names a partner, the row must carry that same partner
    /// (file id and hash), not just some partner.
    pub fn override_pick_src(&self, fk: i32, src: &SkinSource, color: i32) -> Result<i32, String> {
        self.pick(fk, &src.sha256, src.partner, color)
    }
    fn pick(&self, fk: i32, sha: &[u8; 32], partner: Option<PartnerSource>, color: i32) -> Result<i32, String> {
        let idx = match partner {
            None => self.find_by_sha(fk, sha).ok_or("not installed")?,
            Some(p) => {
                let first = (Self::valid(fk) && self.first[fk as usize] >= 0).then(|| self.first[fk as usize]).ok_or("not installed")?;
                self.c[first as usize..]
                    .iter()
                    .take_while(|r| r.fk == fk)
                    .find(|r| r.source.is_some_and(|s| &s.sha256 == sha && s.partner == Some(p)))
                    .map(|r| r.index)
                    .ok_or(if self.find_by_sha(fk, sha).is_some() { "partner missing (this install has the skin with another partner file)" } else { "not installed" })?
            }
        };
        let row = self.row(fk, idx).ok_or("not installed")?;
        if !row.shareable {
            return Err("local only (its skeleton or partner did not pass)".into());
        }
        let like = self.like(fk, idx);
        if like != color {
            return Err(format!("colour mismatch (the skin stands in for colour {like}, the port has {color})"));
        }
        let main = if sk_is_partner_kind(fk) { if fk == 11 { 10 } else { 19 } } else { fk };
        if sk_partner_of(main) >= 0 {
            let partner = sk_partner_of(main);
            let pr = self.row(partner, idx);
            let ok = row.source.is_some_and(|s| s.partner.is_some()) && pr.is_some_and(|p| p.partner_row && !p.file.is_empty());
            if !ok {
                return Err("partner missing (no verified Nana / Sheik file with it)".into());
            }
        }
        Ok(idx)
    }
}

/// A skin mod added for this session (skin_store's install, a fetched peer skin); it joins the registry at the next
/// [`rebuild_between_matches`]. The same mod id twice is one mod. Game thread only; other threads queue
/// ([`queue_session_skin`]).
pub fn add_session_skin(m: SkinMod) {
    unsafe {
        if !MODS.iter().any(|x| x.id.eq_ignore_ascii_case(&m.id)) {
            MODS.push(m);
        }
    }
}

/// A skin mod read and checked, ready to join the registry: rows with their hashes, verdicts and art but no index yet.
struct Prepared {
    m: SkinMod,
    rows: Vec<Costume>,
    log: Vec<String>,
}

/// The targets of a skin that joins a running game: retail fighters only. Nucleus and converted skins have no other,
/// and the Geno and m-ex registries belong to the game thread.
struct RetailTargets;
impl Targets for RetailTargets {
    fn define_resolve(&self, _: &str) -> i32 {
        -1
    }
    fn define_base_kind(&self, _: i32) -> i32 {
        -1
    }
    fn define_costume_count_native(&self, _: i32) -> i32 {
        0
    }
    fn kind_for_file(&self, pl: &str) -> i32 {
        melee_script::geno::Registry::kind_for_file(pl, &melee_script::geno::NoEnv)
    }
}

/// Every read and check of one skin mod, on the calling thread.
fn prepare(m: SkinMod) -> Prepared {
    CHECKS.with(|k| {
        let mut r = Reg { checks: k.store(), guard: k.guard, ..Reg::default() };
        read_mod(&mut r, &m, &RetailTargets);
        r.end_checks(false);
        if let Some(j) = &k.judge {
            let mut sourced: Vec<&mut Costume> = r.c.iter_mut().filter(|c| c.source.is_some()).collect();
            let colours = |fk: i32| (0..26).find(|&ck| ck_to_fk(ck) == fk).and_then(melee_modes::tu::skins_view::retail_count).unwrap_or(0);
            let asked: Vec<ShareRow> = sourced.iter().filter_map(|c| c.share_row(colours(c.fk))).collect();
            if !asked.is_empty() {
                for (c, ok) in sourced.iter_mut().zip(j(&asked)) {
                    c.shareable = ok;
                }
            }
        }
        Prepared { m, rows: r.c, log: r.log }
    })
}

/// Skins staged by any thread (skin_store::Store::install), waiting for the game thread's next between-matches point.
/// A SysStatic (the block on the system heap, only its pointer in the image): a rollback load must not rewind a
/// worker-filled Vec into a double free (rbstatics).
static PENDING: crate::arena::SysStatic<Vec<Prepared>> = crate::arena::SysStatic::new(Vec::new);

/// Read and check a staged skin mod here, on the calling thread (any but the game's), and queue the result for the
/// registry: [`drain_pending`] joins it on the game thread between matches, with no file work.
pub fn queue_session_skin(m: SkinMod) {
    let p = prepare(m);
    PENDING.with(|q| q.push(p));
}
/// Read and check a skin mod that mounts at the next launch, so that the launch finds its verdicts in the caches. Any
/// thread but the game's.
pub fn check_ahead(m: SkinMod) {
    prepare(m);
}
/// Skins queued and not yet in the registry.
pub fn pending_skins() -> usize {
    PENDING.with(|q| q.len())
}

/// Every skin mod offered to the running game, taken or not.
static OFFERED: crate::arena::SysStatic<Vec<String>> = crate::arena::SysStatic::new(Vec::new);

/// What became of a skin mod: no row in the registry, a row, a row other players can see.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    Refused,
    Offline,
    Online,
}

/// The verdict on every skin mod mounted or offered since, by mod id. None: the registry is not built yet.
pub fn verdicts() -> Option<Vec<(String, Verdict)>> {
    if !built() && has_mods() {
        return None;
    }
    let (rows, mods) = unsafe { ((*core::ptr::addr_of!(REG)).as_ref().map_or(&[][..], |r| &r.c), &*core::ptr::addr_of!(MODS)) };
    let of = |id: &str| match rows.iter().find(|r| !r.partner_row && r.mod_id == id) {
        None => Verdict::Refused,
        Some(r) => if r.shareable { Verdict::Online } else { Verdict::Offline },
    };
    let offered = OFFERED.with(|v| v.clone());
    Some(mods.iter().map(|m| m.id.clone()).chain(offered).map(|id| { let v = of(&id); (id, v) }).collect())
}

/// Counts the times skins were offered to the running game (its rows and [`verdicts`] may have changed).
static LIVE_GEN: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
/// Files from live-mounted skin mods (`rel lowercase -> host path`) so `Disc::read` resolves them without rebooting.
static LIVE_FILES: crate::arena::SysStatic<Vec<(String, std::path::PathBuf)>> = crate::arena::SysStatic::new(Vec::new);

pub fn generation() -> u64 {
    LIVE_GEN.load(core::sync::atomic::Ordering::Relaxed)
}

/// Resolve a live-mounted skin payload file (`skins/<id>/skin.dat` or `partner.dat`) if staged during this run.
pub fn lookup_live_file(path: &str) -> Option<Vec<u8>> {
    let key = path.trim_start_matches(['/', '\\']).replace('\\', "/").to_ascii_lowercase();
    let host = LIVE_FILES.with(|v| v.iter().rev().find(|(k, _)| k == &key).map(|(_, p)| p.clone()))?;
    std::fs::read(host).ok()
}

/// The disc's own file for a skin file that cannot be read any more: its colour's costume.
pub fn stand_in(path: &str) -> Option<String> {
    let path = path.trim_start_matches(['/', '\\']);
    let reg = unsafe { (*core::ptr::addr_of!(REG)).as_ref()? };
    let row = reg.c.iter().find(|c| c.file.eq_ignore_ascii_case(path))?;
    costume_file(row.fk, reg.like(row.fk, row.index).max(0))
}

/// The file the game loads for a fighter's costume, the disc's or a skin's.
pub fn costume_file(fk: i32, c: i32) -> Option<String> {
    use melee_fighter::tu::ftdata::{ftData_803C2360, CostumeListsForeachCharacter};
    let (rows, count) = unsafe { (*(*core::ptr::addr_of!(ftData_803C2360)).get(fk as usize)?, CostumeListsForeachCharacter[fk as usize].numCostumes) };
    if rows.is_null() || !(0..count as i32).contains(&c) {
        return None;
    }
    let name = unsafe { (*rows.add(c as usize)).dat_filename };
    (!name.is_null()).then(|| unsafe { core::ffi::CStr::from_ptr(name) }.to_string_lossy().into_owned())
}

/// The game thread's between-matches point (scene end, the menus' per-frame pump). Before the engine has its costume
/// table (the CLI, replay and clip setup), queued skins join the mounted set and the registry is rebuilt. Once the
/// engine runs, queued skins that pass validation are appended after each fighter's existing rows so no costume index
/// moves (`drain_pending` returns the count added). Err = in a match or online rollback game; queue is kept.
pub fn drain_pending() -> Result<usize, &'static str> {
    if pending_skins() == 0 {
        return Ok(0);
    }
    between_matches()?;
    let taken = PENDING.with(std::mem::take);
    let n = taken.len();
    if engine_has_costumes() {
        let ids: Vec<String> = taken.iter().map(|p| p.m.id.clone()).collect();
        let added = append_pending_live(taken);
        OFFERED.with(|v| v.extend(ids));
        LIVE_GEN.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        return Ok(added);
    }
    for p in taken {
        add_session_skin(p.m);
    }
    rebuild_between_matches()?;
    Ok(n)
}

fn append_pending_live(taken: Vec<Prepared>) -> usize {
    unsafe {
        let mut added_mods = 0usize;
        let mut added_rows = 0usize;
        let mut changed_fks: Vec<(i32, i32, i32)> = Vec::new();
        crate::snap_host::host_heap(|| {
            let mut rows: Vec<Costume> = Vec::new();
            let mut new_mods: Vec<SkinMod> = Vec::new();
            for p in taken {
                if MODS.iter().chain(&new_mods).any(|x| x.id.eq_ignore_ascii_case(&p.m.id)) {
                    continue;
                }
                for l in &p.log {
                    eprintln!("{l}");
                }
                if !p.rows.is_empty() {
                    rows.extend(p.rows);
                    new_mods.push(p.m);
                }
            }
            if rows.is_empty() {
                return;
            }
            Ensure();
            let Some(reg) = REG.as_mut() else { return };
            let old_totals: [i32; SK_FK_MAX] = core::array::from_fn(|f| reg.total(f as i32));
            rows.sort_by(sk_cmp);
            let mut live_paths: Vec<(String, std::path::PathBuf)> = Vec::new();
            for s in rows {
                let fk = s.fk;
                let f = fk as usize;
                if fk < 0 || f >= SK_FK_MAX || sk_is_partner_kind(fk) {
                    continue;
                }
                if reg.base[f] <= 0 {
                    let b = costume_native_count(fk);
                    if b <= 0 {
                        continue;
                    }
                    reg.base[f] = b;
                }
                let idx = reg.base[f] + reg.added[f];
                if idx >= SK_CAP {
                    continue;
                }
                let mut r = s;
                r.index = idx;
                if !r.file.is_empty() {
                    live_paths.push((r.file.replace('\\', "/").to_ascii_lowercase(), r.payload.join(&r.file)));
                }
                if r.partner && !r.pfile.is_empty() {
                    live_paths.push((r.pfile.replace('\\', "/").to_ascii_lowercase(), r.payload.join(&r.pfile)));
                }
                reg.added[f] += 1;
                reg.c.push(r.clone());
                added_rows += 1;
                let partner = sk_partner_of(fk);
                if partner >= 0 {
                    if reg.base[partner as usize] <= 0 {
                        reg.base[partner as usize] = costume_native_count(partner);
                    }
                    if reg.base[partner as usize] == reg.base[f] {
                        let mut p = r;
                        p.fk = partner;
                        p.partner_row = true;
                        p.team = -1;
                        if p.partner {
                            p.file = p.pfile.clone();
                            p.joint = p.pjoint.clone();
                            p.matanim = p.pmat.clone();
                        } else {
                            p.file.clear();
                            p.joint.clear();
                            p.matanim.clear();
                        }
                        p.csp = None;
                        p.stock = None;
                        reg.added[partner as usize] += 1;
                        reg.c.push(p);
                    }
                }
            }
            if added_rows == 0 {
                return;
            }
            reg.c.sort_by(|a, b| a.fk.cmp(&b.fk).then(a.index.cmp(&b.index)));
            reg.first = [-1; SK_FK_MAX];
            for (i, row) in reg.c.iter().enumerate() {
                let f = row.fk as usize;
                if reg.first[f] < 0 {
                    reg.first[f] = i as i32;
                }
            }
            melee_runtime::tu::mex_data::SKINS = Some(melee_runtime::tu::mex_data::SkinRegistry {
                base: reg.base.to_vec(),
                rows: reg.c.iter().map(|c| melee_runtime::tu::mex_data::SkinRow { fk: c.fk, index: c.index, like: c.like, kirby_hat: c.kirby_hat }).collect(),
            });
            added_mods = new_mods.len();
            MODS.extend(new_mods);
            if !live_paths.is_empty() {
                LIVE_FILES.with(|v| v.extend(live_paths));
            }
            for f in 0..SK_FK_MAX {
                let new_t = reg.total(f as i32);
                if new_t > old_totals[f] {
                    changed_fks.push((f as i32, new_t, old_totals[f]));
                }
            }
        });
        if melee_fighter::tu::ftdata::ftData_MexInitDone() {
            for &(fk, new_total, _old_total) in &changed_fks {
                if fk >= 0 && (fk as usize) < melee_fighter::tu::ftdata::CostumeListsForeachCharacter.len()
                    && melee_fighter::tu::ftdata::CostumeListsForeachCharacter[fk as usize].numCostumes > 0
                {
                    melee_fighter::tu::ftdata::ftData_PcAppendSkins(fk, new_total);
                }
            }
        }
        if added_rows > 0 {
            eprintln!("skins: live-mounted {} skin(s) ({} mod(s)) across {} fighter(s)", added_rows, added_mods, changed_fks.len());
        }
        added_rows
    }
}

/// The engine installed its costume table (ftdata): from then on the registry's indices are in use.
fn engine_has_costumes() -> bool {
    unsafe { melee_fighter::tu::ftdata::CostumeListsForeachCharacter[0].numCostumes != 0 }
}
fn launched_or_loaded() -> bool {
    unsafe {
        if LAUNCHED {
            return true;
        }
        let head = melee_runtime::tu::gobj_native::HSD_GObjPLinkHead;
        let max = melee_runtime::tu::gobj_native::HSD_GObjLibInitData.p_link_max as usize;
        if head.is_null() || max < melee_types::HSD_GOBJ_PLINK_FIGHTER as usize {
            return false;
        }
        let mut g = *head.add(melee_types::HSD_GOBJ_PLINK_FIGHTER as usize);
        while !g.is_null() {
            if (*g).classifier == melee_types::HSD_GOBJ_CLASS_FIGHTER as u16 {
                return true;
            }
            g = (*g).next;
        }
        false
    }
}
fn rollback_live() -> bool {
    melee_hoststate::ROLLBACK_LIVE.load(core::sync::atomic::Ordering::SeqCst) > 0
}

/// No match is on and no rollback game is alive.
pub fn between_matches() -> Result<(), &'static str> {
    rebuild_guard(launched_or_loaded(), rollback_live())
}

/// No rollback game is alive.
pub fn no_session() -> Result<(), &'static str> {
    rebuild_guard(false, rollback_live())
}

fn rebuild_allowed() -> Result<(), &'static str> {
    between_matches()?;
    if engine_has_costumes() {
        return Err("needs a restart");
    }
    Ok(())
}

/// Rebuild the registry from the mounted and session skin mods. Refused while a fighter is loaded or a scene has
/// launched with a costume from it ("in match"), while a rollback game is alive (`melee_hoststate::ROLLBACK_LIVE`:
/// "online"; Melee Unlocked's `freeze_for_online_session`), and once the engine has built its costume descriptors from
/// the registry ("needs a restart": see [`drain_pending`]).
pub fn rebuild_between_matches() -> Result<(), &'static str> {
    rebuild_allowed()?;
    unsafe {
        REG = None;
        OV_SAID = [None; 4];
    }
    // eagerly, here between matches (a no-op before the engine has its costume table: the boot builds it then)
    Ensure();
    Ok(())
}
fn rebuild_guard(fighter_loaded: bool, rollback_live: bool) -> Result<(), &'static str> {
    if fighter_loaded {
        return Err("in match");
    }
    if rollback_live {
        return Err("online");
    }
    Ok(())
}

// ---- art ----

/// `sk_art_file`: a skin costume's own portrait (what 1) or stock icon (what 2).
fn art(ck: i32, what: i32, costume: i32) -> Option<&'static Art> {
    let fk = sk_fk(ck);
    if fk < 0 {
        return None;
    }
    let r = live()?.row(fk, costume)?;
    match what {
        1 => r.csp.as_ref(),
        2 => r.stock.as_ref(),
        _ => None,
    }
}
pub fn HasArtCK(ck: i32, what: i32, costume: i32) -> bool {
    art(ck, what, costume).is_some()
}
/// gw_Skins_ArtOpenCK: a gxtex handle for a skin costume's art, from the bytes kept with its row; -1 when it has none.
pub fn ArtOpenCK(ck: i32, what: i32, costume: i32) -> i32 {
    let Some(a) = art(ck, what, costume) else { return -1 };
    crate::geno_host::GxTex_OpenBlob(crate::snap_host::host_heap(|| a.1.clone()), &a.0)
}

// ---- the costume load ----

static CLASSICAL_CACHE: crate::arena::SysStatic<Vec<(String, Vec<bool>)>> = crate::arena::SysStatic::new(Vec::new);

fn vanilla_classical_bits(dat_file: &str, joint_name: &str) -> Option<Vec<bool>> {
    if dat_file.is_empty() || joint_name.is_empty() {
        return None;
    }
    let key = format!("{dat_file}\0{joint_name}");
    if let Some(hit) = CLASSICAL_CACHE.with(|c| c.iter().find(|(k, _)| k == &key).map(|(_, v)| v.clone())) {
        return Some(hit);
    }
    let raw = crate::snap_host::host_heap(|| {
        if !crate::host::Host::is_booted() {
            return None;
        }
        let d = &mut crate::host::Host::get().disc;
        if d.entry_for_path(dat_file) < 0 {
            return None;
        }
        d.read(&format!("/{dat_file}")).ok()
    })?;
    let be32 = |o: usize| raw.get(o..o + 4).map(|b| u32::from_be_bytes(b.try_into().unwrap()));
    let (file_sz, data_sz, nrel, nroot, nref) = (be32(0)? as usize, be32(4)? as usize, be32(8)? as usize, be32(12)? as usize, be32(16)? as usize);
    if file_sz != raw.len() || raw.len() < 0x20 || data_sz > raw.len() - 0x20 {
        return None;
    }
    let rel = 0x20 + data_sz;
    let roots_off = rel.checked_add(nrel.checked_mul(4)?)?;
    let strings_off = roots_off.checked_add(nroot.checked_add(nref)?.checked_mul(8)?)?;
    if strings_off > raw.len() {
        return None;
    }
    let body = &raw[0x20..rel];
    let mut relocs = std::collections::HashSet::with_capacity(nrel);
    for i in 0..nrel {
        relocs.insert(be32(rel + i * 4)?);
    }
    let mut root_off = None;
    for i in 0..nroot {
        let off = be32(roots_off + i * 8)?;
        let no = be32(roots_off + i * 8 + 4)? as usize;
        let s = raw.get(strings_off.checked_add(no)?..)?;
        let end = s.iter().position(|&c| c == 0)?;
        if &s[..end] == joint_name.as_bytes() {
            root_off = Some(off);
            break;
        }
    }
    let root = root_off?;
    let mut bits = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut stack = vec![root];
    let bword = |o: u32| body.get(o as usize..o as usize + 4).map(|b| u32::from_be_bytes(b.try_into().unwrap()));
    while let Some(off) = stack.pop() {
        if !seen.insert(off) {
            continue;
        }
        let flags = bword(off + 4)?;
        bits.push(flags & melee_runtime::jobj::JOBJ_CLASSICAL_SCALE != 0);
        // Push next then child so child is popped first (DFS).
        if relocs.contains(&(off + 0xC)) {
            stack.push(bword(off + 0xC)?);
        }
        if relocs.contains(&(off + 0x8)) {
            stack.push(bword(off + 0x8)?);
        }
    }
    CLASSICAL_CACHE.with(|c| c.push((key, bits.clone())));
    Some(bits)
}

/// Restores vanilla's `JOBJ_CLASSICAL_SCALE` (`0x8`) bits onto a loaded skin's `*_Share_joint` tree so
/// HSDraw-exported skins match the retail skeleton's scaling behavior bit-for-bit.
fn sync_classical_scale(root: *mut melee_types::HSD_Joint, dat_file: &str, joint_name: &str) {
    let Some(bits) = vanilla_classical_bits(dat_file, joint_name) else { return };
    let mut idx = 0usize;
    let mut stack = vec![root];
    while let Some(j) = stack.pop() {
        if j.is_null() || idx >= bits.len() {
            continue;
        }
        unsafe {
            if bits[idx] {
                (*j).flags |= melee_runtime::jobj::JOBJ_CLASSICAL_SCALE;
            } else {
                (*j).flags &= !melee_runtime::jobj::JOBJ_CLASSICAL_SCALE;
            }
            idx += 1;
            if !(*j).next.is_null() {
                stack.push((*j).next);
            }
            if !(*j).child.is_null() {
                stack.push((*j).child);
            }
        }
    }
}

/// The skin row a costume load is for (ftdata got `file` and `joint` from Skins_String): (fk, the retail colour it
/// stands in for). None: not a skin's file (a retail, m-ex or define costume).
fn row_for_load(file: &[u8], joint: &[u8]) -> Option<(i32, i32)> {
    let r = reg()?;
    let c = r.c.iter().find(|c| !c.file.is_empty() && c.file.as_bytes() == file && c.joint.as_bytes() == joint)?;
    Some((c.fk, r.like(c.fk, c.index)))
}

/// ftdata.c load_costume's `lbArchive_80017040(&t->x14_archive, file, t, joint, matanim?, matanim_name?, 0)`. Any
/// costume but a skin's loads exactly as melee_link::manual's hook does (the retail assert on a missing symbol). A skin
/// row's file is a mod's: its symbols were checked when the registry was built ([`Rd::archive_has`]), but the mounted
/// path can hold other bytes by now (another mod mounting the same path, the file changed on disk), and a mod must not
/// abort the game (lbarchive.c:87 "Cannot find symbol"). So its symbols are looked up without the assert: a missing
/// material animation leaves the costume without one (as a row that names none does), and a missing joint loads the
/// retail colour the skin stands in for in its place (the mod's archive freed). Costumes are presentation only (no
/// simulation state). A file that no longer parses still takes lbarchive.c:24's assert (the load parses first).
fn costume_load(
    out: *mut *mut melee_types::HSD_Archive,
    file: *mut core::ffi::c_char,
    joint: *mut melee_types::UnkCostumeStruct,
    jname: *mut core::ffi::c_char,
    matanim: *mut *mut melee_types::HSD_MatAnimJoint,
    mname: *mut core::ffi::c_char,
) {
    use core::ffi::{c_void, CStr};
    use core::ptr::null_mut;
    use melee_runtime::tu::lbarchive as lb;
    let v = |j: *mut c_void, jn: *mut core::ffi::c_char, m: *mut c_void, mn: *mut core::ffi::c_char| [j, jn as *mut c_void, m, mn as *mut c_void, null_mut()];
    let rest = v(joint as *mut c_void, jname, matanim as *mut c_void, mname);
    let txt = |p: *const core::ffi::c_char| if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() };
    let row = if file.is_null() || jname.is_null() || joint.is_null() {
        None
    } else {
        row_for_load(unsafe { CStr::from_ptr(file) }.to_bytes(), unsafe { CStr::from_ptr(jname) }.to_bytes())
    };
    let Some((fk, like)) = row else {
        unsafe { lb::lbArchive_80017040(out, file, &rest) };
        return;
    };
    let mut mine: *mut melee_types::HSD_Archive = null_mut();
    let preloaded = unsafe { lb::lbArchive_800171CC(&mut mine, file, &rest) };
    if !out.is_null() {
        unsafe { *out = mine };
    }
    if unsafe { !(*joint).joint.is_null() } {
        let strings = unsafe { melee_fighter::tu::ftdata::ftData_803C2360.get(fk as usize).copied().unwrap_or(null_mut()) };
        let like = like.max(0);
        if !strings.is_null() {
            let s = unsafe { &*strings.add(like as usize) };
            sync_classical_scale(unsafe { (*joint).joint }, &txt(s.dat_filename), &txt(s.joint_name));
        }
        if !matanim.is_null() && unsafe { (*matanim).is_null() } {
            eprintln!("skins: {}: no symbol {} - the costume is drawn without its material animation", txt(file), txt(mname));
        }
        return;
    }
    let strings = unsafe { melee_fighter::tu::ftdata::ftData_803C2360.get(fk as usize).copied().unwrap_or(null_mut()) };
    let like = like.max(0);
    assert!(!strings.is_null(), "skins: {}: no symbol {} and fighter kind {fk} has no retail costume to fall back to", txt(file), txt(jname));
    let s = unsafe { &*strings.add(like as usize) };
    eprintln!("skins: {}: no symbol {} - fighter kind {fk} draws its retail costume {like} in its place", txt(file), txt(jname));
    if !matanim.is_null() {
        unsafe { *matanim = null_mut() };
    }
    // nothing points into the mod's archive now (its joint is missing, its matanim dropped): free it, unless it is the
    // DVD cache's preloaded copy (lbArchive_80016EFC: the data and header blocks of a plain load, heap 0)
    if !mine.is_null() && !preloaded {
        unsafe { lb::lbArchive_80016EFC(mine) };
    }
    let (m, mn) = if !matanim.is_null() && !s.matanim_joint_name.is_null() { (matanim as *mut c_void, s.matanim_joint_name) } else { (null_mut(), null_mut()) };
    unsafe { lb::lbArchive_80017040(out, s.dat_filename, &v(joint as *mut c_void, s.joint_name, m, mn)) };
}

/// Point the game's skin callees at the registry (before seams_gen's "no skins" defaults).
pub fn install() {
    unsafe {
        use melee_fighter::tu::ftdata::ext as fd;
        // after melee_link::install (engine.rs): a skin's costume load never takes the missing-symbol assert
        fd::LBARCHIVE_80017040_COSTUME = Some(costume_load);
        fd::SKINS_ADDED = Some(Added);
        fd::SKINS_BASE = Some(Base);
        fd::SKINS_STRING = Some(StringPtr);
        use melee_modes::tu::gm_1601::ext::hook as gm;
        gm::Skins_CostumeCountCK = Some(CostumeCountCK);
        gm::Skins_TeamCostumeCK = Some(TeamCostumeCK);
        // the menus' and HUD's art rows, a skin's own portrait, its door plate (presentation only)
        use melee_modes::tu::skins_view as sv;
        sv::RETAIL_COLOR = Some(RetailColorCK);
        sv::ART_OPEN = Some(ArtOpenCK);
        sv::NAME = Some(NameCK);
        sv::ONLINE_SAFE = Some(|ck, c| OwnSourceCK(ck, c).is_some());
        sv::GENERATION = Some(generation);
        sv::FIGHTER = Some(ck_to_fk);
        melee_runtime::tu::mex_data::SKINS_ENSURE = Some(Ensure);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    //! pc/tests/skins_core_test.c (the core) and gw_skins_tests.inc test_skins_parse (the mod.json reader).
    use super::*;

    fn base_fn(fk: i32) -> i32 {
        match fk {
            0 | 1 | 7 | 10 | 11 | 19 => 5,
            4 => 6,
            40 => 7,
            41 => 1,
            _ => 0,
        }
    }
    fn name_fn(fk: i32) -> Option<String> {
        match fk {
            0 => Some("Mario".into()),
            1 => Some("Fox".into()),
            _ => None,
        }
    }
    fn mk(fk: i32, m: &str, entry: i32, order: i32) -> Costume {
        Costume {
            fk,
            mod_id: m.into(),
            entry,
            order,
            name: format!("{m}-{entry}"),
            file: format!("skins/{m}/{entry}.dat"),
            joint: format!("J{entry}"),
            team: -1,
            like: 0,
            kirby_hat: -1,
            id: sk_identity(m, entry, "1.0.0"),
            ..Default::default()
        }
    }
    fn logged(r: &Reg, s: &str) -> bool {
        r.log.iter().any(|l| l.contains(s))
    }
    fn fin(r: &mut Reg) {
        r.finalize(&base_fn, &name_fn);
    }

    #[test]
    fn order_and_indices() {
        let mut r = Reg::default();
        for s in [mk(0, "zeta", 0, 0), mk(0, "Alpha", 1, 0), mk(0, "alpha", 0, 0), mk(0, "mid", 0, -5), mk(1, "fox-one", 0, 0)] {
            assert_eq!(r.add(&s), 0);
        }
        fin(&mut r);
        assert_eq!((r.total(0), r.total(1), r.added_of(0)), (9, 6, 4));
        assert_eq!(r.row(0, 5).unwrap().mod_id, "mid");
        assert_eq!(r.row(0, 6).unwrap().mod_id, "Alpha");
        assert_eq!(r.row(0, 8).unwrap().mod_id, "zeta");
        assert!(r.row(0, 4).is_none() && r.row(0, 9).is_none());
        assert_eq!(r.total(2), 0);
        let mut b = Reg::default();
        for s in [mk(0, "zeta", 0, 0), mk(0, "alpha", 0, 0), mk(0, "Alpha", 1, 0), mk(0, "mid", 0, -5)] {
            b.add(&s);
        }
        fin(&mut b);
        assert_eq!((b.row(0, 6).unwrap().index, b.row(0, 6).unwrap().mod_id.as_str()), (6, "Alpha"));
    }

    #[test]
    fn cap() {
        let mut r = Reg::default();
        for i in 0..300 {
            r.add(&mk(0, &format!("s{i:03}"), 0, 0));
        }
        fin(&mut r);
        assert_eq!((r.total(0), r.added_of(0), r.refused), (255, 250, 50));
        assert_eq!(r.row(0, 254).unwrap().mod_id, "s249");
        assert!(logged(&r, "is at 255 costumes - refused s250"));
        assert_eq!(r.from_wire(0, r.to_wire(0, 254)), 254);
        assert_eq!(r.from_wire(0, SK_WIRE_TAG | (sk_identity("s250", 0, "1.0.0") as i32 & SK_WIRE_MASK)), 0);
    }

    #[test]
    fn team_like_kirby() {
        let mut r = Reg::default();
        let mut a = mk(0, "a", 0, 0);
        a.team = 0;
        a.like = 2;
        let mut b = mk(0, "b", 0, 0);
        b.team = 0;
        let mut c = mk(0, "c", 0, 0);
        c.team = 2;
        c.like = 99;
        for s in [a, b, c] {
            r.add(&s);
        }
        fin(&mut r);
        assert_eq!((r.team(0, 0), r.team(0, 2), r.team(0, 1)), (5, 7, -1));
        assert!(logged(&r, "team red is already costume 5"));
        assert_eq!((r.like(0, 5), r.like(0, 7), r.like(0, 3), r.kirby_row(0, 5)), (2, 0, -1, 2));
        let mut k = Reg::default();
        let mut s = mk(4, "kb", 0, 0);
        s.kirby_hat = 3;
        s.like = 1;
        k.add(&s);
        fin(&mut k);
        assert_eq!((k.kirby_row(4, 6), k.total(4)), (3, 7));
    }

    #[test]
    fn partner() {
        let mut r = Reg::default();
        let p = mk(10, "ic-a", 0, 0);
        let mut q = mk(10, "ic-b", 0, 0);
        q.partner = true;
        q.pfile = "skins/ic-b/nana.dat".into();
        q.pjoint = "NJ".into();
        for s in [p, q, mk(11, "nana-direct", 0, 0)] {
            r.add(&s);
        }
        fin(&mut r);
        assert_eq!((r.total(10), r.total(11)), (7, 7));
        let r5 = r.row(11, 5).unwrap();
        assert!(r5.partner_row && r5.file.is_empty());
        let r6 = r.row(11, 6).unwrap();
        assert!(r6.partner_row && r6.file == "skins/ic-b/nana.dat" && r6.joint == "NJ");
        assert!(logged(&r, "takes its main fighter's skins"));
        assert_eq!(r.from_wire(11, r.to_wire(10, 6)), 0);
    }

    #[test]
    fn wire() {
        let mut r = Reg::default();
        for s in [mk(0, "one", 0, 0), mk(0, "two", 0, 0), mk(40, "one", 0, 0), mk(41, "geno-skin", 0, 0)] {
            r.add(&s);
        }
        fin(&mut r);
        for i in 0..5 {
            assert_eq!((r.to_wire(0, i), r.from_wire(0, i)), (i, i));
        }
        let w = r.to_wire(0, 5);
        assert!(w & SK_WIRE_TAG != 0 && w > 0);
        assert_eq!((r.from_wire(0, w), r.from_wire(0, r.to_wire(0, 6))), (5, 6));
        assert!(r.from_wire(40, w) == 7 || r.from_wire(40, w) == 0);
        assert_eq!((r.from_wire(1, w), r.from_wire(0, 17), r.from_wire(0, 254), r.from_wire(0, -1)), (0, 0, 0, 0));
        assert_eq!((r.from_wire(0, SK_WIRE_TAG | 0x12345), r.from_wire(99, 3)), (0, 3));
        assert_eq!(r.from_wire(41, r.to_wire(41, 1)), 1);
        assert!((5..7).all(|i| r.to_wire(0, i) >= SK_WIRE_TAG));
    }

    #[test]
    fn refusals_and_stress() {
        let mut r = Reg::default();
        r.add(&mk(2, "nolist", 0, 0));
        assert_ne!(r.add(&mk(999, "x", 0, 0)), 0);
        fin(&mut r);
        assert!(r.total(2) == 0 && logged(&r, "has no costume list"));
        let mut s = Reg::default();
        for fk in 0..2 {
            for i in 0..250 {
                s.add(&mk(fk, &format!("k{fk}-{i:03}"), i % 3, 0));
            }
        }
        fin(&mut s);
        assert_eq!((s.added_of(0), s.added_of(1)), (250, 250));
        for i in 5..255 {
            assert_eq!(s.row(1, i).unwrap().index, i);
            assert_eq!(s.from_wire(1, s.to_wire(1, i)), i);
        }
    }

    struct T;
    impl Targets for T {
        fn define_resolve(&self, key: &str) -> i32 {
            if key == "t9" { 127 } else { -1 }
        }
        fn define_base_kind(&self, _: i32) -> i32 {
            0
        }
        fn define_costume_count_native(&self, _: i32) -> i32 {
            2
        }
        fn kind_for_file(&self, pl: &str) -> i32 {
            melee_script::geno::Registry::kind_for_file(pl, &melee_script::geno::NoEnv)
        }
    }

    /// gw_skins_tests.inc test_skins_parse.
    #[test]
    fn skins_parse() {
        let root = std::env::temp_dir().join(format!("gw_skins_test_{}", std::process::id()));
        std::fs::create_dir_all(root.join("skins/a")).unwrap();
        std::fs::write(root.join("skins/a/x.dat"), dat(&["J", "J1", "J2", "J3", "M1"], b"x")).unwrap();
        std::fs::write(root.join("skins/a/csp.gxtex"), "x").unwrap();
        let bad: &[(&str, &str)] = &[
            (r#"{"skin":{"format":1,"target":{"retail":"mario"},"costumes":[{"file":"skins/a/x.dat","joint":"J","bogus":1}]}}"#, "bogus"),
            (r#"{"skin":{"format":2,"target":{"retail":"mario"},"costumes":[{"file":"skins/a/x.dat","joint":"J"}]}}"#, "newer"),
            (r#"{"skin":{"format":1,"target":{"retail":"mario","mex":"PlWf.dat"},"costumes":[{"file":"skins/a/x.dat","joint":"J"}]}}"#, "exactly one"),
            (r#"{"skin":{"format":1,"target":{"retail":"nobody"},"costumes":[{"file":"skins/a/x.dat","joint":"J"}]}}"#, "not a retail fighter"),
            (r#"{"skin":{"format":1,"target":{"mex":"PlZz.dat"},"costumes":[{"file":"skins/a/x.dat","joint":"J"}]}}"#, "not installed"),
            (r#"{"skin":{"format":1,"target":{"geno":"nope"},"costumes":[{"file":"skins/a/x.dat","joint":"J"}]}}"#, "not installed"),
            (r#"{"skin":{"format":1,"target":{"retail":"mario"},"costumes":[{"file":"skins/a/missing.dat","joint":"J"}]}}"#, "not in the mod's files"),
            (r#"{"skin":{"format":1,"target":{"retail":"mario"},"costumes":[{"file":"../x.dat","joint":"J"}]}}"#, "plain relative path"),
            ("{\"skin\":{\"format\":1,\"target\":{\"retail\":\"mario\"},\"costumes\":[{\"name\":\"Caf\u{e9}\",\"file\":\"skins/a/x.dat\",\"joint\":\"J\"}]}}", "printable ASCII"),
            (r#"{"skin":{"format":1,"target":{"retail":"mario"},"costumes":[{"file":"skins/a/x.dat","joint":"J","team":"purple"}]}}"#, "team must be"),
            (r#"{"skin":{"format":1,"target":{"retail":"mario"},"costumes":[{"file":"skins/a/x.dat","joint":"J","kirby_hat":9}]}}"#, "kirby_hat"),
            (r#"{"skin":{"format":1,"target":{"retail":"mario"},"costumes":[]}}"#, "at least one"),
            (r#"{"skin":{"format":1,"target":{"retail":"mario"},"costumes":[{"file":"skins/a/x.dat"}]}}"#, "needs \"joint\""),
            (r#"{"skin":{"format":1,"target":{"retail":"mario"},"bogus":1,"costumes":[{"file":"skins/a/x.dat","joint":"J"}]}}"#, "key \"bogus\""),
            (r#"{"name":"no skin block"}"#, "needs a \"skin\" object"),
            ("{ not json", "not valid JSON"),
        ];
        for (i, (json, say)) in bad.iter().enumerate() {
            let mut r = Reg::default();
            let took = read_text(&mut r, "t-bad", &root, json.as_bytes(), &T);
            assert!(took == 0 && logged(&r, say), "refusal {i} ({say}): took {took}, log {:?}", r.log);
        }
        let mut r = Reg::default();
        let took = read_text(
            &mut r,
            "t-good",
            &root,
            br#"{"name":"Pack","version":"1.2.3","kind":"skin","skin":{"format":1,"target":{"retail":"mario"},"order":3,"costumes":[{"name":"Red One","file":"skins/a/x.dat","joint":"J1","matanim":"M1","team":"red","like":2,"csp":"skins/a/csp.gxtex","stock":"skins/a/gone.gxtex"},{"file":"skins/a/x.dat","joint":"J2"},{"name":"Blue","file":"skins/a/x.dat","joint":"J3","team":"blue"}]}}"#,
            &T,
        );
        assert_eq!(took, 3);
        r.finalize(&|fk| if fk == 0 { 5 } else { 0 }, &fighter_label);
        assert_eq!((r.total(0), r.added_of(0)), (8, 3));
        let (r5, r6, r7) = (r.row(0, 5).unwrap(), r.row(0, 6).unwrap(), r.row(0, 7).unwrap());
        assert_eq!((r5.name.as_str(), r6.name.as_str(), r7.name.as_str()), ("Red One", "Pack 2", "Blue"));
        assert!(r5.like == 2 && r5.matanim == "M1" && r5.csp.is_some() && r5.stock.is_none() && r5.order == 3);
        assert_eq!((r.team(0, 0), r.team(0, 1), r.team(0, 2)), (5, 7, -1));
        assert_eq!(r5.id, sk_identity("t-good", 0, "1.2.3"));
        assert!(logged(&r, "gone.gxtex"));
        // a mod for more than one fighter: each costume names its own, or has the mod's
        let mut r = Reg::default();
        let many = |all: &str| format!(r#"{{"skin":{{"format":1,{all}"costumes":[{{"target":{{"retail":"fox"}},"file":"skins/a/x.dat","joint":"J"}},{{"target":{{"retail":"nobody"}},"file":"skins/a/x.dat","joint":"J"}},{{"file":"skins/a/x.dat","joint":"J"}}]}}}}"#);
        assert_eq!(read_text(&mut r, "many", &root, many("").as_bytes(), &T), 1);
        assert!(logged(&r, "skin.target must be an object"), "{:?}", r.log);
        assert_eq!(read_text(&mut r, "many2", &root, many(r#""target":{"retail":"mario"},"#).as_bytes(), &T), 2);
        assert_eq!(r.c.iter().map(|c| c.fk).collect::<Vec<_>>(), [1, 1, 0]);
        // a skin on a define (target {"geno": key}): the define's FighterKind, after its own costumes
        let mut g = Reg::default();
        let took = read_text(&mut g, "g", &root, br#"{"skin":{"format":1,"target":{"geno":"t9"},"costumes":[{"name":"Gold","file":"skins/a/x.dat","joint":"J","csp":"skins/a/csp.gxtex"}]}}"#, &T);
        assert_eq!(took, 1);
        g.finalize(&|fk| if fk == 126 { 2 } else { 0 }, &fighter_label);
        assert_eq!((g.total(126), g.row(126, 2).unwrap().name.as_str()), (3, "Gold"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ck_to_fk_table() {
        assert_eq!((ck_to_fk(0), ck_to_fk(8), ck_to_fk(0x20), ck_to_fk(0x21), ck_to_fk(0x22), ck_to_fk(0x22 + 93), ck_to_fk(0x22 + 94)), (2, 0, 10, -1, 0x21, 0x21 + 93, -1));
    }

    // ---- the skin identity (skins everywhere, Task 1) ----

    /// A synthetic archive (no disc data) with one public root per name; `tag` makes the bytes (and the hash) its own.
    fn dat(names: &[&str], tag: &[u8]) -> Vec<u8> {
        let mut b = melee_runtime::dat::DatBuilder::new();
        let at = b.alloc(0x40, 4);
        for n in names {
            b.public(n, at);
        }
        let t = b.alloc(tag.len(), 1);
        b.data[t as usize..t as usize + tag.len()].copy_from_slice(tag);
        b.finish()
    }
    fn costume_a() -> Vec<u8> {
        dat(&["J"], b"synthetic costume A")
    }
    fn partner_n() -> Vec<u8> {
        dat(&["NJ"], b"synthetic partner")
    }
    fn src_dir(tag: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("gw_skins_src_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("s")).unwrap();
        std::fs::write(root.join("s/a.dat"), costume_a()).unwrap();
        std::fs::write(root.join("s/b.dat"), dat(&["J"], b"synthetic costume B")).unwrap();
        std::fs::write(root.join("s/n.dat"), partner_n()).unwrap();
        root
    }
    fn h(b: &[u8]) -> String {
        hex32(&melee_data::sysfiles::sha256(b))
    }
    fn sourced(file: &str, sha: &str, m: i64, f: i64, extra: &str) -> String {
        format!(
            r#"{{"skin":{{"format":1,"target":{{"retail":"mario"}},"costumes":[{{"file":"{file}","joint":"J"{extra},"source":{{"nucleus_mod":{m},"nucleus_file":{f},"sha256":"{sha}"}}}}]}}}}"#
        )
    }

    #[test]
    fn source_key_parses_and_hash_is_checked() {
        let root = src_dir("parse");
        let sha = h(&costume_a());
        let mut r = Reg::default();
        assert_eq!(read_text(&mut r, "nuc", &root, sourced("s/a.dat", &sha, 12816, 7271, "").as_bytes(), &T), 1);
        fin(&mut r);
        let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        let want = SkinSource { nucleus_mod: 12816, nucleus_file: 7271, sha256: SkinSource::parse_hex(&sha).unwrap(), partner: None };
        install_for_test(Some(r));
        assert_eq!(Source(0, 5), Some(want));
        assert_eq!(Source(0, 0), None);
        install_for_test(None);
        // one nibble flipped: refused, and the log names the key
        let mut bad = sha.clone().into_bytes();
        bad[10] = if bad[10] == b'0' { b'1' } else { b'0' };
        let mut r = Reg::default();
        assert_eq!(read_text(&mut r, "nuc", &root, sourced("s/a.dat", std::str::from_utf8(&bad).unwrap(), 12816, 7271, "").as_bytes(), &T), 0);
        assert_eq!(r.refused, 1);
        assert!(logged(&r, "sha256"), "{:?}", r.log);
        // malformed: not hex, a zero or a negative id
        for j in [sourced("s/a.dat", "xyz", 1, 2, ""), sourced("s/a.dat", &sha, 0, 2, ""), sourced("s/a.dat", &sha, 2, 0, ""), sourced("s/a.dat", &sha, 0, -1, "")] {
            let mut r = Reg::default();
            assert_eq!(read_text(&mut r, "nuc", &root, j.as_bytes(), &T), 0, "{j}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_local_source_reads_back() {
        let root = src_dir("local");
        let (sha, psha) = (h(&costume_a()), h(&partner_n()));
        let mut r = Reg::default();
        assert_eq!(read_text(&mut r, "l", &root, sourced("s/a.dat", &sha, 0, 0, "").as_bytes(), &T), 1, "{:?}", r.log);
        let with_partner = |file: i64| {
            sourced("s/a.dat", &sha, 0, 0, r#","partner":{"file":"s/n.dat","joint":"NJ"}"#).replace(r#""sha256":"#, &format!(r#""partner_file":{file},"partner_sha256":"{psha}","sha256":"#))
        };
        assert_eq!(read_text(&mut r, "lp", &root, with_partner(0).as_bytes(), &T), 1, "{:?}", r.log);
        let hash = |s: &str| SkinSource::parse_hex(s).unwrap();
        assert_eq!([r.c[0].source, r.c[1].source], [Some(SkinSource::local(hash(&sha), None)), Some(SkinSource::local(hash(&sha), Some(hash(&psha))))]);
        // a local skin with a Nucleus partner is neither
        assert_eq!(read_text(&mut r, "mixed", &root, with_partner(3).as_bytes(), &T), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn source_absent_is_a_local_row() {
        let root = src_dir("absent");
        let mut r = Reg::default();
        let j = r#"{"skin":{"format":1,"target":{"retail":"mario"},"costumes":[{"file":"s/a.dat","joint":"J"}]}}"#;
        assert_eq!(read_text(&mut r, "local", &root, j.as_bytes(), &T), 1);
        fin(&mut r);
        assert!(r.row(0, 5).is_some_and(|c| c.source.is_none() && !c.shareable));
        assert_eq!(r.find_by_sha(0, &[0; 32]), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn partner_hash_mismatch_refuses_row() {
        let root = src_dir("partner");
        let sha = h(&costume_a());
        let partner = |ph: &str| sourced("s/a.dat", &sha, 1, 2, "").replace(
            r#""sha256":"#,
            &format!(r#""partner_file":3,"partner_sha256":"{ph}","sha256":"#),
        ).replace(r#""joint":"J","source""#, r#""joint":"J","partner":{"file":"s/n.dat","joint":"NJ"},"source""#);
        let mut r = Reg::default();
        assert_eq!(read_text(&mut r, "ic", &root, partner(&h(&partner_n())).as_bytes(), &T), 1, "{:?}", r.log);
        assert_eq!(r.c[0].source.and_then(|s| s.partner).map(|p| (p.nucleus_file, hex32(&p.sha256))), Some((3, h(&partner_n()))));
        let mut r = Reg::default();
        assert_eq!(read_text(&mut r, "ic", &root, partner(&h(b"another partner")).as_bytes(), &T), 0);
        assert!(r.refused == 1 && logged(&r, "partner_sha256"), "{:?}", r.log);
        // a partner hash with no partner file
        let mut r = Reg::default();
        let j = sourced("s/a.dat", &sha, 1, 2, "").replace(r#""sha256":"#, &format!(r#""partner_file":3,"partner_sha256":"{}","sha256":"#, h(&partner_n())));
        assert_eq!(read_text(&mut r, "ic", &root, j.as_bytes(), &T), 0);
        // partner_file and partner_sha256 go together
        let mut r = Reg::default();
        let lone = partner(&h(&partner_n())).replace(r#""partner_file":3,"#, "");
        assert_eq!(read_text(&mut r, "ic", &root, lone.as_bytes(), &T), 0);
        assert!(logged(&r, "go together"), "{:?}", r.log);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn find_by_sha_picks_lowest_index() {
        let root = src_dir("find");
        // two Nucleus files with identical bytes stay two identities (MU docs/cosmetic-imports.md:296-317)
        let sha = h(&costume_a());
        let mut r = Reg::default();
        assert_eq!(read_text(&mut r, "a-first", &root, sourced("s/a.dat", &sha, 10, 100, "").as_bytes(), &T), 1);
        assert_eq!(read_text(&mut r, "b-second", &root, sourced("s/a.dat", &sha, 10, 101, "").as_bytes(), &T), 1);
        fin(&mut r);
        let hb = SkinSource::parse_hex(&sha).unwrap();
        assert_eq!(r.find_by_sha(0, &hb), Some(5));
        assert_eq!((r.row(0, 5).unwrap().source.unwrap().nucleus_file, r.row(0, 6).unwrap().source.unwrap().nucleus_file), (100, 101));
        assert_eq!(r.find_by_sha(1, &hb), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The per-file check cache (skin_checks.rs) through [`build_with`]: two skin mods over synthetic archives, one
    /// that loads and passes the render check, one with no archive at all.
    mod check_cache {
        use super::*;
        use crate::skin_checks::{CheckStore, CHECK_VERSION};

        struct Mods {
            root: std::path::PathBuf,
            mods: Vec<SkinMod>,
            cache: std::path::PathBuf,
        }
        fn mods(tag: &str) -> Mods {
            let root = src_dir(&format!("ck_{tag}"));
            std::fs::write(root.join("s/junk.dat"), b"not an archive at all, but long enough for a header").unwrap();
            let cos = |file: &str| format!(r#"{{"skin":{{"format":1,"target":{{"retail":"mario"}},"costumes":[{{"file":"{file}","joint":"J"}}]}}}}"#);
            let mut mods = Vec::new();
            for (id, file) in [("good", "s/b.dat"), ("junk", "s/junk.dat")] {
                let dir = root.join(id);
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(dir.join("mod.json"), cos(file)).unwrap();
                mods.push(SkinMod { id: id.into(), dir, payload: root.clone() });
            }
            let cache = root.join(".skins").join("checks.txt");
            Mods { root, mods, cache }
        }
        /// A render check that passes everything (its runs are counted in Reg::check_runs).
        fn guard() -> &'static RenderGuard {
            Box::leak(Box::new(Box::new(|_: i32, _: &std::path::Path, _: &str| (Ok::<usize, String>(0), true)) as RenderGuard))
        }
        fn boot(m: &Mods, version: &str, g: &'static RenderGuard) -> Reg {
            build_with(&m.mods, &base_fn, &T, CheckStore::load(&m.cache, version), Some(g))
        }
        fn taken(r: &Reg) -> i32 {
            r.added.iter().sum()
        }
        const V: &str = "share4-checks1";

        #[test]
        fn warm_boot_checks_nothing_again() {
            let m = mods("warm");
            let g = guard();
            let cold = boot(&m, V, g);
            // good: load + render check; junk: load (refused before the render check)
            assert_eq!((cold.check_runs, cold.check_hits, taken(&cold), cold.refused), (3, 0, 1, 1), "{:?}", cold.log);
            assert!(m.cache.exists());
            let warm = boot(&m, V, g);
            assert_eq!((warm.check_runs, warm.check_hits, taken(&warm), warm.refused), (0, 3, 1, 1), "{:?}", warm.log);
            assert!(logged(&warm, "file checks: 3 cached, 0 run, 0 files read"), "{:?}", warm.log);
            // a changed file is a new hash: checked again, the other rows stay cached
            std::fs::write(m.root.join("s/b.dat"), dat(&["J"], b"synthetic costume B, re-exported")).unwrap();
            let again = boot(&m, V, g);
            assert_eq!((again.check_runs, again.check_hits, taken(&again)), (2, 1, 1), "{:?}", again.log);
            // the old bytes' verdicts are dropped from the file, only this build's are kept (3, and the 2 files)
            assert!(std::fs::read_to_string(&m.cache).unwrap().ends_with("end 5\n"));
            let _ = std::fs::remove_dir_all(&m.root);
        }

        #[test]
        fn refused_stays_refused_warm() {
            let m = mods("refused");
            let g = guard();
            let cold = boot(&m, V, g);
            let warm = boot(&m, V, g);
            assert_eq!(warm.check_runs, 0);
            for r in [&cold, &warm] {
                assert_eq!(r.refused, 1);
                assert!(logged(r, "s/junk.dat is not an archive the game can load") && logged(r, "refused, the fighter keeps its retail costumes"), "{:?}", r.log);
                assert!(r.c.iter().all(|c| !c.payload.join(&c.file).ends_with("junk.dat")));
            }
            // a cached render-check refusal too
            let refuse: &'static RenderGuard = Box::leak(Box::new(Box::new(|_: i32, _: &std::path::Path, _: &str| (Err("a needed joint is past the skin's tree".to_string()), true)) as RenderGuard));
            let _ = std::fs::remove_file(&m.cache);
            let cold = boot(&m, V, refuse);
            let warm = boot(&m, V, g);
            assert_eq!((warm.check_runs, taken(&warm), warm.refused), (0, 0, 2), "{:?}", warm.log);
            assert!(logged(&cold, "refused by the render check: a needed joint") && logged(&warm, "refused by the render check: a needed joint"), "{:?}", warm.log);
            let _ = std::fs::remove_dir_all(&m.root);
        }

        #[test]
        fn stale_version_is_rechecked() {
            let m = mods("stale");
            let g = guard();
            boot(&m, V, g);
            let next = format!("share4-checks{}", CHECK_VERSION + 1);
            let r = boot(&m, &next, g);
            assert_eq!((r.check_runs, r.check_hits, taken(&r), r.refused), (3, 0, 1, 1), "{:?}", r.log);
            assert!(logged(&r, "cache file not used: version share4-checks1"), "{:?}", r.log);
            // rewritten under the new version: warm again
            let r = boot(&m, &next, g);
            assert_eq!((r.check_runs, r.check_hits), (0, 3));
            assert_eq!(crate::skin_checks::version(4), V.replace('1', &CHECK_VERSION.to_string()));
            let _ = std::fs::remove_dir_all(&m.root);
        }

        #[test]
        fn corrupt_cache_falls_back_to_a_full_check() {
            let m = mods("corrupt");
            let g = guard();
            boot(&m, V, g);
            let good = std::fs::read(&m.cache).unwrap();
            let damaged: [Vec<u8>; 4] = [good[..good.len() / 2].to_vec(), vec![0xFF, 0xFE, 0, 7, 9], b"melee-skin-checks 1\nversion share4-checks1\nnonsense\n".to_vec(), Vec::new()];
            for (i, bad) in damaged.iter().enumerate() {
                std::fs::write(&m.cache, bad).unwrap();
                let r = boot(&m, V, g);
                assert_eq!((r.check_runs, r.check_hits, taken(&r), r.refused), (3, 0, 1, 1), "case {i}: {:?}", r.log);
                assert!(logged(&r, "cache file not used"), "case {i}");
                // rewritten whole
                assert_eq!(std::fs::read(&m.cache).unwrap(), good, "case {i}");
            }
            // a cache path that cannot be read (a directory) is no refusal either, only every check run
            let _ = std::fs::remove_file(&m.cache);
            std::fs::create_dir_all(&m.cache).unwrap();
            let r = boot(&m, V, g);
            assert_eq!((r.check_runs, taken(&r), r.refused), (3, 1, 1), "{:?}", r.log);
            let _ = std::fs::remove_dir_all(&m.root);
        }
    }

    /// A mod.json naming a symbol its archive lacks (the Falcon skin that aborted the game in lbarchive.c:87), or a
    /// file that is no archive at all, is refused when the registry is built: the fighter keeps its retail costumes.
    #[test]
    fn missing_symbol_refuses_row() {
        let root = src_dir("symbols");
        std::fs::write(root.join("s/ca.dat"), dat(&["PlyCaptain5K_Share_joint"], b"falcon")).unwrap();
        std::fs::write(root.join("s/junk.dat"), b"not an archive at all, but long enough for a header").unwrap();
        // parses, names its joint, but asks the engine decode for a 0x7FFFFFFF-vertex array (over its allocation caps:
        // host_parse answers -1 and the load asserts at lbarchive.c:24)
        {
            let mut b = melee_runtime::dat::DatBuilder::new();
            let c = b.alloc(0x30, 4);
            let arr = b.alloc(0x40, 4);
            b.put_ptr(c, arr);
            b.put_u32(c + 4, 0x7FFF_FFFF);
            b.public("coll_data", c);
            let j = b.alloc(0x40, 4);
            b.public("PlyCaptain5K_Share_joint", j);
            std::fs::write(root.join("s/huge.dat"), b.finish()).unwrap();
        }
        std::fs::write(root.join("s/other.dat"), dat(&["PlyCaptain5K_Share_joint", "PlyCaptain5K_Share_shapeanim_joint"], b"")).unwrap();
        let cos = |file: &str, joint: &str, extra: &str| {
            format!(r#"{{"skin":{{"format":1,"target":{{"retail":"captain"}},"costumes":[{{"file":"{file}","joint":"{joint}"{extra}}}]}}}}"#)
        };
        let cases = [
            (cos("s/ca.dat", "PlyCaptain5K_Share_joint", r#","matanim":"PlyCaptain5K_Share_matanim_joint""#), "has no symbol \"PlyCaptain5K_Share_matanim_joint\" (its matanim)"),
            (cos("s/other.dat", "PlyCaptain5K_Share_joint", r#","matanim":"PlyCaptain5K_Share_shapeanim_joint""#), "for its matanim, which is something else"),
            (cos("s/other.dat", "PlyCaptain5K_Share_shapeanim_joint", ""), "for its joint, which is something else"),
            (cos("s/ca.dat", "PlyCaptain5KRe_Share_joint", ""), "has no symbol \"PlyCaptain5KRe_Share_joint\" (its joint)"),
            (cos("s/junk.dat", "PlyCaptain5K_Share_joint", ""), "is not an archive the game can load"),
            (cos("s/huge.dat", "PlyCaptain5K_Share_joint", ""), "is refused by the engine's archive decode"),
            (cos("s/a.dat", "J", r#","partner":{"file":"s/n.dat","joint":"NJ","matanim":"NM"}"#), "(its partner matanim)"),
            (cos("s/a.dat", "J", r#","partner":{"file":"s/junk.dat","joint":"NJ"}"#), "s/junk.dat is not an archive"),
        ];
        for (i, (j, say)) in cases.iter().enumerate() {
            let mut r = Reg::default();
            assert_eq!(read_text(&mut r, "ca-bad", &root, j.as_bytes(), &T), 0, "case {i}: {:?}", r.log);
            assert!(r.refused == 1 && logged(&r, say) && logged(&r, "refused, the fighter keeps its retail costumes"), "case {i}: {:?}", r.log);
        }
        // the same costume naming only what its archive has is taken
        let mut r = Reg::default();
        assert_eq!(read_text(&mut r, "ca-good", &root, cos("s/ca.dat", "PlyCaptain5K_Share_joint", "").as_bytes(), &T), 1, "{:?}", r.log);
        assert_eq!(r.refused, 0);
        let mut r = Reg::default();
        assert_eq!(read_text(&mut r, "ic", &root, cos("s/a.dat", "J", r#","partner":{"file":"s/n.dat","joint":"NJ"}"#).as_bytes(), &T), 1, "{:?}", r.log);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The costume load knows a skin's file by the row's (file, joint) pair, and nothing else as a skin's.
    #[test]
    fn row_for_load_finds_skin_rows_only() {
        let mut r = Reg::default();
        let mut c = Costume { fk: 2, mod_id: "m".into(), file: "skins/ca/main.dat".into(), joint: "PlyCaptain5K_Share_joint".into(), like: 3, ..Default::default() };
        r.add(&c);
        c.joint = "Other_joint".into();
        c.like = 99;
        r.add(&c);
        r.finalize(&|fk| if fk == 2 { 6 } else { 0 }, &fighter_label);
        let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        install_for_test(Some(r));
        assert_eq!(row_for_load(b"skins/ca/main.dat", b"PlyCaptain5K_Share_joint"), Some((2, 3)));
        assert_eq!(row_for_load(b"skins/ca/main.dat", b"Other_joint"), Some((2, 0)), "a like past the fighter's own costumes is colour 0");
        assert_eq!(row_for_load(b"PlCaNr.dat", b"PlyCaptain5K_Share_joint"), None);
        install_for_test(None);
    }

    #[test]
    fn short_form() {
        let mut sha = [0u8; 32];
        sha[..8].copy_from_slice(&[0x08, 0xf1, 0x96, 0x7e, 0x63, 0xc6, 0xce, 0x97]);
        let s = SkinSource { nucleus_mod: 1, nucleus_file: 2, sha256: sha, partner: None };
        assert_eq!(s.short(), "sk1-08f1967e63c6ce97");
        assert_eq!(SkinSource::parse_hex(&s.hex()), Some(sha));
        assert_eq!(SkinSource::parse_hex(&s.hex().to_uppercase()), Some(sha));
        assert_eq!(SkinSource::parse_hex("08f1"), None);
    }

    // ---- the per-port presentation override (Task 3) ----

    /// The tests that install a registry, or ask [`between_matches`], share the process statics.
    pub(crate) static GLOBAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn src(n: u8) -> SkinSource {
        SkinSource { nucleus_mod: 1, nucleus_file: n as i64, sha256: [n; 32], partner: None }
    }
    fn src_p(n: u8) -> SkinSource {
        SkinSource { partner: Some(PartnerSource { nucleus_file: 100 + n as i64, sha256: [n ^ 0xFF; 32] }), ..src(n) }
    }
    /// Fox (fk 1, base 5) with one sourced skin per (hash, like); Ice Climbers (fk 10) with a partner.
    fn fox_reg(rows: &[(u8, i32, bool)]) -> Reg {
        let mut r = Reg::default();
        for (i, &(h, like, share)) in rows.iter().enumerate() {
            let mut c = mk(1, &format!("nuc{i}"), 0, 0);
            c.like = like;
            c.source = Some(src(h));
            c.shareable = share;
            r.add(&c);
        }
        let mut ic = mk(10, "ic", 0, 0);
        ic.source = Some(src_p(9));
        ic.shareable = true;
        ic.partner = true;
        ic.pfile = "n.dat".into();
        ic.pjoint = "NJ".into();
        r.add(&ic);
        fin(&mut r);
        r
    }
    const CK_FOX: i32 = 2;
    const CK_POPO: i32 = 14;

    #[test]
    fn override_maps_retail_colour_to_row() {
        let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        install_for_test(Some(fox_reg(&[(1, 0, true)])));
        set_port_override([None, Some(src(1)), None, None]);
        assert_eq!(scene_color(1, CK_FOX, 0), 5);
        // a `like` mismatch keeps the retail colour
        assert_eq!(scene_color(1, CK_FOX, 2), 2);
        // ports without an override, and another fighter, are untouched
        assert_eq!((scene_color(0, CK_FOX, 0), scene_color(1, 0, 0)), (0, 0));
        // an override for a skin this install lacks
        set_port_override([None, Some(src(7)), None, None]);
        assert_eq!(scene_color(1, CK_FOX, 0), 0);
        // the partner: Popo's skin row and Nana's partner row share the index
        set_port_override([Some(src(9)), None, None, None]);
        assert_eq!((scene_color(0, CK_POPO, 0), live().unwrap().override_row(11, &[9; 32], 0)), (5, Some(5)));
        assert!(Shareable(11, 5) && live().unwrap().row(11, 5).unwrap().partner_row);
        set_port_override([None; 4]);
        assert_eq!((PortOverride(0), scene_color(1, CK_FOX, 0)), (None, 0));
        install_for_test(None);
    }

    #[test]
    fn override_ignored_when_not_shareable() {
        let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        install_for_test(Some(fox_reg(&[(1, 0, false)])));
        set_port_override([Some(src(1)), None, None, None]);
        assert_eq!(scene_color(0, CK_FOX, 0), 0);
        assert!(!Shareable(1, 5));
        set_shareable(1, 5, true);
        assert!(Shareable(1, 5));
        assert_eq!(scene_color(0, CK_FOX, 0), 5);
        // a shareable verdict on a row without a source is still not shareable
        let mut r = Reg::default();
        let mut c = mk(1, "local", 0, 0);
        c.shareable = true;
        r.add(&c);
        fin(&mut r);
        install_for_test(Some(r));
        assert!(!Shareable(1, 5));
        set_port_override([None; 4]);
        install_for_test(None);
    }

    #[test]
    fn partner_all_or_nothing() {
        let ic = |source: SkinSource, pfile: bool, share: bool| {
            let mut c = mk(10, "ic", 0, 0);
            c.source = Some(source);
            c.shareable = share;
            if pfile {
                c.partner = true;
                c.pfile = "n.dat".into();
                c.pjoint = "NJ".into();
            }
            c
        };
        let one = |c: Costume, base: &dyn Fn(i32) -> i32| {
            let mut r = Reg::default();
            r.add(&c);
            r.finalize(base, &name_fn);
            r
        };
        let both5 = |fk: i32| if fk == 10 || fk == 11 { 5 } else { 0 };
        // the whole unit: Popo and Nana both take the skin
        let r = one(ic(src_p(9), true, true), &both5);
        assert_eq!((r.override_pick(10, &[9; 32], 0), r.override_pick(11, &[9; 32], 0)), (Ok(5), Ok(5)));
        // no partner named: never a skinned Popo with a retail Nana
        let r = one(ic(src(9), false, true), &both5);
        assert!(r.override_pick(10, &[9; 32], 0).unwrap_err().contains("partner missing"));
        assert!(r.override_pick(11, &[9; 32], 0).unwrap_err().contains("partner missing"));
        // a partner named but no partner row (Nana's costume count differs: she keeps her default)
        let r = one(ic(src_p(9), true, true), &|fk| if fk == 10 { 5 } else if fk == 11 { 4 } else { 0 });
        assert!(r.override_pick(10, &[9; 32], 0).unwrap_err().contains("partner missing"));
        // not shareable (the skeleton judge failed the main or the partner file)
        let r = one(ic(src_p(9), true, false), &both5);
        assert!(r.override_pick(10, &[9; 32], 0).unwrap_err().contains("local only"));
        // a colour the skin does not stand in for, and a skin this install lacks
        let r = one(ic(src_p(9), true, true), &both5);
        assert!(r.override_pick(10, &[9; 32], 2).unwrap_err().contains("colour mismatch"));
        assert_eq!(r.override_pick(10, &[7; 32], 0), Err("not installed".to_string()));
        // the identity's own partner: the same main file with another partner file is not that skin
        let r = one(ic(src_p(9), true, true), &both5);
        let mut other = src_p(9);
        other.partner = Some(PartnerSource { nucleus_file: 999, sha256: [1; 32] });
        assert!(r.override_pick_src(10, &other, 0).unwrap_err().contains("another partner"));
        assert_eq!(r.override_pick_src(10, &src_p(9), 0), Ok(5));
        // a fighter without a partner needs none
        let mut fox = mk(1, "fox", 0, 0);
        fox.source = Some(src(1));
        fox.shareable = true;
        let r = one(fox, &|fk| if fk == 1 { 5 } else { 0 });
        assert_eq!(r.override_pick(1, &[1; 32], 0), Ok(5));
    }

    #[test]
    fn staged_skins_wait_for_the_game_thread() {
        let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        let n = unsafe { MODS.len() };
        let m = |id: &str| SkinMod { id: id.into(), dir: "x".into(), payload: "x/files".into() };
        // a worker stages; nothing joins the registry on that thread
        let a = m("skins-nucleus-aaa");
        std::thread::spawn(move || queue_session_skin(a)).join().unwrap();
        assert_eq!((pending_skins(), unsafe { MODS.len() }), (1, n));
        // in a match (a launched scene): kept for the next point
        scene_color(0, CK_FOX, 0);
        assert_eq!(drain_pending(), Err("in match"));
        assert_eq!(pending_skins(), 1);
        // the scene ends: a between-matches point; before the engine has its costume table it joins the registry
        scene_ended();
        assert_eq!((pending_skins(), unsafe { MODS.len() }), (0, n + 1));
        assert_eq!(drain_pending(), Ok(0));
        // once the costume descriptors exist the registry is never re-indexed: the skin waits for the next start
        let saved = unsafe { melee_fighter::tu::ftdata::CostumeListsForeachCharacter[0].numCostumes };
        unsafe { melee_fighter::tu::ftdata::CostumeListsForeachCharacter[0].numCostumes = 5 };
        queue_session_skin(m("skins-nucleus-bbb"));
        assert_eq!(drain_pending(), Ok(0));
        assert_eq!((pending_skins(), unsafe { MODS.len() }), (0, n + 1));
        assert_eq!(rebuild_between_matches(), Err("needs a restart"));
        unsafe {
            melee_fighter::tu::ftdata::CostumeListsForeachCharacter[0].numCostumes = saved;
            MODS.truncate(n);
        }
        install_for_test(None);
    }

    /// The engine once it has its costume table, with `reg` as the registry; everything is put back on drop.
    struct LiveEngine {
        root: std::path::PathBuf,
        mods: usize,
        num: u8,
        rows: *mut melee_types::Fighter_CostumeStrings,
        _g: std::sync::MutexGuard<'static, ()>,
    }
    impl LiveEngine {
        fn start(tag: &str, mut reg: Reg, base: &dyn Fn(i32) -> i32) -> LiveEngine {
            use melee_fighter::tu::ftdata::{ftData_803C2360, CostumeListsForeachCharacter};
            let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
            PENDING.with(|q| q.clear());
            scene_ended();
            reg.finalize(base, &name_fn);
            let e = unsafe { LiveEngine { root: src_dir(tag), mods: MODS.len(), num: CostumeListsForeachCharacter[0].numCostumes, rows: ftData_803C2360[0], _g } };
            unsafe {
                CostumeListsForeachCharacter[0].numCostumes = 5;
                // null rows pointer keeps ftData_PcAppendSkins a safe no-op for the unit test without a boot heap
                ftData_803C2360[0] = core::ptr::null_mut();
            }
            install_for_test(Some(reg));
            e
        }
        /// A skin mod of one costume, written to its own folder.
        fn skin(&self, id: &str, target: &str, dat: &[u8], source: Option<SkinSource>) -> SkinMod {
            let dir = self.root.join(id);
            let payload = dir.join("files");
            std::fs::create_dir_all(&payload).unwrap();
            std::fs::write(payload.join(format!("{id}.dat")), dat).unwrap();
            std::fs::write(payload.join("csp.gxtex"), gxtex()).unwrap();
            let src = source.map_or(String::new(), |s| format!(r#","source":{{"nucleus_mod":{},"nucleus_file":{},"sha256":"{}"}}"#, s.nucleus_mod, s.nucleus_file, s.hex()));
            let j = format!(r#"{{"skin":{{"format":1,"target":{{"retail":"{target}"}},"costumes":[{{"name":"{id}","file":"{id}.dat","joint":"J","like":1,"csp":"csp.gxtex"{src}}}]}}}}"#);
            std::fs::write(dir.join("mod.json"), j).unwrap();
            SkinMod { id: id.into(), dir, payload }
        }
    }
    impl Drop for LiveEngine {
        fn drop(&mut self) {
            PENDING.with(|q| q.clear());
            CHECKS.with(|k| *k = Checks::default());
            LIVE_FILES.with(|v| v.clear());
            unsafe {
                melee_fighter::tu::ftdata::CostumeListsForeachCharacter[0].numCostumes = self.num;
                melee_fighter::tu::ftdata::ftData_803C2360[0] = self.rows;
                MODS.truncate(self.mods);
            }
            scene_ended();
            install_for_test(None);
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
    /// A 4x4 RGB5A3 .gxtex.
    fn gxtex() -> Vec<u8> {
        let mut b: Vec<u8> = [0x4758_5458u32, 1, 5, 4, 4, u32::MAX, 0, 32, 0, 64, 0].iter().flat_map(|w| w.to_be_bytes()).collect();
        b.resize(64 + 32, 0);
        b
    }

    #[test]
    fn live_append_mounts_valid_skin_after_boot() {
        let e = LiveEngine::start("live", Reg::default(), &base_fn);
        let gen0 = generation();
        let m = e.skin("live1", "mario", &costume_a(), None);
        // queued twice: one mod
        queue_session_skin(m.clone());
        queue_session_skin(m);
        assert_eq!(drain_pending(), Ok(1));
        assert!(generation() > gen0);
        assert_eq!(Total(0), 6);
        assert_eq!(NameCK(8, 5), Some("live1"));
        assert_eq!(lookup_live_file("live1.dat"), Some(costume_a()));
    }

    #[test]
    fn a_prepared_skin_needs_no_file() {
        let e = LiveEngine::start("nofile", Reg::default(), &base_fn);
        CHECKS.with(|k| k.judge = Some(Box::new(|rows| rows.iter().map(|r| r.like == 1).collect())));
        let sha = melee_data::sysfiles::sha256(&costume_a());
        let m = e.skin("gone", "mario", &costume_a(), Some(SkinSource { nucleus_mod: 1, nucleus_file: 2, sha256: sha, partner: None }));
        let dir = m.dir.clone();
        std::thread::spawn(move || queue_session_skin(m)).join().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(drain_pending(), Ok(1));
        assert_eq!((NameCK(8, 5), RetailColorCK(8, 5), Shareable(0, 5), FindBySha(0, &sha)), (Some("gone"), 1, true, Some(5)));
        // its portrait too
        let t = ArtOpenCK(8, 1, 5);
        assert!(t >= 0 && !HasArtCK(8, 2, 5));
        assert_eq!((crate::geno_host::GxTex_Width(t), crate::geno_host::GxTex_ImageSize(t)), (4, 32));
        crate::geno_host::GxTex_Close(t);
    }

    #[test]
    fn joining_moves_no_index() {
        let mut two = Reg::default();
        for n in [1, 2] {
            // ordered after the one that joins, so a rebuild would move them
            two.add(&Costume { source: Some(src(n)), ..mk(1, &format!("z{n}"), 0, 9) });
        }
        let e = LiveEngine::start("index", two, &|fk| if fk == 1 { 4 } else { 0 });
        let new = SkinSource::local(melee_data::sysfiles::sha256(&costume_a()), None);
        queue_session_skin(e.skin("a", "fox", &costume_a(), Some(new)));
        assert_eq!(drain_pending(), Ok(1));
        assert_eq!([4, 5, 6, 7].map(|i| Source(1, i)), [Some(src(1)), Some(src(2)), Some(new), None]);
    }

    #[test]
    fn a_live_join_keeps_the_check_cache() {
        let e = LiveEngine::start("cache", Reg::default(), &base_fn);
        let cache = e.root.join("checks.txt");
        CHECKS.with(|k| k.cache = Some((cache.clone(), "v".into())));
        let three = ["1", "2", "3"].map(|n| e.skin(n, "mario", &dat(&["J"], n.as_bytes()), None));
        build(&three, &base_fn, &T);
        let fourth = e.skin("4", "mario", &dat(&["J"], b"4"), None);
        prepare(fourth.clone());
        assert!(std::fs::read_to_string(&cache).unwrap().ends_with("end 8\n"));
        let again = prepare(fourth);
        assert!(again.log.iter().any(|l| l.contains("1 cached, 0 run")), "{:?}", again.log);
    }

    #[test]
    fn a_local_skin_never_leaves() {
        let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        let mine = SkinSource::local([7; 32], None);
        let mut r = Reg::default();
        r.add(&Costume { source: Some(mine), shareable: true, ..mk(1, "l", 0, 0) });
        fin(&mut r);
        install_for_test(Some(r));
        assert_eq!((ShownSourceCK(CK_FOX, 5), OwnSourceCK(CK_FOX, 5)), (None, Some(mine)));
        install_for_test(None);
    }

    #[test]
    fn sourced_popo_without_partner_is_refused() {
        let root = src_dir("popo");
        let sha = h(&costume_a());
        let mut r = Reg::default();
        let j = sourced("s/a.dat", &sha, 1, 2, "").replace("\"mario\"", "\"popo\"");
        assert_eq!(read_text(&mut r, "p", &root, j.as_bytes(), &T), 0);
        assert!(r.refused == 1 && logged(&r, "no partner_file"), "{:?}", r.log);
        // a local Popo skin (no source) is still accepted, as before
        let mut r = Reg::default();
        let j = r#"{"skin":{"format":1,"target":{"retail":"popo"},"costumes":[{"file":"s/a.dat","joint":"J"}]}}"#;
        assert_eq!(read_text(&mut r, "p", &root, j.as_bytes(), &T), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn wire_colour_is_like_colour() {
        let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        // a Fox skin standing in for colour 2, at costume 5
        install_for_test(Some(fox_reg(&[(1, 2, true)])));
        assert_eq!((RetailColorCK(CK_FOX, 5), RetailColorCK(CK_FOX, 3), RetailColorCK(CK_FOX, 0)), (2, 3, 0));
        assert_eq!(ShownSourceCK(CK_FOX, 5), Some(src(1)));
        assert_eq!(ShownSourceCK(CK_FOX, 2), None);
        assert!(installed_unit(&src(1)) && !installed_unit(&src(7)));
        // a local-only row is announced nowhere
        install_for_test(Some(fox_reg(&[(1, 2, false)])));
        assert_eq!((RetailColorCK(CK_FOX, 5), ShownSourceCK(CK_FOX, 5)), (2, None));
        assert!(!installed_unit(&src(1)));
        install_for_test(None);
    }

    #[test]
    fn ditto_same_skin_shares_one_row() {
        let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        // two rows with the same hash (two Nucleus files): both ports resolve to the first
        install_for_test(Some(fox_reg(&[(1, 0, true), (1, 0, true)])));
        let before = Count();
        set_port_override([Some(src(1)), Some(src(1)), None, None]);
        assert_eq!((scene_color(0, CK_FOX, 0), scene_color(1, CK_FOX, 0)), (5, 5));
        assert_eq!(Count(), before);
        assert_eq!(Total(1), 7);
        scene_ended();
        install_for_test(None);
    }

    #[test]
    fn rebuild_refused_in_match_and_online() {
        assert_eq!(rebuild_guard(true, false), Err("in match"));
        assert_eq!(rebuild_guard(false, true), Err("online"));
        assert_eq!(rebuild_guard(true, true), Err("in match"));
        assert_eq!(rebuild_guard(false, false), Ok(()));
        let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        // no fighter and no snapshot base in a unit test: allowed, and the registry is dropped for a rebuild
        install_for_test(Some(fox_reg(&[(1, 0, true)])));
        let n = unsafe { MODS.len() };
        add_session_skin(SkinMod { id: "skins-nucleus-x".into(), dir: "x".into(), payload: "x/files".into() });
        add_session_skin(SkinMod { id: "SKINS-NUCLEUS-X".into(), dir: "x".into(), payload: "x/files".into() });
        assert_eq!(unsafe { MODS.len() }, n + 1);
        scene_color(0, CK_FOX, 0);
        assert_eq!(rebuild_between_matches(), Err("in match"));
        set_port_override([Some(src(1)), None, None, None]);
        scene_ended();
        assert_eq!(PortOverride(0), None);
        assert_eq!(rebuild_between_matches(), Ok(()));
        assert!(unsafe { REG.is_none() });
        unsafe { MODS.truncate(n) };
        install_for_test(None);
    }
}
