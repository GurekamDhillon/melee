# Regression replay set (2026-11-27)

A fixed list of ~1,550 replays to run after every engine change, about 15 minutes at 8 jobs, instead of the full
12,265-file corpus (~90 minutes, a third of it pre-3.0 files that cannot be scored). Fresh Lunar batches are for
finding new problems (a new Slippi release, a stage, a matchup); this set is for proving a fix and catching a
regression on the same files every time. New failures found in fresh batches get added.

- Build: `python -I tools/rust-port/replayset/regress.py` -> `scratch/replayset/regress.tsv` (not committed: it
  names replay files). Inputs: the full sweep's re-scored rows and the 3.20.0 batch's scores.
- Run: `LIST="E:/Projects/Melee Workspace/scratch/replayset/regress.tsv" MELEE_EXE=... JOBS=8
  bash tools/rust-port/slippi/hard_desync_sweep.sh OUT_DIR`, then compare OUT_DIR/rows.csv with the previous run.
- Contents (a replay can be in several groups): every replay that ever failed (272); all of the owner's online
  games (hero, 428); the external set (125); every 3.20.0 replay (236); high risk, capped per tag: characters with
  a second entity or transform, random specials or items, unusual hurtboxes (375), stages with randomness (120)
  and every non-tournament stage (29), more than two players (44), teams (30), the longest games (30); a baseline
  of up to 8 matching games per Slippi version x stage (210); 60 pre-3.0 games for the old format paths.

## Replay tiers (owner, 2026-11-27)

- **Tier 1, must match exactly:** Slippi 3.x replays (current era 3.17-3.20 first) and every replay recorded from now
  on, by Slippi or by us. Sweep counts, the endgame score and fix work count tier 1 only.
