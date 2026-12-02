//! 38-class character-aware input macros (`ACT_GROUPS_V2`) and `PolicyDriver` for `melee cf` and isolation checks.
//!
//! Zero statics, zero `thread_local!` (`rbstatics_lint.py`), and no C function names (`lint_logic.py`).

use crate::behavior_model::{
    self, BehaviorModel, BehaviorQuery, DecisionHistoryTracker, FighterInput, N_ACT,
};
use melee_engine::sim::SimFighter;
use melee_types::PADStatus;

pub const B_A: u16 = 0x0100;
pub const B_B: u16 = 0x0200;
pub const B_X: u16 = 0x0400;
pub const B_Y: u16 = 0x0800;
pub const B_Z: u16 = 0x0010;
pub const B_R: u16 = 0x0020;
pub const B_L: u16 = 0x0040;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Spacing {
    Neutral,
    In,
    Fadeback,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TechDir {
    InPlace,
    In,
    Away,
    MissedGetup,
}

#[inline]
pub fn dir_sign(x: f32) -> i8 {
    if x < 0.0 {
        -1
    } else {
        1
    }
}

#[inline]
pub fn is_shield_action(m: i32) -> bool {
    matches!(m, 178 | 179 | 181 | 182)
}

#[inline]
pub fn is_ledge_action(m: i32) -> bool {
    matches!(m, 252 | 253)
}

#[inline]
pub fn is_knockdown_action(m: i32) -> bool {
    matches!(m, 183..=185 | 191..=193)
}

#[inline]
pub fn is_tumble_or_knockdown(f: SimFighter) -> bool {
    is_knockdown_action(f.action) || f.action == 38 || (matches!(f.action, 75..=91) && f.airborne)
}

/// Player inputs can affect the fighter on this frame (includes shield/shine/ledge/tumble-pre-tech/knockdown).
pub fn actionable(f: SimFighter) -> bool {
    let m = f.action;
    if (0..=12).contains(&m) || m == 24 || f.hitlag > 0.0 || (matches!(m, 75..=91) && f.hitstun > 0.0) {
        return false;
    }
    if matches!(m, 75..=91 | 181 | 183..=198 | 205 | 239..=243) && !f.allow_interrupt {
        return false;
    }
    if m >= 341 && !f.allow_interrupt {
        // Keep Fox/Falco Shine cancelable wait/loop states actionable; treat other committed specials as non-actionable.
        let is_spacie_shine = (f.char_id == 1 || f.char_id == 22) && matches!(m, 360..=369);
        if !is_spacie_shine {
            return false;
        }
    }
    !(f.attacking && !f.allow_interrupt)
}

/// Check whether `ACT_GROUPS_V2` class `act` (`0..=37`) is legal/executable from `me`.
pub fn check_precondition(act: i32, me: SimFighter, raw_stage: i32) -> Result<(), &'static str> {
    if !(0..=37).contains(&act) {
        return Err("invalid action class id");
    }
    let on_ledge = is_ledge_action(me.action);
    let on_kd = is_knockdown_action(me.action);
    let in_shield = is_shield_action(me.action);
    let edge_x = behavior_model::stage_edge_x_of(raw_stage);
    let on_plat = !me.airborne && me.y > 5.0 && raw_stage != 32;
    let near_ground_tumble =
        on_kd || (me.action == 38 && me.x.abs() <= edge_x + 5.0 && me.y < 32.0) || (matches!(me.action, 75..=91) && me.airborne && me.y < 32.0);

    match act {
        0 => {
            if on_ledge || on_kd {
                Err("wait unavailable on ledge/knockdown")
            } else {
                Ok(())
            }
        }
        1 => {
            if me.airborne || on_ledge || on_kd {
                Err("ground movement requires grounded state")
            } else if me.action == 24 {
                Err("in jumpsquat")
            } else {
                Ok(())
            }
        }
        2 => {
            if on_ledge || on_kd {
                Err("jump requires grounded, shield, or midair jump")
            } else if me.airborne && me.jumps_left <= 0 {
                Err("no midair jumps remaining")
            } else {
                Ok(())
            }
        }
        3 => {
            if me.airborne || on_plat || on_ledge {
                Ok(())
            } else {
                Err("fall/plat-drop requires airborne, platform, or ledge")
            }
        }
        4 | 5 | 6 => {
            if me.airborne || on_ledge || on_kd {
                Err("shield/roll/spotdodge requires grounded state")
            } else if me.action == 24 {
                Err("in jumpsquat")
            } else {
                Ok(())
            }
        }
        7 => {
            if on_ledge || on_kd {
                Err("airdodge/wavedash unavailable on ledge/knockdown")
            } else {
                Ok(())
            }
        }
        8..=13 | 15 => {
            if me.airborne || in_shield || on_ledge || on_kd {
                Err("ground attack requires free grounded state")
            } else if me.action == 24 {
                Err("in jumpsquat")
            } else {
                Ok(())
            }
        }
        14 => {
            // Up-smash can be jump-canceled out of shield!
            if me.airborne || on_ledge || on_kd {
                Err("up-smash requires grounded or shield")
            } else {
                Ok(())
            }
        }
        16..=20 => {
            if on_ledge || on_kd {
                Err("aerial unavailable on ledge/knockdown")
            } else {
                Ok(())
            }
        }
        21 => {
            if me.airborne || on_ledge || on_kd {
                Err("grab requires grounded or shield")
            } else {
                Ok(())
            }
        }
        22..=25 => {
            if on_ledge || on_kd {
                Err("special unavailable on ledge/knockdown")
            } else if act == 25 && me.char_id == 9 && me.airborne {
                Err("Peach turnip requires grounded state")
            } else {
                Ok(())
            }
        }
        26 => Err("unmapped character special (special_other)"),
        27..=30 => {
            if on_ledge {
                Ok(())
            } else {
                Err("ledge option requires ledge hang")
            }
        }
        31..=33 => {
            if near_ground_tumble {
                Ok(())
            } else {
                Err("tech/getup requires knockdown or near-floor tumble")
            }
        }
        34 => {
            if on_ledge {
                Ok(())
            } else {
                Err("ledge hang requires ledge")
            }
        }
        35 => {
            if near_ground_tumble {
                Ok(())
            } else {
                Err("knockdown/getup requires knockdown or tumble")
            }
        }
        36 => Err("passive state (hitstun / tumble / helpless)"),
        _ => Err("passive/unmapped class (other)"),
    }
}

