//! Envoy V3 screens in the Party pack look (envoy-v3-ui.md; menu/out_envoy/UI-SPEC.md). Band space: 640 x 480.

use crate::kit::*;
use crate::{Buf, VW};
use envoy_data::view::*;
use envoy_data::*;
use gd_ui_enc::*;

/// V2 families (RED, GREEN, BLUE, YELLOW, PURPLE, WHITE) -> the spec's eight badge families (fire, bolt, frost, wind,
/// tech, util, clay, rose).
/// Words by badge row (the baked rows: fire, bolt (unused), frost, wind, tech, util, stone, rose).
pub const FAM_WORD: [&str; 8] = ["Fire", "Spark", "Frost", "Sky", "Tempo", "Utility", "Guard", "Rose"];
/// The rules' family (F_RED 0, F_GREEN 1, F_BLUE 2, F_YELLOW 3, F_PURPLE 4, F_WHITE 5) -> badge row. One mapping
/// everywhere (sets are by family): RED Fire (tangerine flame), GREEN Tempo (orchid bullseye), BLUE Guard (clay
/// shield), YELLOW Sky (lime gust), PURPLE Frost (sky-blue snowflake), WHITE Utility (lilac-grey rings).
pub const FAM_BADGE: [usize; 6] = [0, 4, 6, 3, 2, 5];
/// The family's word for a pool index.
pub fn fam_word(id: usize) -> &'static str {
    FAM_WORD[FAM_BADGE.get(POOL[id].family as usize).copied().unwrap_or(5)]
}

/// The badge sprite for a pool index.
pub fn badge_of(id: usize) -> usize {
    let d = &POOL[id];
    let f = FAM_BADGE.get(d.family as usize).copied().unwrap_or(5);
    S_BADGE + f * 3 + (d.tier as usize).min(2)
}

/// The keystone emblem sprite for a pool index (by name; a generic one otherwise).
pub fn kem_of(id: usize) -> usize {
    match POOL[id].name {
        "Plague Bearer" => S_KEM,
        "Echo Oath" => S_KEM + 1,
        "Grand Finale" => S_KEM + 2,
        "Overclock" => S_KEM + 3,
        "Twin Soul" => S_KEM + 1,
        "Winter Oath" => S_KEM + 4,
        "Glass Core" => S_KEM + 5,
        _ => S_KEM + 2,
    }
}

/// A keystone pill (25 high, ink, emblem 21 + name 12.5 sunny).
pub fn kpill(e: &mut E, x: f32, y: f32, id: usize, deg: f32) {
    let name = POOL[id].name;
    let w = tw(name, d(13)) + 40.0;
    sticker(e, S_FACE_INK, x, y, w, 25.0, deg, WHITE, |e| {
        spr_c(e, kem_of(id), x + 14.0, y + 12.5, 21.0 / 34.0, WHITE);
        e.text_ex(x + 28.0, y + 5.0, d(13), SUNNY, ALIGN_LEFT, 0.0, name);
    });
}

/// Stocks sticker: label and the pool's dots in an ink capsule (UI-SPEC 3.10).
pub fn stocks(e: &mut E, x: f32, y: f32, w: f32, left: i32, total: i32, label: &str, deg: f32) {
    sticker(e, S_FACE_WHITE, x, y, w, 50.0, deg, WHITE, |e| {
        e.text_ex(x + 10.0, y + 6.0, bs(12), LILAC, ALIGN_LEFT, 0.0, label);
        let mut s = Buf::new();
        s.i(left.max(0)).s(" of ").i(total);
        e.text_ex(x + w - 10.0, y + 6.0, d(13), INK, ALIGN_RIGHT, 0.0, s.str());
        let n = total.clamp(1, 6);
        let cw = n as f32 * 16.0 + 6.0;
        // the capsule is one shape (it was a rect between two discs a little smaller than it: stepped ends)
        e.shape(SHAPE_BOX, x + 1.0, y + 25.0, cw + 18.0, 18.0, 9.0, 0.0, 0.0, INK, 0);
        for i in 0..n {
            let cx = x + 18.0 + i as f32 * 16.0;
            if heart(e, i < left, cx, y + 34.0, 16.0, WHITE) {
            } else if i < left {
                spr_c(e, S_DISC, cx, y + 34.0, 12.0 / 32.0, WHITE);
            } else {
                spr_c(e, S_DISC, cx, y + 34.0, 12.0 / 32.0, alpha(PALE, 0.35));
            }
        }
    });
}

