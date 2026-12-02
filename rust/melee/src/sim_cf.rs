//! `melee cf --slp REPLAY --req REQ.json --out CF.json`: offline counterfactuals ("what if...") for one replay
//! (look-ahead foundation M2; formats in `coach/docs/cf-format.md`).
//!
//! M2 upgrades over M1:
//! - Native `GMBEHV01` behavior model (`maia_skill`) for opponent modes `recorded`, `policy`, and `ensemble`
//!   (top K=3 legal options weighted by probability, with a 16-frame human reaction gate) plus player continuation;
//! - All 38 `ACT_GROUPS_V2` classes, character-aware (`sim_macros.rs`), including tech/getup, ledge options,
//!   light-press L-cancel + in/fadeback aerial spacing variants, and per-character specials;
//! - Real decision frame `t_dec` from `t_dec_hint` + backward scan in `.slp` post-frame records;
//! - `--sync tolerant` (`parity_status: "approx"`) for minor stage/float drift (e.g. Fountain of Dreams);
//! - Archive reclamation (`set_reclaim(true)`) to eliminate memory growth across branches and 200+ moments;
//! - Prefix sharing (`SimSession::save_split`) across shared grounded jumps and 16-frame reaction prefixes.

use crate::behavior_model::{self, BehaviorModel, BehaviorQuery, DecisionHistoryTracker, FighterInput, N_ACT};
use crate::json_lite::{jstr, parse_json, J};
use crate::sim_macros::{self, ActionMacro, PolicyDriver, Spacing, TechDir};
use melee_engine::sim::{InputScript, Sim, SimFighter, SimSession, SimSnap, SimView};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