#[derive(Clone, Debug)]
pub struct ActionMacro {
    pub act: i32,
    pub char_id: i32,
    pub dir_opp: i8,
    pub dir_center: i8,
    pub edge_x: f32,
    pub raw_stage: i32,
    pub spacing: Spacing,
    pub tech_dir: TechDir,
    pub started_air: bool,
    pub started_shield: bool,
    pub started_ledge: bool,
    pub started_kd: bool,
    pub full_hop: bool,
    pub jumpsquat: u32,
    pub air_at: Option<u32>,
    pub ground_at: Option<u32>,
    pub apex_passed: bool,
    pub tech_sent: bool,
    pub getup_at: Option<u32>,
    pub max_dur: u32,
}

impl ActionMacro {
    pub fn new(
        act: i32,
        me: Option<SimFighter>,
        opp: Option<SimFighter>,
        raw_stage: i32,
        spacing: Spacing,
        tech_dir: TechDir,
    ) -> Self {
        let m = me.unwrap_or_default();
        let edge_x = behavior_model::stage_edge_x_of(raw_stage);
        let dir_opp = match (me, opp) {
            (Some(a), Some(b)) => dir_sign(b.x - a.x),
            (Some(a), None) => dir_sign(a.facing),
            _ => 1,
        };
        let dir_center = if m.x > 0.0 { -1 } else { 1 };
        let started_air = m.airborne;
        let started_shield = is_shield_action(m.action);
        let started_ledge = is_ledge_action(m.action);
        let started_kd = is_knockdown_action(m.action);
        let full_hop = opp.is_some_and(|o| o.y > m.y + 18.0) || m.x.abs() > edge_x;
        let js = if m.jumpsquat >= 2.0 && m.jumpsquat <= 10.0 {
            m.jumpsquat.round() as u32
        } else {
            4
        };
        let max_dur = match act {
            0 => 10,
            1 => 14,
            2 => 14,
            3 => 12,
            4 => 20,
            5 | 6 => 16,
            7 => 16,
            8 => 12,
            9 => 16,
            10..=15 => 16,
            16..=20 => 28,
            21 => 26,
            22..=25 => {
                if act == 24 {
                    44
                } else if act == 25 && (m.char_id == 1 || m.char_id == 22) {
                    18
                } else {
                    24
                }
            }
            27..=30 => 22,
            31..=33 | 35 => 28,
            34 => 14,
            _ => 10,
        };
        Self {
            act,
            char_id: m.char_id,
            dir_opp,
            dir_center,
            edge_x,
            raw_stage,
            spacing,
            tech_dir,
            started_air,
            started_shield,
            started_ledge,
            started_kd,
            full_hop,
            jumpsquat: js,
            air_at: if started_air { Some(0) } else { None },
            ground_at: if !started_air { Some(0) } else { None },
            apex_passed: false,
            tech_sent: false,
            getup_at: None,
            max_dur,
        }
    }