- **Tier 2, pinned:** pre-3.0 replays (the scorer's `old`: Post-Frame taken mid-frame, not exactly checkable) and odd
  old Gecko variants. They stay in the set as "must not get worse": a tier-2 replay that changes from match to
  diverged still blocks a merge, but a tier-2 divergence is not opened as fix work unless the owner asks.
- A row counts as hard only when `first_hard` is numeric (`old`, `gap`, `error` are scorer markers; referee.md 10.4).
- Playback routing: pre-3.0 replays are candidates for the original-code player (Hero's static recomp) in his
  launcher; that routing is his launcher's side.

Scorer (`tools/rust-port/slippi/hard_desync.py`) results that are not desyncs: `old` (Slippi < 3.0: Post-Frame
taken mid-frame), `gap` (the replay is missing frames, e.g. lunar2 ...6325d9385: 5267-8149), `error` (unreadable).
It scores only finalized frames (Frame Bookend) and compares like with like for Zelda/Sheik and a dead Nana.

## rec1128: our own recordings of missing content (2026-11-28, branch port/recordings)

37 matches recorded in the Dolphin oracle (covtest `record.py`, vanilla rules + Slippi's codes, CPU 9 vs CPU 9, 2-4
minutes), covering what no replay set had (notes/coverage-map.md section 5): the 11 never-seen stages (Kongo Jungle,
Brinstar, Japes, Green Greens, Fourside, MK2, Venom, Icicle, Flat Zone, Yoshi's N64, Kongo N64), items on at very high
frequency on each legal stage (Poke Balls and their Pokemon, containers, shells, Ray Gun, Super Scope, ...), and Kirby
against the 18 characters whose copy makes an item (17 of 18 recordings show the Kirby copy item kind; Yoshi's copy
left no item). Generate: `gen_matches.py OUT.jsonl --sets rec1128`; `gecko_boot.py` now takes optional `item_freq` and
`item_mask` (the mask bit order is NOT ItemKind: a `1 << 0x22` mask still spawned containers and no Poke Ball, so the
Pokemon match uses the full set; its recording `rec_mario9-pikachu9_ps_pokeball` is kept as an items match).
Replays live in `_build/replays/recorded-2026-11-28/` (never committed); the list is `scratch/replayset/recorded-1128.tsv`
(`set relpath sha256 status reasons`, status = the 2026-11-28 slpcheck result). Add to the regression set with
`tail -n +2 recorded-1128.tsv >> regress.tsv`; `rec1128` is in the DIRS maps of regress.py and hard_desync_sweep.sh.
Tier 1. Result at 60a2779af: 31 match, 5 diverged, 1 engine crash (access violation, the Poke Ball-mask items match).

### rec1128 triage (2026-11-28, port/recfix)
Oracle re-run on all six (`oracle.sh --at <slpcheck frame> --window 6`, two Dolphin runs with their own user dirs; both
runs agree on all six, so Dolphin nondeterminism is ruled out). The oracle's earlier first NHV1 difference in the CPU block
(`cpu.lstick` (-112, 96/-96/32) vs (0, 0), `cpu.x18` = 18) in kongo, ps_items, ys_items and greens is the known
behaviour-18 stick (`ftCo_800AC5A0`, retail reads an uninitialised register; slpcheck.md Nov 16): slpcheck feeds a CPU
slot its recorded pads, so the AI's own stick never reaches the sim. The real starts were later:
- **pokeball** crash: `ftCo_800A648C` (closest monster-class item, Pokemon included) was ported returning `i32`, so
  `cpu.x50` held a truncated, sign-extended native `Item*`; `ftCo_800B8A9C` -> `ftCo_800B5AB0` read through it. Fixed
  (returns `*mut Item`). Its later divergence (727 hitlag) was slpcheck not applying the Game Start item mask
  (`StartMeleeRules.x20`, Game Start 0x20..0x27): a Box where the console spawned a Capsule at 77. Now applied. Match.
- **ps_items** 4196: the engine seam for `gw_Mex_OnReapplyAttrDispatch` (`ftCo_800D105C`) passed no vanilla, so
  `ftKindCalcIndiviParamTable[kind]` (`ftXx_Init_LoadSpecialAttrs`) never ran and `ftCo_800D0CBC` compounded its in-place
  scale of `x2D0->x14` (Kirby / Jigglypuff multi-jump impulses): Puff's jump got 10.23 where the console's was 5.115. Match.
- **kongo** 2015: the barrel's anim rate (Ground+0xE8) was written / stepped / read through `u.kongo`, `u.kongo2` and
  `u.kongo3`, three different native words: the rate read 0 and the barrel never moved (Fox in BarrelWait at the rest
  position). One view (kongo3). Match.
- **pokemon** 1832 and **ys_items** 1828: recording artifact. A Star / Screen KO (DeadUpFall 6 / DeadUpFallHitCamera 7),
  whose position the draw callback writes; the recording (and the playback) show `pos_delta` 0 and the previous position,
  then a double step: a skipped render. None of the 37 rec1128 recordings carries Slippi's pacing codes (half-VB or
  polling drift, dolphin-oracle.md round 3). pokemon's hard desync at 3047 is downstream of that, not proven.
- **greens** 7074 (p2 percent): recording artifact. The Dolphin playback (both runs) and the engine both give Falcon 1%
  at 7074; only the recording's Post-Frame has 0.
Re-record the set with the drift / half-VB codes in `gecko_boot.py` before using these four as tier-1 evidence.

### rec1128 re-recorded with Slippi's pacing codes (2026-11-29, port/recpacing)
`record.py` now records with the pacing codes real Slippi Dolphin enables by default (`--pacing slippi`, the default;
dolphin-oracle.md "Recorder pacing"). All 37 matches were re-recorded from the same configs (`gen_matches.py --sets
rec1128`, plus the pokeball config: the pokemon config with `item_mask` 1 << 0x22). A CPU match is not the same game
twice (the run's timing differs), so a new file is a new game of the same content, not a re-take of the old one.
New files sit beside the old ones in `_build/replays/recorded-2026-11-28/` as `<id>_pacing.slp`; the old ones are
kept. `regress.tsv`'s 37 rec1128 rows now point at the new files (tag `pacing`; backup
`regress.tsv.bak-pre-recpacing-20261129`), and `scratch/replayset/recorded-1128-pacing.tsv` lists old -> new with
both sha256s and the new result.

The three artifact cases, rust-port fd090ab7e (`hard_desync_sweep.sh`, status / first_divergence / first_hard):

| match | old (no pacing) | new (pacing) |
|---|---|---|
| pokemon | diverged / 1832 / **3047** | match |
| ys_items | diverged / 1828 / - | match |
| greens | diverged / 7074 / - | match |

Whole set at fd090ab7e: old 34 match, 3 diverged (the three above; one hard, pokemon 3047). New 33 match, 4 diverged,
all four hard:

| new match | first_divergence (field) | first_hard |
|---|---|---|
| kirby9-fox9_ps_copy | 4282 (p1 y, 0.0001 vs 0.0074) | 4330 |
| mario9-pikachu9_ps_pokeball | 2997 (p1 action 92 vs 44) | 2998 |
| marth9-jigglypuff9_ps_items | 5412 (p1 action 94 vs 128) | 5442 |
| yoshi9-ness9_fd_items | 10600 (p2 percent 92.47 vs 91.47) | 10718 |

Every other row matches in both (kongo, ps_items and pokeball, the 2026-11-28 engine bugs, already match on the old
files at fd090ab7e).

Oracle on the four (`oracle.sh --at <slpcheck frame> --window 6`, playback now with the replay's pacing codes,
replay_codes.py):
- **yoshi9-ness9_fd_items** 10600: **recording console only**, like greens before. Both Dolphin runs agree, and playback
  gives s2 (Ness) `dmg.x1830_percent` 92.47 at 10600, the engine's value; only the recorded Post-Frame has 91.47 (one
  1% offscreen tick fewer). The only new NHV1 differences there are `x2188` (the render-side screen position's known
  sampling offset). So pacing removed the skipped renders, but a recording-only 1% tick still happens; its hard at
  10718 is downstream. Not explained yet.
- **kirby9-fox9_ps_copy** 4282: **engine candidate** (Pokemon Stadium). Both Dolphin runs agree to 7560, and playback
  equals the recording: p1 (Kirby) lands on floor line 20 at y 0.0073915552 (`coll_data.floor.index` 20, flags 2);
  the engine stays on line 34 at y 0.0001.
- **marth9-jigglypuff9_ps_items** 5412: **engine candidate** (Pokemon Stadium, items). The Dolphin runs agree. Playback
  and the engine part at 5408 (a float-sized `coll_data.desired_ecb.left.y` difference, 8.400452 vs 8.40054), then
  s0's anim at 5411 (6 in Rust, 2 in Dolphin).
- **mario9-pikachu9_ps_pokeball** 2997: **engine candidate, oracle weak** (Pokemon Stadium, Poke Ball mask). The two
  Dolphin runs disagree from 2618 (hash, seed, items). At 2997 s0's anim is 78 in Rust and 46 in playback. Item 3's
  ECB / nudge already differ in the window.
Three of the four are on Pokemon Stadium (the old PS rows match at fd090ab7e). These are new games, not re-takes of
the old ones, so they are new coverage and not regressions. Next: the PS floor line at 4282 (kirby9-fox9_ps_copy) is
the cleanest lead.