/// A run strip's marks: `n` stops, `done` finished, the next one coral (UI-SPEC 3.10).
pub fn marks(e: &mut E, x: f32, y: f32, n: i32, done: i32, gap: f32, r: f32) {
    for i in 0..n {
        let cx = x + i as f32 * gap;
        let boss = i == n - 1;
        let sz = r * 2.0 / 32.0 * if boss { 1.25 } else { 1.0 };
        spr_c(e, S_DISC, cx, y, sz * 1.35, INK);
        let col = if i < done { INK } else if i == done { CORAL } else { WHITE };
        spr_c(e, S_DISC, cx, y, sz, col);
        if boss {
            spr_c(e, S_STAR_ON, cx, y, r / 7.0, WHITE);
        }
    }
}

/// A drive chip (badge + level pips) centred at (cx, cy), badge `size` px.
pub fn chip(e: &mut E, cx: f32, cy: f32, id: usize, lv: i32, size: f32) {
    spr_c(e, badge_of(id), cx, cy, size / 28.5, WHITE);
    for k in 0..3 {
        let px = cx - 7.0 + k as f32 * 7.0;
        let col = if (k as i32) < lv { INK } else { alpha(PALE, 0.6) };
        e.rect(px - 2.5, cy + size * 0.5 + 2.0, 5.0, 4.0, col);
    }
    if lv > MAX_LEVEL {
        // past level 3 (endless loops): the level as a number by the pips
        let mut s = Buf::new();
        s.s("+").i(lv - MAX_LEVEL);
        e.text_ex(cx + 13.0, cy + size * 0.5 - 3.0, bs(10), CORAL, ALIGN_LEFT, 0.0, s.str());
    }
}

/// What the camp, the menu and the map show of a run: the live view's or the saved record's.
pub struct Party {
    pub have: bool,
    pub players: usize,
    pub fight: i32,
    pub fights: i32,
    /// The loop (1 first; endless NG+ loops after a clear)
    pub lp: i32,
    pub pool: i32,
    pub pairs: [i32; 4],
    pub ids: [[i32; SLOTS]; 4],
    pub lvs: [[i32; SLOTS]; 4],
    pub keys: [[i32; KEYSTONES]; 2],
    pub shared: bool,
    /// Each player's item copies by id (the build the cards show off; envoy-items-design.md 11.11)
    pub items: [[u8; envoy_data::items::ITEM_IDS]; 2],
}

/// A fight kind's word (FK_*).
pub fn kind_word(k: i32) -> &'static str {
    match k {
        FK_PACK => "Pack",
        FK_ELITE => "Elite",
        FK_BOSS => "Boss",
        _ => "Duel",
    }
}

/// "Elite, then Boss": the session's fights from the next one on (view `V_SESS_KINDS`).
pub fn session_line(b: &mut Buf, kinds: i32) {
    let mut k = kinds;
    let mut first = true;
    while k & 15 != 0 {
        if !first {
            b.s(", then ");
        }
        b.s(kind_word((k & 15) - 1));
        first = false;
        k >>= 4;
    }
}

/// Sessions: the banner between fights of a session and over a fight's first seconds: "Fight 2 - Pack", then the
/// loop and the stocks left. `a`: opacity; `y`: its top.
pub fn session_banner(e: &mut E, v: &[i32; VW], a: f32, y: f32) {
    if a <= 0.0 {
        return;
    }
    let (x, w, h) = (mid() - 150.0, 300.0, 86.0);
    sticker(e, S_FACE_SUNNY, x, y, w, h, -1.0, alpha(WHITE, a), |e| {
        let mut t = Buf::new();
        t.s("Fight ").i(v[V_FIGHT] + 1).s(" - ").s(kind_word(v[V_FIGHT_KIND]));
        e.text_ex(x + w * 0.5, y + 10.0, d(28), alpha(INK, a), ALIGN_CENTER, 0.0, t.str());
        let mut s = Buf::new();
        if v[V_LOOP] > 1 {
            s.s("Loop ").i(v[V_LOOP]).s(" - ");
        }
        s.i(v[V_POOL]).s(if v[V_POOL] == 1 { " stock left" } else { " stocks left" });
        e.text_ex(x + w * 0.5, y + 50.0, bs(14), alpha(INK, a), ALIGN_CENTER, 0.0, s.str());
    });
}

/// "Loop 3 - Fight 2 of 5" (loop 1: "Fight 2 of 5"); `fight` 0-based.
pub fn loop_fight(b: &mut Buf, lp: i32, fight: i32, fights: i32) {
    if lp > 1 {
        b.s("Loop ").i(lp).s(" - ");
    }
    b.s("Fight ").i(fight + 1).s(" of ").i(fights);
}