    /// Construct a macro already past the grounded jumpsquat phase (used for prefix sharing!).
    pub fn from_jump_split(
        act: i32,
        me_at_split: Option<SimFighter>,
        opp_at_split: Option<SimFighter>,
        raw_stage: i32,
        spacing: Spacing,
        split_rel: u32,
    ) -> Self {
        let mut mac = Self::new(act, me_at_split, opp_at_split, raw_stage, spacing, TechDir::InPlace);
        mac.started_air = false;
        mac.air_at = Some(split_rel);
        mac.ground_at = Some(0);
        mac
    }

    pub fn is_finished(&self, rel: u32, me: Option<SimFighter>) -> bool {
        if rel >= self.max_dur {
            return true;
        }
        if rel < 6 {
            return false;
        }
        if let Some(m) = me {
            if matches!(self.act, 16..=20) && self.air_at.is_some_and(|a| rel > a + 3) && !m.airborne && m.allow_interrupt {
                return true;
            }
            if matches!(self.act, 7) && self.air_at.is_some_and(|a| rel > a + 3) && !m.airborne && m.action == 14 {
                return true;
            }
        }
        false
    }

    pub fn pad(&mut self, rel: u32, me: Option<SimFighter>, opp: Option<SimFighter>) -> PADStatus {
        let mut p = PADStatus::zeroed();
        let m = me.unwrap_or_default();
        let air = m.airborne;
        let d = self.dir_opp as i32;
        let dc = self.dir_center as i32;
        let face = dir_sign(m.facing) as i32;
        let st = |v: i32| v.clamp(-127, 127) as i8;

        if air && self.air_at.is_none() && rel > 0 {
            self.air_at = Some(rel);
        }
        if !air && self.ground_at.is_none() {
            self.ground_at = Some(rel);
        }

        let offstage = m.x.abs() > self.edge_x || m.y < -5.0;
        let dir_to_ledge = if m.x > 0.0 {
            dir_sign(self.edge_x - m.x) as i32
        } else {
            dir_sign(-self.edge_x - m.x) as i32
        };

        // Helper: if started grounded/shield, press Y for 1f (or jumpsquat for full-hop), then run closure once airborne.
        let jump_then = |p: &mut PADStatus, f: &mut dyn FnMut(&mut PADStatus, u32)| {
            if self.started_air {
                f(p, rel);
            } else if let Some(a) = self.air_at {
                f(p, rel.saturating_sub(a));
            } else {
                let hold = if self.full_hop { self.jumpsquat } else { 1 };
                if rel < hold {
                    p.button |= B_Y;
                }
            }
        };

        match self.act {
            // 0: wait / crouch (crouch-cancel if grounded & opponent close and attacking)
            0 => {
                if !air && opp.is_some_and(|o| o.attacking && (o.x - m.x).abs() < 30.0) {
                    p.stickY = -100;
                }
            }
            // 1: ground_move (dash toward/away depending on spacing/threat)
            1 => {
                if rel < 14 {
                    let move_dir = if opp.is_some_and(|o| o.attacking && (o.x - m.x).abs() < 32.0) {
                        -d
                    } else {
                        d
                    };
                    p.stickX = st(move_dir * 127);
                }
            }
            // 2: jump (short-hop or full-hop + drift)
            2 => {
                let hold = if self.started_air || self.full_hop { self.jumpsquat.max(2) } else { 1 };
                if rel < hold {
                    p.button |= B_Y;
                } else if air {
                    p.stickX = st((if offstage { dir_to_ledge } else { -d }) * 90);
                }
            }
            // 3: fall / land / plat-drop / ledge-drop
            3 => {
                if self.started_ledge || is_ledge_action(m.action) {
                    if m.action == 253 {
                        // Ledge drop -> double jump back onto stage
                        if rel < 2 {
                            p.stickX = st(-dc * 100);
                        } else if rel < 4 {
                            p.button |= B_Y;
                            p.stickX = st(dc * 100);
                        } else if rel < 12 {
                            p.stickX = st(dc * 100);
                        }
                    }
                } else if !air && m.y > 5.0 && self.raw_stage != 32 {
                    // Platform drop / shield-drop
                    if rel < 4 {
                        p.stickY = -90;
                    }
                } else if rel < 4 {
                    p.stickY = -127;
                }
            }
            // 4: shield (slightly angled toward opponent)
            4 => {
                if rel < 20 {
                    p.button |= B_R;
                    p.triggerRight = 255;
                    p.stickX = st(d * 40);
                }
            }
            // 5: roll (toward center if cornered, else away from opponent)
            5 => {
                if rel < 5 {
                    p.button |= B_R;
                    p.triggerRight = 255;
                    if rel >= 1 {
                        let roll_dir = if m.x.abs() > 0.72 * self.edge_x { dc } else { -d };
                        p.stickX = st(roll_dir * 110);
                    }
                }
            }
            // 6: spotdodge
            6 => {
                if rel < 5 {
                    p.button |= B_R;
                    p.triggerRight = 255;
                    if rel >= 1 {
                        p.stickY = -110;
                    }
                }
            }
            // 7: airdodge / wavedash
            7 => {
                if self.started_air {
                    if rel < 2 {
                        p.button |= B_L;
                        p.triggerLeft = 255;
                        p.stickX = st((if offstage { dir_to_ledge } else { -d }) * 102);
                        p.stickY = if offstage { 60 } else { -48 };
                    }
                } else {
                    jump_then(&mut p, &mut |p, ar| {
                        if ar < 2 {
                            let wd_dir = if m.x.abs() > 0.78 * self.edge_x { dc } else { -d };
                            p.button |= B_L;
                            p.triggerLeft = 255;
                            p.stickX = st(wd_dir * 102);
                            p.stickY = -48;
                        }
                    });
                }
            }
            // 8: jab
            8 => {
                if rel < 2 {
                    p.button |= B_A;
                }
            }
            // 9: dash attack
            9 => {
                if rel < 5 {
                    p.stickX = st(d * 127);
                }
                if (2..=4).contains(&rel) {
                    p.button |= B_A;
                }
            }
            // 10, 11, 12: ftilt, utilt, dtilt
            10..=12 => {
                if rel < 5 {
                    match self.act {
                        10 => p.stickX = st(d * 64),
                        11 => p.stickY = 64,
                        _ => p.stickY = -64,
                    }
                    if (2..=4).contains(&rel) {
                        p.button |= B_A;
                    }
                }
            }
            // 13: fsmash
            13 => {
                if rel < 2 {
                    p.substickX = st(d * 127);
                }
            }
            // 14: usmash (JC out of shield if started in shield)
            14 => {
                if self.started_shield {
                    if rel == 0 {
                        p.button |= B_Y;
                    } else if (1..=3).contains(&rel) {
                        p.substickY = 127;
                    }
                } else if rel < 2 {
                    p.substickY = 127;
                }
            }
            // 15: dsmash
            15 => {
                if rel < 2 {
                    p.substickY = -127;
                }
            }
            // 16..=20: nair, fair, bair, uair, dair with spacing + fast-fall + light-press L-cancel
            16..=20 => {
                let act = self.act;
                let spacing = self.spacing;
                let mut apex = self.apex_passed;
                jump_then(&mut p, &mut |p, ar| {
                    if ar < 2 {
                        match act {
                            16 => p.button |= B_A,
                            17 => p.substickX = st(face * 127),
                            18 => p.substickX = st(-face * 127),
                            19 => p.substickY = 127,
                            _ => p.substickY = -127,
                        }
                    } else {
                        // Aerial drift
                        match spacing {
                            Spacing::In => p.stickX = st(d * 100),
                            Spacing::Fadeback => p.stickX = st(-d * 100),
                            Spacing::Neutral => {}
                        }
                        // Fast-fall once descending past apex
                        if ar >= 3 && m.svy <= 0.0 && !apex {
                            p.stickY = -127;
                            if ar >= 5 {
                                apex = true;
                            }
                        }
                        // Analog light-press L-cancel ONLY (never B_L so tech window is never locked out)
                        if ar >= 4 && m.svy < 0.0 && m.y < 14.0 {
                            p.triggerLeft = 100;
                        }
                    }
                });
                self.apex_passed = apex;
            }
            // 21: grab / throw
            21 => {
                if m.action == 216 {
                    // CatchWait -> character-appropriate throw
                    let throw_dir = match self.char_id {
                        1 | 18 | 12 => 1, // Fox, Marth, Pikachu -> up-throw
                        7 | 9 | 13 => -1, // Sheik, Peach, Samus -> down-throw
                        22 => {
                            // Falco: back-throw near edge, else down-throw
                            if m.x.abs() > 0.65 * self.edge_x { -face * 2 } else { -1 }
                        }
                        2 => {
                            if m.percent > 60.0 || opp.is_some_and(|o| o.percent > 60.0) { 1 } else { -1 }
                        }
                        _ => -1,
                    };
                    match throw_dir {
                        1 => p.stickY = 127,
                        -1 => p.stickY = -127,
                        _ => p.stickX = st(-face * 127),
                    }
                } else if self.started_shield && rel < 3 {
                    p.button |= B_R | B_A;
                    p.triggerRight = 255;
                } else if let Some(g) = self.ground_at {
                    if rel >= g && rel < g + 2 {
                        p.button |= B_Z;
                    }
                }
            }
            // 22..=25: character-aware specials
            22..=25 => {
                self.special_pad(rel, m, opp, offstage, dir_to_ledge, &mut p);
            }
            // 27..=30, 34: ledge options
            27..=30 | 34 => {
                if m.action == 253 {
                    // CliffWait (ready to act from ledge)
                    match self.act {
                        27 => {
                            if rel < 6 {
                                p.stickX = st(dc * 100);
                            }
                        }
                        28 => {
                            if rel < 6 {
                                p.button |= B_L;
                                p.triggerLeft = 255;
                            }
                        }
                        29 => {
                            if rel < 6 {
                                p.button |= B_A;
                            }
                        }
                        30 => {
                            if rel < 4 {
                                p.button |= B_Y;
                            }
                            p.stickX = st(dc * 100);
                        }
                        _ => {} // 34: ledge_hang holds neutral
                    }
                }
            }
            // 31, 32, 33, 35: tech & knockdown getup
            31..=33 | 35 => {
                if is_knockdown_action(m.action) {
                    if self.getup_at.is_none() {
                        self.getup_at = Some(rel);
                    }
                    let gu = self.getup_at.unwrap_or(rel);
                    let gu_rel = rel.saturating_sub(gu);
                    if m.action == 184 || m.action == 192 || gu_rel >= 2 {
                        match self.act {
                            31 | 35 => {
                                if gu_rel < 6 {
                                    p.stickY = 105;
                                }
                            }
                            32 => {
                                let td = match self.tech_dir {
                                    TechDir::In => d,
                                    TechDir::Away => -d,
                                    _ => dc,
                                };
                                if gu_rel < 6 {
                                    p.stickX = st(td * 105);
                                }
                            }
                            33 => {
                                if gu_rel < 6 {
                                    p.button |= B_A;
                                }
                            }
                            _ => {}
                        }
                    }
                } else if matches!(self.act, 31 | 32) && !self.tech_sent {
                    // Pre-land tech window (<=20f before ground) while falling in tumble/hitstun
                    let vy = m.svy + m.atky;
                    if air && vy < -0.1 && (m.y < 14.0 || (m.y / (-vy)) <= 14.0) {
                        p.button |= B_L;
                        p.triggerLeft = 255;
                        if self.act == 32 {
                            let td = match self.tech_dir {
                                TechDir::In => d,
                                TechDir::Away => -d,
                                _ => dc,
                            };
                            p.stickX = st(td * 105);
                        }
                        self.tech_sent = true;
                    }
                }
                // 35 (missed tech): hold neutral while airborne so tech is intentionally missed!
            }
            _ => {}
        }
        p
    }