const MAX_WAIT: u32 = 60;
const DEFAULT_REACT_FRAMES: u32 = 16;
const ENSEMBLE_K: usize = 3;
const ENSEMBLE_MIN_PROB: f32 = 0.06;
const SETTLE_MAX_FRAMES: u32 = 30;
const TOL_POS_EPS: f32 = 0.5;
const TOL_PCT_EPS: f32 = 0.5;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SyncMode {
    Strict,
    Tolerant,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OppMode {
    Auto,
    Recorded,
    Policy,
    Ensemble,
}

impl OppMode {
    fn parse(s: &str) -> Self {
        match s {
            "recorded" => OppMode::Recorded,
            "policy" => OppMode::Policy,
            "ensemble" => OppMode::Ensemble,
            _ => OppMode::Auto,
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            OppMode::Auto => "auto",
            OppMode::Recorded => "recorded",
            OppMode::Policy => "policy",
            OppMode::Ensemble => "ensemble",
        }
    }
}

#[derive(Clone, Copy, Default)]
struct End {
    frame: Option<crate::evalbar::FrameRaw>,
    me: Option<SimFighter>,
    opp: Option<SimFighter>,
}

fn outcome(start: &End, end: &End, tag: &str) -> String {
    let (Some(m0), Some(o0)) = (start.me, start.opp) else { return "unknown".into() };
    let (m1, o1) = (end.me.unwrap_or(SimFighter { stocks: (m0.stocks - 1).max(0), ..m0 }), end.opp.unwrap_or(o0));
    let mut parts = Vec::new();
    if m1.stocks < m0.stocks {
        parts.push("lost stock".to_string());
    } else if m1.percent > m0.percent + 0.5 {
        parts.push(format!("took {:.0}%", m1.percent - m0.percent));
    } else {
        parts.push("no damage taken".into());
    }
    if o1.stocks < o0.stocks {
        parts.push("took a stock".into());
    } else if o1.percent > o0.percent + 0.5 {
        parts.push(format!("dealt {:.0}%", o1.percent - o0.percent));
    }
    let mut s = parts.join(", ");
    if !tag.is_empty() {
        s.push_str(&format!(" ({tag})"));
    }
    s
}

#[derive(Clone)]
struct OppReplyOut {
    act_id: i32,
    weight: f32,
    win_pct: f32,
    delta_win_pct: f32,
}

struct AltOut {
    act: i32,
    label: String,
    win: Option<f32>,
    outcome: String,
    range: Option<[f32; 2]>,
    confidence: &'static str,
    skipped: Option<&'static str>,
    trace: Vec<i32>,
    opp_replies: Vec<OppReplyOut>,
}

struct ReqAlt {
    act: i32,
    label: String,
}

struct ReqMoment {
    frame: i32,
    t_dec: i32,
    idx: usize,
    horizon: u32,
    opp_mode: OppMode,
    r_me: f32,
    r_opp: f32,
    alts: Vec<ReqAlt>,
}

/// True when a `.slp` post-frame action can accept player decisions (matching `scenarios.py::find_decision_index`).
fn is_post_dec_action(action: u16, allow_tumble: bool, allow_ledge: bool) -> bool {
    if action <= 13 {
        return false;
    }
    if matches!(action, 75..=91 | 223..=232 | 239..=242) {
        return allow_tumble && matches!(action, 75..=91);
    }
    // Exclude KneeBend / jumpsquat (24) so `resolve_t_dec` lands on the free actionable frame right before jump.
    if matches!(action, 14..=23 | 25..=34 | 39..=43 | 178..=185 | 191..=193 | 244 | 245 | 250) {
        return true;
    }
    if allow_tumble && action == 38 {
        return true;
    }
    if allow_ledge && matches!(action, 252 | 253) {
        return true;
    }
    false
}

/// Find the real decision frame `t_dec` using `t_dec_hint` and scanning backward up to 24 frames in `post`.
fn resolve_t_dec(
    post: &[melee_data::replay::Post],
    first: i32,
    last: i32,
    port: usize,
    f_start: i32,
    hint: Option<i32>,
    actual_act: Option<i32>,
    alts: &[ReqAlt],
) -> i32 {
    const SLOTS: usize = 8;
    let min_f = first.max(1);
    let max_f = last.max(min_f);
    let anchor = hint.unwrap_or(f_start).clamp(min_f, f_start.max(min_f)).clamp(min_f, max_f);

    let allow_tumble = alts.iter().any(|a| matches!(a.act, 31..=33 | 35));
    let allow_ledge = alts.iter().any(|a| matches!(a.act, 27..=30 | 34)) || actual_act.is_some_and(|a| matches!(a, 27..=30 | 34));

    let post_at = |f: i32| -> Option<u16> {
        if f < first || f > last {
            return None;
        }
        let q = post[(f - first) as usize * SLOTS + port * 2];
        if q.has { Some(q.action) } else { None }
    };

    if let Some(a0) = post_at(anchor) {
        let committed_actual = actual_act.is_some_and(|a| a >= 5);
        // If `anchor` is already mid-attack/dodge/special, step back to the last free-control frame before it.
        if is_post_dec_action(a0, allow_tumble, allow_ledge) && (!committed_actual || a0 <= 43 || a0 >= 178) {
            return anchor;
        }
    }

    let stop_f = (anchor - 24).max(min_f);
    let mut f = anchor - 1;
    while f >= stop_f {
        if let Some(af) = post_at(f) {
            if is_post_dec_action(af, allow_tumble, allow_ledge) {
                return f;
            }
        }
        f -= 1;
    }

    // Fallback: also allow up to 30 frames before `f_start` if `hint` wasn't actionable.
    if anchor < f_start {
        let stop2 = (f_start - 30).max(min_f);
        let mut f2 = f_start.min(max_f);
        while f2 >= stop2 {
            if let Some(af) = post_at(f2) {
                if is_post_dec_action(af, allow_tumble, allow_ledge) {
                    return f2;
                }
            }
            f2 -= 1;
        }
    }
    anchor
}

fn needs_settle(end: &End) -> bool {
    let check = |f: Option<SimFighter>| -> bool {
        let Some(p) = f else { return false };
        (p.action <= 10 && p.stocks > 0) || p.hitlag > 0.0 || p.hitstun > 0.0
    };
    check(end.me) || check(end.opp)
}

pub fn cf(args: &[String]) -> ExitCode {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let has = |k: &str| args.iter().any(|a| a == k);
    let (Some(slp), Some(req_path), Some(out)) = (get("--slp"), get("--req"), get("--out")) else {
        eprintln!(
            "usage: melee cf --slp REPLAY.slp --req REQ.json --out CF.json [--iso DISC] [--replay-id ID] \
             [--horizon N] [--sync strict|tolerant] [--opponent-mode auto|recorded|policy|ensemble] \
             [--behavior-model PATH] [--no-prefix-share]"
        );
        return ExitCode::from(2);
    };
    if crate::evalbar::is_ranked(args) {
        eprintln!("melee cf: refused in ranked");
        return ExitCode::from(2);
    }
    let sync_mode = match get("--sync").as_deref() {
        Some("tolerant") => SyncMode::Tolerant,
        Some("strict") | None => SyncMode::Strict,
        Some(other) => {
            eprintln!("melee cf: unknown --sync '{other}' (strict|tolerant)");
            return ExitCode::from(2);
        }
    };
    let cli_opp_mode = get("--opponent-mode").map(|s| OppMode::parse(&s));
    let no_prefix_share = has("--no-prefix-share");

    let rid = get("--replay-id")
        .unwrap_or_else(|| std::path::Path::new(&slp).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    let req = match std::fs::read_to_string(&req_path).map_err(|e| e.to_string()).and_then(|t| parse_json(&t)) {
        Ok(j) => j,
        Err(e) => {
            eprintln!("melee cf: --req: {e}");
            return ExitCode::from(2);
        }
    };
    if req.str("format") != Some("GMCFREQ") {
        eprintln!("melee cf: --req is not a GMCFREQ file");
        return ExitCode::from(2);
    }
    let def_h = req.get("defaults").and_then(|d| d.num("horizon_frames")).unwrap_or(120.0) as u32;
    let def_react = req.get("defaults").and_then(|d| d.num("react_frames")).unwrap_or(DEFAULT_REACT_FRAMES as f64) as u32;
    let def_mode = req.get("defaults").and_then(|d| d.str("opponent_mode")).map(OppMode::parse).unwrap_or(OppMode::Auto);
    let h_over: Option<u32> = get("--horizon").and_then(|v| v.parse().ok());

    let model = match crate::evalbar::EvalModel::load(&crate::evalbar::default_model_path()) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("melee cf: win% model: {e} (MELEE_EVALBAR_MODEL)");
            return ExitCode::FAILURE;
        }
    };

    // Load native behavior model (`GMBEHV01`) if present (or required by explicit --opponent-mode policy|ensemble).
    let bmodel_path = get("--behavior-model").map(PathBuf::from).unwrap_or_else(behavior_model::default_behavior_model_path);
    let bmodel: Option<BehaviorModel> = if bmodel_path.exists() {
        match BehaviorModel::load_from_file(&bmodel_path) {
            Ok(bm) if bm.has_maia() => {
                eprintln!("melee cf: loaded behavior model {}", bmodel_path.display());
                Some(bm)
            }
            Ok(_) => {
                eprintln!("melee cf: behavior model {} missing maia_skill submodel", bmodel_path.display());
                None
            }
            Err(e) => {
                eprintln!("melee cf: behavior model {}: {e}", bmodel_path.display());
                None
            }
        }
    } else {
        None
    };

    if matches!(cli_opp_mode, Some(OppMode::Policy) | Some(OppMode::Ensemble)) && bmodel.is_none() {
        eprintln!("melee cf: --opponent-mode requires behavior model (not found at {})", bmodel_path.display());
        return ExitCode::FAILURE;
    }

    let Ok(iso) = crate::iso_path(args) else {
        eprintln!("melee cf: no disc image (--iso or GW_ISO_VANILLA)");
        return ExitCode::from(2);
    };

    let data = match melee_data::slp::read_replay(&slp) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("melee cf: {e}");
            return ExitCode::from(2);
        }
    };
    let rec = match melee_data::replay::parse(&data, true) {
        Ok(r) => r,
        Err(_) => {
            eprintln!("melee cf: the replay does not parse");
            return ExitCode::from(2);
        }
    };
    let Some(post) = rec.post.as_ref() else {
        eprintln!("melee cf: no post-frame records");
        return ExitCode::from(2);
    };
    const SLOTS: usize = 8;
    let ports: Vec<usize> = (0..4).filter(|&p| (0..=(rec.last - rec.first) as usize).any(|f| post[f * SLOTS + p * 2].has)).collect();
    if ports.len() != 2 {
        eprintln!("melee cf: {} players: singles only", ports.len());
        return ExitCode::from(2);
    }

    let raw_moments: Vec<&J> = req.arr("moments").iter().filter(|m| m.str("replay_id") == Some(rid.as_str())).collect();
    let mut moments: Vec<ReqMoment> = raw_moments
        .into_iter()
        .map(|m| {
            let frame = m.num("frame").unwrap_or(0.0) as i32;
            let idx = (m.num("player_idx").unwrap_or(0.0) as usize).min(1);
            let horizon = h_over.or(m.num("horizon_frames").map(|x| x as u32)).unwrap_or(def_h).clamp(1, 600);
            let req_mode = m.str("opponent_mode").map(OppMode::parse).unwrap_or(def_mode);
            let opp_mode = cli_opp_mode.unwrap_or(req_mode);
            let r_me = m.num("r_me").unwrap_or(1500.0) as f32;
            let r_opp = m.num("r_opp").unwrap_or(1500.0) as f32;
            let hint = m.num("t_dec_hint").map(|x| x as i32);
            let actual_act = m.get("actual").and_then(|a| a.num("act_id")).map(|x| x as i32);
            let alts: Vec<ReqAlt> = m
                .arr("alternatives")
                .iter()
                .map(|a| ReqAlt {
                    act: a.num("act_id").unwrap_or(-1.0) as i32,
                    label: a.str("label").unwrap_or("").to_string(),
                })
                .collect();
            let t_dec = resolve_t_dec(post, rec.first, rec.last, ports[idx], frame, hint, actual_act, &alts);
            ReqMoment { frame, t_dec, idx, horizon, opp_mode, r_me, r_opp, alts }
        })
        .collect();
    moments.sort_by_key(|m| (m.t_dec, m.frame, m.idx));
    eprintln!("melee cf: {} moments for this replay (sync={}, mode={}, prefix_share={})",
        moments.len(),
        if sync_mode == SyncMode::Tolerant { "tolerant" } else { "strict" },
        cli_opp_mode.unwrap_or(def_mode).as_str(),
        !no_prefix_share
    );

    if let Err(er) = crate::set_engine_mods(args) {
        eprintln!("melee cf: mods: {er}");
        return ExitCode::FAILURE;
    }
    let (mut pl, scn, _seed) = match crate::slp_open(&slp, None) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("melee cf: {e}");
            return ExitCode::from(2);
        }
    };
    let slp_file = match melee_data::slp::parse(&data, false) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("melee cf: parse: {e}");
            return ExitCode::from(2);
        }
    };
    let _ = crate::slpcheck::apply_replay_setup(
        &data,
        &slp_file,
        &mut pl,
        scn.stage as u16,
        std::env::var_os("SLPCHECK_VANILLA_SPAWN").is_some(),
        std::env::var("SLPCHECK_WOBBLE").as_deref() == Ok("off"),
        std::env::var("SLPCHECK_SLIPPI_STAGE").as_deref() == Ok("off"),
    );
    let booted = crate::engine_disc(&iso).and_then(|disc| melee_engine::Engine::boot_vs(disc, 64 << 20, melee_platform::PadSystem::headless(), scn));
    let at_proc_map = pl.r.version[0] < 3;
    crate::install_replay(pl);
    crate::slpcheck::install_capture(at_proc_map);
    crate::slpcheck::apply_post_boot_replay_hooks(true);
    let mut e = match booted {
        Ok(e) => e,
        Err(er) => {
            eprintln!("melee cf: {er}");
            return ExitCode::FAILURE;
        }
    };
    // Task 6: reclaim overlapping parsed archives across the forward walk and speculative branches.
    melee_engine::archive::set_reclaim(std::env::var_os("MELEE_NO_RECLAIM").is_none());

    let errs: [i8; 4] = core::array::from_fn(|p| if ports.contains(&p) { 0 } else { -1 });
    let mut base: Option<melee_engine::snapshot::Base> = None;
    let mut strict_div: Option<(i32, String)> = None;
    let mut live_post: [Option<(i32, u16, f32, f32, f32, f32, u8)>; 4] = [None; 4];
    let mut max_pos_err: f32 = 0.0;
    let mut max_pct_err: f32 = 0.0;
    let mut hist_trackers = [DecisionHistoryTracker::default(); 2];
    let mut entries: Vec<String> = Vec::new();
    let mut times: Vec<f64> = Vec::new();
    let t_all = Instant::now();

    let log_mem = |tag: &str| {
        let (rss, peak, arena_b, live_arc, ret_arc, cost_arc) = melee_engine::sim::mem_stats();
        eprintln!(
            "melee cf mem [{tag}]: rss={:.1}MB peak={:.1}MB arena={:.1}MB archives=({live_arc} live, {ret_arc} retired, {:.1}MB)",
            rss as f64 / (1024.0 * 1024.0),
            peak as f64 / (1024.0 * 1024.0),
            arena_b as f64 / (1024.0 * 1024.0),
            cost_arc as f64 / (1024.0 * 1024.0),
        );
    };
    log_mem("boot");

    let capture = |me_port: usize, opp_port: usize| -> End {
        End {
            frame: crate::evalbar::capture_live_frame().map(|x| x.0),
            me: melee_engine::sim::read_fighter(me_port),
            opp: melee_engine::sim::read_fighter(opp_port),
        }
    };
    let score = |end: &End, idx: usize| -> Option<f32> {
        let f = end.frame.as_ref()?;
        let p1 = model.eval_frame(f).1;
        Some(if idx == 0 { p1 } else { 1.0 - p1 })
    };

    for (m_i, m) in moments.iter().enumerate() {
        let target_frame = m.t_dec;
        let idx = m.idx;
        let horizon = m.horizon;
        let (me_port, opp_port) = (ports[idx], ports[1 - idx]);

        while !e.ended && unsafe { crate::r_in() }.frame < target_frame - 1 {
            crate::slp_play::replay_frame();
            crate::slpcheck::cap_clear();
            if !e.tick() {
                break;
            }
            let f = unsafe { crate::r_in() }.frame;
            if let Some(bm) = &bmodel {
                if let (Some(f0), Some(f1), Some(fr_raw)) = (
                    melee_engine::sim::read_fighter(ports[0]),
                    melee_engine::sim::read_fighter(ports[1]),
                    crate::evalbar::capture_live_frame().map(|x| x.0),
                ) {
                    hist_trackers[0].observe_step(f, fr_raw.stage, FighterInput::from(f0), FighterInput::from(f1), &bm.act_v2_lut);
                    hist_trackers[1].observe_step(f, fr_raw.stage, FighterInput::from(f1), FighterInput::from(f0), &bm.act_v2_lut);
                }
            }
            if f >= rec.first && f <= rec.last {
                for &p in &ports {
                    if let Some((action, x, y, facing, percent, stocks)) = crate::slpcheck::cap_post(p) {
                        live_post[p] = Some((f, action, x, y, facing, percent, stocks));
                        let q = post[(f - rec.first) as usize * SLOTS + p * 2];
                        if q.has {
                            let dx = (q.x - x).abs();
                            let dy = (q.y - y).abs();
                            let dp = (q.percent - percent).abs();
                            max_pos_err = max_pos_err.max(dx).max(dy);
                            max_pct_err = max_pct_err.max(dp);
                            if strict_div.is_none() {
                                let bad = if q.action != action {
                                    Some("action")
                                } else if q.x.to_bits() != x.to_bits() || q.y.to_bits() != y.to_bits() {
                                    Some("position")
                                } else if q.facing.to_bits() != facing.to_bits() {
                                    Some("facing")
                                } else if q.percent.to_bits() != percent.to_bits() {
                                    Some("percent")
                                } else if q.stocks != stocks {
                                    Some("stocks")
                                } else {
                                    None
                                };
                                if let Some(b) = bad {
                                    eprintln!("melee cf: strict replay diverged at frame {f} (port {} {b}, dx={dx:.4} dy={dy:.4} dp={dp:.4})", p + 1);
                                    strict_div = Some((f, b.to_string()));
                                }
                            }
                        }
                    } else if strict_div.is_none() && post[(f - rec.first) as usize * SLOTS + p * 2].has {
                        eprintln!("melee cf: no engine post-frame for port {} at frame {f}", p + 1);
                        strict_div = Some((f, "absent".into()));
                    }
                }
            }
        }

        let t0 = Instant::now();
        let at = unsafe { crate::r_in() }.frame;
        let at_target = at == target_frame - 1 && !e.ended;
        let mut tol_skip_reason: Option<String> = None;
        let parity_status = if at_target && strict_div.is_none() {
            "ok"
        } else if at_target && sync_mode == SyncMode::Tolerant {
            if at >= rec.first && at <= rec.last {
                for &p in &ports {
                    let q = post[(at - rec.first) as usize * SLOTS + p * 2];
                    if !q.has {
                        continue;
                    }
                    let cur = live_post[p].filter(|c| c.0 == at).map(|c| (c.1, c.2, c.3, c.4, c.5, c.6));
                    let Some((action, x, y, facing, percent, stocks)) = cur else {
                        tol_skip_reason = Some(format!("t_dec-1 mismatch: port {} no engine post-frame at frame {at}", p + 1));
                        break;
                    };
                    let dx = (q.x - x).abs();
                    let dy = (q.y - y).abs();
                    let dp = (q.percent - percent).abs();
                    let same_face = (q.facing >= 0.0) == (facing >= 0.0);
                    eprintln!(
                        "melee cf: tolerant gate at frame {at} port {}: act {action} vs {}, stocks {stocks} vs {}, dx={dx:.4} dy={dy:.4} dp={dp:.4}",
                        p + 1,
                        q.action,
                        q.stocks
                    );
                    if action != q.action {
                        tol_skip_reason = Some(format!(
                            "t_dec-1 mismatch: port {} action {action} vs {} (dx={dx:.4}, dy={dy:.4}, dp={dp:.4})",
                            p + 1,
                            q.action
                        ));
                        break;
                    } else if stocks != q.stocks {
                        tol_skip_reason = Some(format!(
                            "t_dec-1 mismatch: port {} stocks {stocks} vs {} (dx={dx:.4}, dy={dy:.4}, dp={dp:.4})",
                            p + 1,
                            q.stocks
                        ));
                        break;
                    } else if !same_face {
                        tol_skip_reason = Some(format!(
                            "t_dec-1 mismatch: port {} facing {facing:.1} vs {:.1} (dx={dx:.4}, dy={dy:.4}, dp={dp:.4})",
                            p + 1,
                            q.facing
                        ));
                        break;
                    } else if dx > TOL_POS_EPS || dy > TOL_POS_EPS {
                        tol_skip_reason = Some(format!(
                            "t_dec-1 mismatch: port {} pos (dx={dx:.4}, dy={dy:.4}, dp={dp:.4})",
                            p + 1
                        ));
                        break;
                    } else if dp > TOL_PCT_EPS {
                        tol_skip_reason = Some(format!(
                            "t_dec-1 mismatch: port {} percent (dx={dx:.4}, dy={dy:.4}, dp={dp:.4})",
                            p + 1
                        ));
                        break;
                    }
                }
            } else {
                tol_skip_reason = Some(format!("t_dec-1 frame {at} outside replay range {}..{}", rec.first, rec.last));
            }
            if tol_skip_reason.is_none() { "approx" } else { "diverged_skip" }
        } else {
            "diverged_skip"
        };
        let resolved_mode = match m.opp_mode {
            OppMode::Auto | OppMode::Ensemble => {
                if bmodel.is_some() { OppMode::Ensemble } else { OppMode::Recorded }
            }
            OppMode::Policy => {
                if bmodel.is_some() { OppMode::Policy } else { OppMode::Recorded }
            }
            OppMode::Recorded => OppMode::Recorded,
        };

        let mut alts: Vec<AltOut> = Vec::new();
        let mut base_win = None;
        let mut base_out = String::new();
        let mut out_t_dec = target_frame;

        if parity_status != "diverged_skip" {
            crate::slpcheck::set_reseed_pre(false);
            let b = base.get_or_insert_with(melee_engine::snapshot::Base::capture);
            let mut s = SimSession::enter(&mut e, b, errs);
            s.set_pre_tick(|_, mask| {
                crate::slpcheck::CPU_AI_PORTS.store(mask, std::sync::atomic::Ordering::Relaxed);
                crate::slp_play::replay_frame();
            });
            let raw_stage = crate::evalbar::capture_live_frame().map_or(31, |x| x.0.stage);
            let start = capture(me_port, opp_port);
            let me0 = start.me.unwrap_or_default();
            let opp0 = start.opp.unwrap_or_default();

            let track_step = |rel: u32, v: &SimView, trace: &mut Vec<i32>, last: &mut End| {
                if rel <= 24 {
                    trace.push(v.fighters[me_port].map_or(-1, |f| f.action));
                }
                let c = capture(me_port, opp_port);
                if c.frame.is_some() {
                    *last = c;
                } else {
                    last.me = c.me.or(last.me);
                    last.opp = c.opp.or(last.opp);
                }
            };

            let step_with_settle = |sim: &mut Sim, n: u32, trace: &mut Vec<i32>, last: &mut End| {
                sim.step_with(n, |rel, v| {
                    track_step(rel, v, trace, last);
                    true
                });
                if !sim.ended() && needs_settle(last) {
                    sim.step_with(SETTLE_MAX_FRAMES, |rel, v| {
                        track_step(rel, v, trace, last);
                        rel < 2 || needs_settle(last)
                    });
                }
            };

            // 1. Baseline branch: recorded inputs for both ports.
            {
                let mut sim = Sim::from_live(&mut s);
                let mut last = start;
                let mut tr = Vec::new();
                step_with_settle(&mut sim, horizon, &mut tr, &mut last);
                base_win = score(&last, idx);
                base_out = outcome(&start, &last, "");
                eprintln!("melee cf: moment {} (t_dec={target_frame}) p{idx}: baseline win {:?} ({base_out}); actions {:?}",
                    m.frame, base_win, &tr[..tr.len().min(12)]);
            }

            // 2. Find wait offset if player cannot act immediately at `target_frame`.
            let wait_frames = if sim_macros::actionable(me0) || sim_macros::is_ledge_action(me0.action) || sim_macros::is_tumble_or_knockdown(me0) {
                0
            } else {
                let mut sim = Sim::from_live(&mut s);
                let w = sim.step_with(MAX_WAIT.min(horizon), |_, v| {
                    !v.fighters[me_port].is_some_and(|f| {
                        sim_macros::actionable(f) || sim_macros::is_ledge_action(f.action) || sim_macros::is_tumble_or_knockdown(f)
                    })
                });
                if sim.fighter(me_port).is_some_and(|f| {
                    sim_macros::actionable(f) || sim_macros::is_ledge_action(f.action) || sim_macros::is_tumble_or_knockdown(f)
                }) {
                    w
                } else {
                    u32::MAX
                }
            };
            if wait_frames != u32::MAX {
                out_t_dec = target_frame + wait_frames as i32;
            }

            // Shared decision snapshot at `t_dec` (live anchor if wait_frames == 0, else split after `wait_frames`).
            let (dec_snap, me_dec, opp_dec, opp_hist_dec, me_hist_dec): (
                SimSnap,
                SimFighter,
                SimFighter,
                DecisionHistoryTracker,
                DecisionHistoryTracker,
            ) = if wait_frames == 0 || wait_frames == u32::MAX {
                (s.live_snapshot().clone(), me0, opp0, hist_trackers[1 - idx], hist_trackers[idx])
            } else {
                let mut sim = Sim::from_live(&mut s);
                let mut oh = hist_trackers[1 - idx];
                let mut mh = hist_trackers[idx];
                sim.step_with(wait_frames, |rel, v| {
                    if let (Some(bm), Some(mf), Some(of)) = (&bmodel, v.fighters[me_port], v.fighters[opp_port]) {
                        let f = target_frame + rel as i32;
                        mh.observe_step(f, raw_stage, FighterInput::from(mf), FighterInput::from(of), &bm.act_v2_lut);
                        oh.observe_step(f, raw_stage, FighterInput::from(of), FighterInput::from(mf), &bm.act_v2_lut);
                    }
                    true
                });
                (
                    sim.save_split(),
                    sim.fighter(me_port).unwrap_or(me0),
                    sim.fighter(opp_port).unwrap_or(opp0),
                    oh,
                    mh,
                )
            };

            let remain_h = horizon.saturating_sub(if wait_frames == u32::MAX { 0 } else { wait_frames }).max(1);
            let react_f = def_react.min(remain_h);

            // 3. Task 7: Optional shared grounded short-hop prefix (`jump_split`) across jump/wavedash/aerial candidates.
            let jump_cands = m
                .alts
                .iter()
                .filter(|a| matches!(a.act, 2 | 7 | 16..=20) && sim_macros::check_precondition(a.act, me_dec, raw_stage).is_ok())
                .count();
            let can_share_jump = !no_prefix_share
                && wait_frames != u32::MAX
                && !me_dec.airborne
                && opp_dec.y <= me_dec.y + 18.0
                && jump_cands >= 2;
            let jump_prefix: Option<(SimSnap, u32, DecisionHistoryTracker, DecisionHistoryTracker)> = if can_share_jump {
                let mut sim = Sim::from_snapshot(&mut s, &dec_snap);
                let mut oh = opp_hist_dec;
                let mut mh = me_hist_dec;
                sim.set_input(
                    me_port,
                    InputScript::Driver(Box::new(|rel, _| {
                        let mut p = melee_types::PADStatus::zeroed();
                        if rel == 0 {
                            p.button |= sim_macros::B_Y;
                        }
                        p
                    })),
                );
                let mut airborne_reached = false;
                let jsteps = sim.step_with(10.min(remain_h), |rel, v| {
                    if let (Some(bm), Some(mf), Some(of)) = (&bmodel, v.fighters[me_port], v.fighters[opp_port]) {
                        let f = out_t_dec + rel as i32;
                        mh.observe_step(f, raw_stage, FighterInput::from(mf), FighterInput::from(of), &bm.act_v2_lut);
                        oh.observe_step(f, raw_stage, FighterInput::from(of), FighterInput::from(mf), &bm.act_v2_lut);
                    }
                    if v.fighters[me_port].is_some_and(|f| f.airborne) {
                        airborne_reached = true;
                        false
                    } else {
                        true
                    }
                });
                if airborne_reached && jsteps > 0 && jsteps < react_f {
                    Some((sim.save_split(), jsteps, oh, mh))
                } else {
                    None
                }
            } else {
                None
            };

            // 4. Evaluate each requested alternative.
            for a in &m.alts {
                if wait_frames == u32::MAX {
                    alts.push(AltOut {
                        act: a.act,
                        label: a.label.clone(),
                        win: None,
                        outcome: String::new(),
                        range: None,
                        confidence: "low",
                        skipped: Some("the player cannot act within 60 frames"),
                        trace: Vec::new(),
                        opp_replies: Vec::new(),
                    });
                    continue;
                }
                if let Err(why) = sim_macros::check_precondition(a.act, me_dec, raw_stage) {
                    alts.push(AltOut {
                        act: a.act,
                        label: a.label.clone(),
                        win: None,
                        outcome: String::new(),
                        range: None,
                        confidence: "low",
                        skipped: Some(why),
                        trace: Vec::new(),
                        opp_replies: Vec::new(),
                    });
                    continue;
                }

                // Variant list: aerials try In & Fadeback; tech_roll tries In & Away; others run once.
                let variants: Vec<(Spacing, TechDir, &'static str)> = if (16..=20).contains(&a.act) {
                    vec![(Spacing::In, TechDir::InPlace, "drift in"), (Spacing::Fadeback, TechDir::InPlace, "fadeback")]
                } else if a.act == 32 {
                    vec![(Spacing::Neutral, TechDir::In, "tech in"), (Spacing::Neutral, TechDir::Away, "tech away")]
                } else {
                    vec![(Spacing::Neutral, TechDir::InPlace, "")]
                };

                let mut best_alt: Option<AltOut> = None;

                for (spacing, tech_dir, var_tag) in variants {
                    let use_jump_split = matches!(a.act, 7 | 16..=20) && jump_prefix.is_some();
                    let (start_snap, start_rel, start_oh, start_mh) = if use_jump_split {
                        let (ref js, jr, oh, mh) = jump_prefix.as_ref().unwrap();
                        (js, *jr, *oh, *mh)
                    } else {
                        (&dec_snap, 0u32, opp_hist_dec, me_hist_dec)
                    };

                    let make_player_mac = |mac_start_rel: u32| -> ActionMacro {
                        if use_jump_split {
                            ActionMacro::from_jump_split(a.act, Some(me_dec), Some(opp_dec), raw_stage, spacing, mac_start_rel)
                        } else {
                            ActionMacro::new(a.act, Some(me_dec), Some(opp_dec), raw_stage, spacing, tech_dir)
                        }
                    };

                    let run_single_branch = |s: &mut SimSession,
                                             snap: &SimSnap,
                                             s_rel: u32,
                                             mut p_mac: ActionMacro,
                                             mut p_cont: Option<PolicyDriver<'_>>,
                                             opp_driver_start: Option<PolicyDriver<'_>>,
                                             opp_switch_at_react: bool|
                     -> (Option<f32>, String, Vec<i32>) {
                        let mut sim = Sim::from_snapshot(s, snap);
                        let mut last = start;
                        let mut tr = Vec::new();
                        let bm_ref = bmodel.as_ref();
                        let t_dec_f = out_t_dec;
                        let r_me = m.r_me;
                        let r_opp = m.r_opp;

                        sim.set_input(
                            me_port,
                            InputScript::Driver(Box::new(move |rel, v: &SimView| {
                                let abs_rel = s_rel + rel;
                                let mf = v.fighters[me_port];
                                let of = v.fighters[opp_port];
                                if !p_mac.is_finished(abs_rel, mf) {
                                    p_mac.pad(abs_rel, mf, of)
                                } else if let Some(pc) = p_cont.as_mut() {
                                    pc.pad(abs_rel, mf, of)
                                } else {
                                    melee_types::PADStatus::zeroed()
                                }
                            })),
                        );

                        if let Some(mut od) = opp_driver_start {
                            sim.set_input(
                                opp_port,
                                InputScript::Driver(Box::new(move |rel, v: &SimView| {
                                    od.pad(s_rel + rel, v.fighters[opp_port], v.fighters[me_port])
                                })),
                            );
                            let left = remain_h.saturating_sub(s_rel);
                            step_with_settle(&mut sim, left, &mut tr, &mut last);
                        } else if opp_switch_at_react && bm_ref.is_some() {
                            let pre = react_f.saturating_sub(s_rel);
                            let mut oh = start_oh;
                            if pre > 0 {
                                sim.step_with(pre, |rel, v| {
                                    track_step(s_rel + rel, v, &mut tr, &mut last);
                                    if let (Some(bm), Some(mf), Some(of)) = (bm_ref, v.fighters[me_port], v.fighters[opp_port]) {
                                        let f = t_dec_f + (s_rel + rel) as i32;
                                        oh.observe_step(f, raw_stage, FighterInput::from(of), FighterInput::from(mf), &bm.act_v2_lut);
                                    }
                                    true
                                });
                            }
                            let bm = bm_ref.unwrap();
                            let mut od = PolicyDriver::new(bm, raw_stage, t_dec_f, r_opp, r_me, oh, None);
                            sim.set_input(
                                opp_port,
                                InputScript::Driver(Box::new(move |rel, v: &SimView| {
                                    let _ = v.rel;
                                    od.pad(react_f + rel, v.fighters[opp_port], v.fighters[me_port])
                                })),
                            );
                            let left = remain_h.saturating_sub(react_f);
                            step_with_settle(&mut sim, left, &mut tr, &mut last);
                        } else {
                            let left = remain_h.saturating_sub(s_rel);
                            step_with_settle(&mut sim, left, &mut tr, &mut last);
                        }
                        let _ = r_me;
                        (score(&last, idx), outcome(&start, &last, var_tag), tr)
                    };

                    let alt_res = match resolved_mode {
                        OppMode::Recorded | OppMode::Auto => {
                            let pm = make_player_mac(start_rel);
                            let pc = bmodel.as_ref().map(|bm| PolicyDriver::new(bm, raw_stage, out_t_dec, m.r_me, m.r_opp, start_mh, None));
                            let (w, outc, tr) = run_single_branch(&mut s, start_snap, start_rel, pm, pc, None, false);
                            AltOut {
                                act: a.act,
                                label: a.label.clone(),
                                win: w,
                                outcome: outc,
                                range: None,
                                confidence: "low",
                                skipped: None,
                                trace: tr,
                                opp_replies: Vec::new(),
                            }
                        }
                        OppMode::Policy => {
                            let pm = make_player_mac(start_rel);
                            let pc = bmodel.as_ref().map(|bm| PolicyDriver::new(bm, raw_stage, out_t_dec, m.r_me, m.r_opp, start_mh, None));
                            let (w, outc, tr) = run_single_branch(&mut s, start_snap, start_rel, pm, pc, None, true);
                            AltOut {
                                act: a.act,
                                label: a.label.clone(),
                                win: w,
                                outcome: outc,
                                range: None,
                                confidence: if parity_status == "approx" { "low" } else { "medium" },
                                skipped: None,
                                trace: tr,
                                opp_replies: Vec::new(),
                            }
                        }
                        OppMode::Ensemble => {
                            let bm = bmodel.as_ref().expect("ensemble needs behavior model");
                            let pre = react_f.saturating_sub(start_rel);
                            let mut pm_shared = make_player_mac(start_rel);
                            let mut pc_shared = PolicyDriver::new(bm, raw_stage, out_t_dec, m.r_me, m.r_opp, start_mh, None);
                            let mut oh_react = start_oh;
                            let mut tr_prefix = Vec::new();
                            let mut last_prefix = start;

                            // Step shared reaction prefix [t_dec + start_rel .. t_dec + react_f) ONCE.
                            let mut sim_pre = Sim::from_snapshot(&mut s, start_snap);
                            {
                                let pm_ptr = &mut pm_shared as *mut ActionMacro;
                                let pc_ptr = &mut pc_shared as *mut PolicyDriver<'_>;
                                sim_pre.set_input(
                                    me_port,
                                    InputScript::Driver(Box::new(move |rel, v: &SimView| {
                                        let abs_rel = start_rel + rel;
                                        let mf = v.fighters[me_port];
                                        let of = v.fighters[opp_port];
                                        // SAFETY: `sim_pre` drops before `pm_shared`/`pc_shared` are accessed again.
                                        unsafe {
                                            if !(*pm_ptr).is_finished(abs_rel, mf) {
                                                (*pm_ptr).pad(abs_rel, mf, of)
                                            } else {
                                                (*pc_ptr).pad(abs_rel, mf, of)
                                            }
                                        }
                                    })),
                                );
                                if pre > 0 {
                                    sim_pre.step_with(pre, |rel, v| {
                                        track_step(start_rel + rel, v, &mut tr_prefix, &mut last_prefix);
                                        if let (Some(mf), Some(of)) = (v.fighters[me_port], v.fighters[opp_port]) {
                                            let f = out_t_dec + (start_rel + rel) as i32;
                                            oh_react.observe_step(f, raw_stage, FighterInput::from(of), FighterInput::from(mf), &bm.act_v2_lut);
                                        }
                                        true
                                    });
                                }
                            }

                            let opp_r = sim_pre.fighter(opp_port).unwrap_or(opp_dec);
                            let me_r = sim_pre.fighter(me_port).unwrap_or(me_dec);
                            let q_opp = BehaviorQuery {
                                frame: out_t_dec + react_f as i32,
                                raw_stage,
                                r_self: m.r_opp,
                                r_opp: m.r_me,
                                me: FighterInput::from(opp_r),
                                opp: FighterInput::from(me_r),
                                hist: oh_react.history_at(out_t_dec + react_f as i32),
                            };
                            let probs = bm.eval_maia(&q_opp).map(|x| x.1).unwrap_or([1.0 / N_ACT as f32; N_ACT]);
                            let top_k = if sim_macros::actionable(opp_r)
                                || sim_macros::is_ledge_action(opp_r.action)
                                || sim_macros::is_tumble_or_knockdown(opp_r)
                            {
                                let cands = sim_macros::top_k_legal_actions(&probs, opp_r, raw_stage, ENSEMBLE_K, ENSEMBLE_MIN_PROB);
                                if cands.is_empty() { vec![(-1, 1.0)] } else { cands }
                            } else {
                                vec![(-1, 1.0)]
                            };

                            let covered_mass: f32 = top_k
                                .iter()
                                .filter_map(|&(aid, _)| (aid >= 0).then(|| probs[aid as usize]))
                                .sum();

                            let react_split = if !no_prefix_share && !sim_pre.ended() && top_k.len() > 1 {
                                Some(sim_pre.save_split())
                            } else {
                                None
                            };
                            drop(sim_pre);

                            let mut w_sum = 0.0f32;
                            let mut wt_total = 0.0f32;
                            let mut min_d = f32::INFINITY;
                            let mut max_d = f32::NEG_INFINITY;
                            let mut rep_out = String::new();
                            let mut rep_tr = tr_prefix.clone();
                            let mut best_w_weight = -1.0f32;
                            let mut replies_out = Vec::new();
                            let bw = base_win.unwrap_or(0.5);

                            for &(opp_act, weight) in &top_k {
                                let forced = (opp_act >= 0).then_some(opp_act);
                                let (win_j, outc_j, tr_j) = if let Some(ref rsnap) = react_split {
                                    let od = PolicyDriver::new(bm, raw_stage, out_t_dec, m.r_opp, m.r_me, oh_react, forced);
                                    let (wj, oj, tj) = run_single_branch(
                                        &mut s,
                                        rsnap,
                                        react_f,
                                        pm_shared.clone(),
                                        Some(pc_shared.clone()),
                                        Some(od),
                                        false,
                                    );
                                    let mut full_tr = tr_prefix.clone();
                                    full_tr.extend(tj);
                                    (wj, oj, full_tr)
                                } else {
                                    // Unshared path (or single branch): replay from `start_snap`, switching opponent at `react_f`.
                                    let mut sim = Sim::from_snapshot(&mut s, start_snap);
                                    let mut last = start;
                                    let mut tr = Vec::new();
                                    let mut pm = make_player_mac(start_rel);
                                    let mut pc = PolicyDriver::new(bm, raw_stage, out_t_dec, m.r_me, m.r_opp, start_mh, None);
                                    sim.set_input(
                                        me_port,
                                        InputScript::Driver(Box::new(move |rel, v: &SimView| {
                                            let abs_rel = start_rel + rel;
                                            let mf = v.fighters[me_port];
                                            let of = v.fighters[opp_port];
                                            if !pm.is_finished(abs_rel, mf) {
                                                pm.pad(abs_rel, mf, of)
                                            } else {
                                                pc.pad(abs_rel, mf, of)
                                            }
                                        })),
                                    );
                                    if pre > 0 {
                                        sim.step_with(pre, |rel, v| {
                                            track_step(start_rel + rel, v, &mut tr, &mut last);
                                            true
                                        });
                                    }
                                    let mut od = PolicyDriver::new(bm, raw_stage, out_t_dec, m.r_opp, m.r_me, oh_react, forced);
                                    sim.set_input(
                                        opp_port,
                                        InputScript::Driver(Box::new(move |rel, v: &SimView| {
                                            od.pad(react_f + rel, v.fighters[opp_port], v.fighters[me_port])
                                        })),
                                    );
                                    let left = remain_h.saturating_sub(react_f);
                                    step_with_settle(&mut sim, left, &mut tr, &mut last);
                                    (score(&last, idx), outcome(&start, &last, var_tag), tr)
                                };

                                if let Some(wj) = win_j {
                                    w_sum += weight * wj;
                                    wt_total += weight;
                                    let dj = wj - bw;
                                    min_d = min_d.min(dj);
                                    max_d = max_d.max(dj);
                                    if opp_act >= 0 {
                                        replies_out.push(OppReplyOut { act_id: opp_act, weight, win_pct: wj, delta_win_pct: dj });
                                    }
                                    if weight > best_w_weight {
                                        best_w_weight = weight;
                                        rep_out = outc_j;
                                        rep_tr = tr_j;
                                    }
                                }
                            }

                            let final_win = (wt_total > 0.0).then(|| w_sum / wt_total);
                            let range = (min_d.is_finite() && max_d.is_finite()).then_some([min_d, max_d]);
                            let conf = if parity_status == "approx" {
                                "low"
                            } else if let Some([lo, hi]) = range {
                                let spread = hi - lo;
                                if spread <= 0.10 && covered_mass >= 0.50 {
                                    "high"
                                } else if spread <= 0.22 {
                                    "medium"
                                } else {
                                    "low"
                                }
                            } else {
                                "low"
                            };
                            AltOut {
                                act: a.act,
                                label: a.label.clone(),
                                win: final_win,
                                outcome: if rep_out.is_empty() { "unknown".into() } else { rep_out },
                                range,
                                confidence: conf,
                                skipped: None,
                                trace: rep_tr,
                                opp_replies: replies_out,
                            }
                        }
                    };

                    let take = match &best_alt {
                        None => true,
                        Some(prev) => alt_res.win.unwrap_or(-1.0) > prev.win.unwrap_or(-1.0),
                    };
                    if take {
                        best_alt = Some(alt_res);
                    }
                }

                if let Some(best) = best_alt {
                    eprintln!(
                        "melee cf:   alt {} {}: win {:?} ({}); actions {:?}",
                        best.act,
                        best.label,
                        best.win,
                        best.outcome,
                        &best.trace[..best.trace.len().min(16)]
                    );
                    alts.push(best);
                }
            }

            drop(s);
            crate::slpcheck::CPU_AI_PORTS.store(0, std::sync::atomic::Ordering::Relaxed);
            crate::slpcheck::set_reseed_pre(true);
        }

        let dt = t0.elapsed().as_secs_f64();
        times.push(dt);
        eprintln!("melee cf: moment {} (t_dec={out_t_dec}, {parity_status}): {:.1} ms", m.frame, dt * 1e3);
        if moments.len() >= 20 && (m_i + 1) % 50 == 0 {
            log_mem(&format!("m{}", m_i + 1));
        }

        let mut o = String::new();
        o += &format!(
            "    {{\"replay_id\": {}, \"frame\": {}, \"player_idx\": {idx}, \"t_dec\": {out_t_dec}, \"horizon_frames\": {horizon}, \"opponent_mode\": {}, ",
            jstr(&rid),
            m.frame,
            jstr(resolved_mode.as_str())
        );
        if parity_status == "diverged_skip" {
            let why = if sync_mode == SyncMode::Tolerant {
                tol_skip_reason
                    .clone()
                    .unwrap_or_else(|| "the moment is past the replay's end".into())
            } else {
                match &strict_div {
                    Some((f, b)) => format!("the replay went out of sync at frame {f} ({b})"),
                    None => "the moment is past the replay's end".into(),
                }
            };
            o += &format!("\"parity_status\": \"diverged_skip\", \"note\": {}, \"alternatives\": []}}", jstr(&why));
        } else {
            let bw = base_win.unwrap_or(f32::NAN);
            o += &format!(
                "\"parity_status\": {}, \"sim_ms\": {:.1}, \"baseline\": {{\"win_pct\": {:.4}, \"outcome\": {}}}, \"alternatives\": [",
                jstr(parity_status),
                dt * 1e3,
                bw,
                jstr(&base_out)
            );
            let mut first = true;
            for a in &alts {
                if !first {
                    o += ", ";
                }
                first = false;
                match (a.skipped, a.win) {
                    (None, Some(w)) if bw.is_finite() => {
                        o += &format!(
                            "{{\"act_id\": {}, \"label\": {}, \"win_pct\": {:.4}, \"delta_win_pct\": {:.4}, \"outcome\": {}, \"confidence\": {}",
                            a.act,
                            jstr(&a.label),
                            w,
                            w - bw,
                            jstr(&a.outcome),
                            jstr(a.confidence)
                        );
                        if let Some([lo, hi]) = a.range {
                            o += &format!(", \"range\": [{lo:.4}, {hi:.4}]");
                        }
                        if !a.opp_replies.is_empty() {
                            o += ", \"opp_replies\": [";
                            for (ri, r) in a.opp_replies.iter().enumerate() {
                                if ri > 0 {
                                    o += ", ";
                                }
                                o += &format!(
                                    "{{\"act_id\": {}, \"weight\": {:.3}, \"win_pct\": {:.4}, \"delta_win_pct\": {:.4}}}",
                                    r.act_id, r.weight, r.win_pct, r.delta_win_pct
                                );
                            }
                            o += "]";
                        }
                        o += &format!(", \"actions\": {:?}}}", &a.trace[..a.trace.len().min(12)]);
                    }
                    (why, _) => {
                        o += &format!("{{\"act_id\": {}, \"label\": {}, \"skipped\": {}}}", a.act, jstr(&a.label), jstr(why.unwrap_or("not scored")));
                    }
                }
            }
            o += "]}";
        }
        entries.push(o);
    }

    log_mem("end");
    eprintln!(
        "melee cf: max replay drift observed: pos={max_pos_err:.4} pct={max_pct_err:.4}, arena_misuse={}",
        melee_engine::arena::misuse_count()
    );
    let gen = format!("melee cf {} (M2: native behavior model, unrated board-state win%)", melee_core::VERSION);
    let txt = format!(
        "{{\n  \"format\": \"GMCF\", \"version\": 1, \"fake\": false, \"generator\": {},\n  \"moments\": [\n{}\n  ]\n}}\n",
        jstr(&gen),
        entries.join(",\n")
    );
    if let Err(er) = std::fs::write(&out, txt) {
        eprintln!("melee cf: {out}: {er}");
        return ExitCode::FAILURE;
    }
    let mean = if times.is_empty() { 0.0 } else { times.iter().sum::<f64>() / times.len() as f64 };
    eprintln!(
        "melee cf: {} moments written to CF.json, {:.1} ms per moment (sim), {:.2} s total",
        times.len(),
        mean * 1e3,
        t_all.elapsed().as_secs_f64()
    );
    ExitCode::SUCCESS
}