pub fn party_from_record(r: &[i32]) -> Party {
    let mut p = Party { have: true, players: if r[R_COOP] != 0 { 2 } else { 1 }, fight: r[R_FIGHT], fights: 4, lp: rec_loop(r[R_LOOP]).max(1), pool: r[R_POOL], pairs: [-1; 4],
        ids: [[0; SLOTS]; 4], lvs: [[0; SLOTS]; 4], keys: [[0; KEYSTONES]; 2], shared: r[R_SHARED] != 0, items: [[0; envoy_data::items::ITEM_IDS]; 2] };
    for set in 0..4 {
        for k in 0..SLOTS {
            (p.ids[set][k], p.lvs[set][k]) = rec_drive(r[R_DRIVES + set * SLOTS + k], r[1]);
        }
    }
    for q in 0..2 {
        p.keys[q].copy_from_slice(&r[R_KEYS + q * KEYSTONES..R_KEYS + (q + 1) * KEYSTONES]);
    }
    p.pairs.copy_from_slice(&r[R_PAIRS..R_PAIRS + 4]);
    // version 9: R_DRIVES holds item copies, a byte per id (envoy_sim items::rec_put), not drives
    if r[1] >= 9 {
        p.ids = [[0; SLOTS]; 4];
        p.keys = [[0; KEYSTONES]; 2];
        for q in 0..2 {
            for id in 1..envoy_data::items::ITEM_IDS {
                let w = if id < 40 { R_DRIVES + q * 10 + id / 4 } else { R_KEYS + 1 + q * 2 + (id - 40) / 4 };
                p.items[q][id] = (r[w] as u32 >> (8 * (id % 4)) & 0xFF) as u8;
            }
        }
    }
    p
}

pub fn party_from_view(v: &[i32; VW]) -> Party {
    let pb = |p: usize| V_P0 + p * V_PW;
    let mut q = Party { have: true, players: v[V_HUMANS].clamp(1, 2) as usize, fight: v[V_FIGHT], fights: v[V_FIGHTS].max(1), lp: v[V_LOOP].max(1), pool: v[V_POOL],
        pairs: [-1; 4], ids: [[0; SLOTS]; 4], lvs: [[0; SLOTS]; 4], keys: [[0; KEYSTONES]; 2], shared: v[V_SHARED] != 0, items: [[0; envoy_data::items::ITEM_IDS]; 2] };
    for set in 0..4 {
        let b = pb(set / 2) + (set % 2) * SLOTS;
        q.ids[set].copy_from_slice(&v[b + P_DRIVES..b + P_DRIVES + SLOTS]);
        q.lvs[set].copy_from_slice(&v[b + P_LEVELS..b + P_LEVELS + SLOTS]);
    }
    for p in 0..2 {
        q.keys[p].copy_from_slice(&v[pb(p) + P_KEYS..pb(p) + P_KEYS + KEYSTONES]);
        q.pairs[p * 2] = v[pb(p) + P_MAIN];
        q.pairs[p * 2 + 1] = v[pb(p) + P_PARTNER];
        for id in 1..envoy_data::items::ITEM_IDS {
            q.items[p][id] = v[envoy_data::view::inv_word(p, id)].clamp(0, 255) as u8;
        }
    }
    q
}

/// A build row: each item held as a chip of its colour (x2 on a stack), left to right from (x, cy), at most `w` wide.
/// The camp cards, the run-end summary and the pause header all show a build with it.
pub fn build_row(e: &mut E, items: &[u8; envoy_data::items::ITEM_IDS], x: f32, cy: f32, w: f32, size: f32) -> usize {
    // the frames stand clear of each other (they overlapped at `size` + 4 a step)
    let step = item_step(size);
    let mut cx = x + step * 0.5;
    let mut n = 0;
    for it in envoy_data::items::ITEMS.iter() {
        let c = items[it.id as usize];
        if c == 0 {
            continue;
        }
        if cx > x + w - step * 0.5 {
            // no room left: a "+n" for the rest
            let more = envoy_data::items::ITEMS.iter().filter(|j| items[j.id as usize] > 0).count() - n;
            let mut s = Buf::new();
            s.s("+").i(more as i32);
            e.text_ex(cx - size * 0.4, cy - 6.0, bs(11), INK, ALIGN_LEFT, 0.0, s.str());
            break;
        }
        item_icon(e, it.id, cx, cy, size, 1.0);
        if c > 1 {
            count_chip(e, cx, cy, size * 4.0 / 3.0, c as i32);
        }
        cx += step;
        n += 1;
    }
    n
}

/// The held keystones of the party (pool indices), deduplicated, at most 3.
pub fn party_keys(p: &Party) -> ([usize; 3], usize) {
    let mut out = [0usize; 3];
    let mut n = 0;
    for q in 0..p.players {
        for &k in &p.keys[q] {
            if (1..=POOL_LEN as i32).contains(&k) && n < 3 && !out[..n].contains(&(k as usize - 1)) {
                out[n] = k as usize - 1;
                n += 1;
            }
        }
    }
    (out, n)
}