    fn special_pad(
        &mut self,
        rel: u32,
        m: SimFighter,
        opp: Option<SimFighter>,
        offstage: bool,
        dir_to_ledge: i32,
        p: &mut PADStatus,
    ) {
        let d = self.dir_opp as i32;
        let st = |v: i32| v.clamp(-127, 127) as i8;
        let aim_ledge = || -> (i8, i8) {
            let target_x = if m.x > 0.0 { self.edge_x - 2.0 } else { -self.edge_x + 2.0 };
            let target_y = 2.0f32;
            let dx = target_x - m.x;
            let dy = target_y - m.y;
            let len = dx.hypot(dy).max(1e-3);
            (st((dx / len * 127.0).round() as i32), st((dy / len * 127.0).round() as i32))
        };

        match (self.char_id, self.act) {
            // Fox (1) & Falco (22)
            (1 | 22, 22) => {
                // SH laser when grounded, or standing laser if already airborne
                if self.started_air {
                    if rel < 2 {
                        p.button |= B_B;
                    }
                } else if rel == 0 {
                    p.button |= B_Y;
                } else if self.air_at.is_some_and(|a| rel >= a && rel < a + 2) {
                    p.button |= B_B;
                } else if self.char_id == 22 && self.air_at.is_some_and(|a| rel >= a + 3 && rel < a + 5) {
                    p.stickY = -127;
                }
            }
            (1 | 22, 24) => {
                // Firefox / Firebird: up-B, then angle toward nearest ledge
                if rel < 2 {
                    p.button |= B_B;
                    p.stickY = 127;
                } else if (8..=42).contains(&rel) {
                    let (ax, ay) = aim_ledge();
                    p.stickX = ax;
                    p.stickY = ay;
                }
            }
            (1 | 22, 25) => {
                // Shine -> jump-cancel -> wavedash / aerial
                if rel < 2 {
                    p.button |= B_B;
                    p.stickY = -127;
                } else if rel == 4 {
                    p.button |= B_Y;
                } else if !self.started_air && self.air_at.is_some_and(|a| rel >= a && rel < a + 2) {
                    p.button |= B_L;
                    p.triggerLeft = 255;
                    p.stickX = st((if offstage { dir_to_ledge } else { d }) * 102);
                    p.stickY = -48;
                }
            }
            // Sheik (7): needles / vanish
            (7, 22) => {
                if rel < 4 {
                    p.button |= B_B;
                } else if rel == 5 {
                    p.button |= B_B;
                }
            }
            (7, 24) => {
                if rel < 2 {
                    p.button |= B_B;
                    p.stickY = 127;
                } else if (12..=34).contains(&rel) {
                    let (ax, ay) = aim_ledge();
                    p.stickX = ax;
                    p.stickY = ay;
                }
            }
            // Marth (18) / Roy (26): dancing blade 2nd hit / up-B drift
            (18 | 26, 23) => {
                if rel < 2 || (!offstage && (11..=13).contains(&rel)) {
                    p.button |= B_B;
                    p.stickX = st((if offstage { dir_to_ledge } else { d }) * 127);
                }
            }
            (18 | 26, 24) => {
                if rel < 2 {
                    p.button |= B_B;
                    p.stickY = 127;
                    p.stickX = st(dir_to_ledge * 45);
                } else if rel < 24 {
                    p.stickX = st(dir_to_ledge * 127);
                }
            }
            // Peach (9): parasol drift
            (9, 24) => {
                if rel < 2 {
                    p.button |= B_B;
                    p.stickY = 127;
                } else if rel < 36 {
                    p.stickX = st(dir_to_ledge * 115);
                }
            }
            // Pikachu (12): quick attack 2-angle zip
            (12, 24) => {
                if rel < 2 {
                    p.button |= B_B;
                    p.stickY = 127;
                } else if (8..=17).contains(&rel) {
                    let (ax, ay) = aim_ledge();
                    p.stickX = ax;
                    p.stickY = ay;
                } else if (18..=28).contains(&rel) {
                    p.stickX = st(dir_to_ledge * 127);
                    p.stickY = 30;
                }
            }
            // Mario / Doc / Luigi: cyclone mash + up-B drift
            (0 | 17 | 21, 25) => {
                if rel < 16 && rel % 3 == 0 {
                    p.button |= B_B;
                    if rel == 0 {
                        p.stickY = -127;
                    }
                }
                if offstage && rel < 18 {
                    p.stickX = st(dir_to_ledge * 127);
                }
            }
            // Generic special_n / special_s / special_hi / special_lw
            _ => {
                if rel < 2 {
                    p.button |= B_B;
                    match self.act {
                        23 => {
                            let sx = if offstage { dir_to_ledge } else { d };
                            p.stickX = st(sx * 127);
                        }
                        24 => {
                            p.stickY = 127;
                            p.stickX = st(dir_to_ledge * 40);
                        }
                        25 => {
                            p.stickY = -127;
                        }
                        _ => {}
                    }
                } else if self.act == 24 && rel < 36 {
                    let _ = opp;
                    p.stickX = st(dir_to_ledge * 127);
                }
            }
        }
    }
}

/// Rank top `K` legal `ACT_GROUPS_V2` classes from `probs` (filtering out passive/illegal states).
pub fn top_k_legal_actions(
    probs: &[f32; N_ACT],
    me: SimFighter,
    raw_stage: i32,
    k: usize,
    min_prob: f32,
) -> Vec<(i32, f32)> {
    let mut cands: Vec<(i32, f32)> = (0..N_ACT as i32)
        .filter(|&a| check_precondition(a, me, raw_stage).is_ok())
        .map(|a| (a, probs[a as usize]))
        .collect();
    cands.sort_by(|a, b| b.1.total_cmp(&a.1));
    if cands.is_empty() {
        return cands;
    }
    let mut picked: Vec<(i32, f32)> = cands
        .iter()
        .copied()
        .filter(|&(_, p)| p >= min_prob)
        .take(k)
        .collect();
    if picked.is_empty() {
        picked.push(cands[0]);
    }
    let sum: f32 = picked.iter().map(|x| x.1).sum();
    if sum > 0.0 {
        for x in &mut picked {
            x.1 /= sum;
        }
    } else {
        let w = 1.0 / picked.len() as f32;
        for x in &mut picked {
            x.1 = w;
        }
    }
    picked
}

/// Closed-loop skill-conditioned policy driver (used for opponent in `policy`/`ensemble` and player continuation).
#[derive(Clone)]
pub struct PolicyDriver<'m> {
    model: &'m BehaviorModel,
    raw_stage: i32,
    base_frame: i32,
    r_self: f32,
    r_opp: f32,
    hist: DecisionHistoryTracker,
    active: Option<(u32, ActionMacro)>,
    forced_first: Option<i32>,
    pub chosen_acts: Vec<i32>,
}

impl<'m> PolicyDriver<'m> {
    pub fn new(
        model: &'m BehaviorModel,
        raw_stage: i32,
        base_frame: i32,
        r_self: f32,
        r_opp: f32,
        hist: DecisionHistoryTracker,
        forced_first: Option<i32>,
    ) -> Self {
        Self {
            model,
            raw_stage,
            base_frame,
            r_self,
            r_opp,
            hist,
            active: None,
            forced_first,
            chosen_acts: Vec::new(),
        }
    }

    pub fn pad(
        &mut self,
        rel: u32,
        me: Option<SimFighter>,
        opp: Option<SimFighter>,
    ) -> PADStatus {
        let (Some(m), Some(o)) = (me, opp) else {
            return PADStatus::zeroed();
        };
        let frame = self.base_frame + rel as i32;
        self.hist.observe_step(
            frame,
            self.raw_stage,
            FighterInput::from(m),
            FighterInput::from(o),
            &self.model.act_v2_lut,
        );

        let need_new = match &self.active {
            None => true,
            Some((start, mac)) => mac.is_finished(rel.saturating_sub(*start), me),
        };

        if need_new && (actionable(m) || is_ledge_action(m.action) || is_tumble_or_knockdown(m)) {
            let pick = if let Some(f) = self.forced_first.take() {
                if check_precondition(f, m, self.raw_stage).is_ok() {
                    Some(f)
                } else {
                    None
                }
            } else {
                None
            };
            let chosen = pick.or_else(|| {
                let q = BehaviorQuery {
                    frame,
                    raw_stage: self.raw_stage,
                    r_self: self.r_self,
                    r_opp: self.r_opp,
                    me: FighterInput::from(m),
                    opp: FighterInput::from(o),
                    hist: self.hist.history_at(frame),
                };
                let (_, probs) = self.model.eval_maia(&q)?;
                top_k_legal_actions(&probs, m, self.raw_stage, 1, 0.0).first().map(|x| x.0)
            });
            if let Some(act) = chosen {
                self.chosen_acts.push(act);
                let mac = ActionMacro::new(act, me, opp, self.raw_stage, Spacing::Neutral, TechDir::InPlace);
                self.active = Some((rel, mac));
            } else {
                self.active = None;
            }
        }

        if let Some((start, mac)) = &mut self.active {
            mac.pad(rel.saturating_sub(*start), me, opp)
        } else {
            PADStatus::zeroed()
        }
    }
}

/// Isolation probe exercising `BehaviorModel::eval_maia` + `PolicyDriver` + `Ensemble` (`save_split` + K=3 branches).
/// Verifies `Base::page_hash` and `Engine::neutral_row` remain byte-identical and `sound_leaks == 0`.
pub fn policy_ensemble_isolation_probe(
    engine: &mut melee_engine::Engine,
    base: &melee_engine::snapshot::Base,
    model: &BehaviorModel,
    frame: i32,
) -> Result<u64, String> {
    use melee_engine::sim::{InputScript, Sim, SimSession, SimView};

    let before = (base.page_hash(), engine.neutral_row());
    let stats;
    let mut moved = 0u32;
    {
        let mut s = SimSession::enter(engine, base, [0, 0, -1, -1]);
        let raw_stage = crate::evalbar::capture_live_frame().map_or(32, |x| x.0.stage);

        // 1. Policy branch (24 frames, both ports driven by maia_skill PolicyDriver).
        {
            let mut sim = Sim::from_live(&mut s);
            let mut d0 = PolicyDriver::new(model, raw_stage, frame, 1800.0, 1800.0, DecisionHistoryTracker::default(), None);
            let mut d1 = PolicyDriver::new(model, raw_stage, frame, 1800.0, 1800.0, DecisionHistoryTracker::default(), None);
            sim.set_input(0, InputScript::Driver(Box::new(move |rel, v: &SimView| d0.pad(rel, v.fighters[0], v.fighters[1]))));
            sim.set_input(1, InputScript::Driver(Box::new(move |rel, v: &SimView| d1.pad(rel, v.fighters[1], v.fighters[0]))));
            sim.step(24);
            if sim.engine().neutral_row() != before.1 {
                moved += 1;
            }
        }

        // 2. Ensemble burst: 16f reaction prefix -> save_split() -> top-K=3 opponent branches x 18f.
        let mut sim_pre = Sim::from_live(&mut s);
        let mut d0_pre = PolicyDriver::new(model, raw_stage, frame, 1800.0, 1800.0, DecisionHistoryTracker::default(), Some(16));
        let d0_ptr = &mut d0_pre as *mut PolicyDriver<'_>;
        sim_pre.set_input(
            0,
            InputScript::Driver(Box::new(move |rel, v: &SimView| unsafe { (*d0_ptr).pad(rel, v.fighters[0], v.fighters[1]) })),
        );
        sim_pre.step(16);
        let opp_r = sim_pre.fighter(1).unwrap_or_default();
        let me_r = sim_pre.fighter(0).unwrap_or_default();
        let q_opp = BehaviorQuery {
            frame: frame + 16,
            raw_stage,
            r_self: 1800.0,
            r_opp: 1800.0,
            me: FighterInput::from(opp_r),
            opp: FighterInput::from(me_r),
            hist: Default::default(),
        };
        let probs = model.eval_maia(&q_opp).map(|x| x.1).unwrap_or([1.0 / N_ACT as f32; N_ACT]);
        let mut cands = top_k_legal_actions(&probs, opp_r, raw_stage, 3, 0.06);
        if cands.is_empty() {
            cands.push((0, 1.0));
        }
        let split = sim_pre.save_split();
        drop(sim_pre);

        for &(opp_act, _) in &cands {
            let mut sim = Sim::from_snapshot(&mut s, &split);
            let mut d0 = d0_pre.clone();
            let mut d1 = PolicyDriver::new(model, raw_stage, frame, 1800.0, 1800.0, DecisionHistoryTracker::default(), Some(opp_act));
            sim.set_input(0, InputScript::Driver(Box::new(move |rel, v: &SimView| d0.pad(16 + rel, v.fighters[0], v.fighters[1]))));
            sim.set_input(1, InputScript::Driver(Box::new(move |rel, v: &SimView| d1.pad(16 + rel, v.fighters[1], v.fighters[0]))));
            sim.step(18);
            if sim.engine().neutral_row() != before.1 {
                moved += 1;
            }
        }
        stats = s.stats;
    }

    let after = (base.page_hash(), engine.neutral_row());
    if before != after {
        return Err(format!("state changed: page hash {:08x} -> {:08x}, NHV1 {:08x} -> {:08x}", before.0, after.0, before.1[0], after.1[0]));
    }
    if moved == 0 && !engine.ended {
        return Err("no policy/ensemble branch moved the state".into());
    }
    if stats.sound_leaks != 0 {
        return Err(format!("{} speculative ticks ran with sound installed", stats.sound_leaks));
    }
    Ok(stats.ticks)
}
