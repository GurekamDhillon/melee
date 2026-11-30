# Slippi feel: what a Slippi Dolphin player notices in our online flow

Nov 29 audit (lane `port/slippifeel`). The references are Slippi's asm (`_build/slippi-src/ssbm-asm/Online/...`),
Ishiiruka's `EXI_DeviceSlippi.cpp` (time sync, read through WebFetch), and Hero's port
(`scratch/ext/melee-unlocked/sourceport/game/shim/mu_slippi_*.c`, read for behaviour only). The evidence is the
owner's play log (`scratch/slippiplay/melee-slippi.log`, Nov 29; no tags or codes are quoted here). Paths below are
relative to `rust/`.

Noticeability: **high** = every session, **med** = most sessions or a clear moment, **low** = only some players notice.
Fix sizes: **S** < 1 day, **M** 1-3 days, **L** a week or more.

## Fixed in this lane

| # | Item | Commit |
|---|------|--------|
| 1 | A disconnect "chirp" played on every return to the CSS within a set. The panel's sound edges were process statics carried over from the last select (locked in and connected), so the new select's first frame looked like "lock-in lost". Slippi zeroes its CSS data table on every load (SceneLoadCSS). We now reset them in `css_prep`, and a real leave still plays the sound. | `Online select: no disconnect chirp ...` |
| 2 | The header said "Slippi Unranked". Slippi says "Unranked Mode" (LoadCSSText `%s Mode`). | `... panel header reads "<mode> Mode"` |
| 3 | Pressing Z did nothing while searching, connecting, or on an error. Slippi cleans up and stays on the CSS, idle, with the prompts "Press Z to cancel" and "Press Z to clear error". B still goes back to the online menu. | `... Z cancels a search or clears an error` |
| 4 | Our connect code showed in every mode. Slippi shows it in Direct only. | `... connect code shows in Direct only` |
| 5 | A "plip" played on every L/R press on the online CSS. This was the 1P CSS's C-stick toggle (`gm_CStickSmashTargetTest` plus a move sound) firing for the event-style door (match type 0xE). It is not in the decomp's CSS or Slippi's. It is not a sync risk: the flag is read only behind `gm_IsCurrently1PMode` (`melee_fighter/src/tu/fighter.rs` procInput and `melee_world/src/tu/camera.rs`), so an online VS match never reads it. | `... no C-stick toggle sound on L / R` |
| 6 | New FPS and ping readout at the top left, like Dolphin's OSD: "FPS: 60" plus "Ping: 42 ms" online. It is on by default in online matches and off offline. Ctrl+F toggles it, and the choice is saved in settings.cfg (`perf_overlay_online`, `perf_overlay_offline`; `MELEE_PERF_OVERLAY_*` overrides). Ctrl+F was unbound. Plain F is the X button in the default keyboard preset, but the Ctrl+F press never reaches the pads. | `FPS / ping readout ...` |

## Ranked list (still open)

| Rank | Area | What Slippi does | What we do | Noticeable | Where | Fix |
|---|---|---|---|---|---|---|
| 1 | **VS splash between CSS and match** (owner item) | See the section below. Unranked and Direct go CSS -> splash -> VS; Ranked goes CSS -> game prep -> splash -> VS. | No splash. `css_decide` goes to `GM_MENU` and the match window starts the match. The "Waiting for opponent..." black wait screen covers the ~2.5 s start hold. | high | `melee_modes/src/tu/slippi_css.rs` `css_decide`, `STATES`; `melee/src/retail_flow.rs` `WaitScreen` | L (build plan below; owner sees it first) |
| 2 | **Lag against some opponents** (owner item) | Halts on the rollback limit like we do, but its time sync is smoother (see below). | The old time-sync rule against Slippi peers. | high when it happens | `melee_net/src/time_sync.rs` | recommendation only (below) |
| 3 | **Results screen when the set cannot go on** | Unranked and Direct never show results (`VSSceneDecide` goes straight back to the CSS; only Party goes to results). | A set that goes on skips results (`slippi_set_back`). When it cannot go on (the link dropped, the opponent left during the game), the Unranked fallback plays the game's Results scene (`MELEE_SLIPPI_AFTER`, retail_flow.rs ~599, browser.rs `slippi_after_back`). The log shows results lasting 4 s, then 34 s while the owner idled. | med | `melee/src/retail_flow.rs` ~596-605, `melee/src/browser.rs` `slippi_after_back` | S-M: send the fallback through `slippi_back_inprocess` with `MELEE_SLIPPI_BACK`, skipping results. Menu flow only. Check the .slp end and link close first, because they run at match end. |
| 4 | **No in-game "Disconnected" moment** | A red "DISCONNECTED" HUD line and the error sound (3), then the GAME! think for 90 frames (30 if you left), then the CSS with the error panel. | The match ends at once on a peer drop. The status line and overlay show "DISCONNECTED" on the CSS. There is no in-game text, no sound, and no hold. | med | `melee/src/play_net.rs` ~2213-2224 and ~2420-2455; `melee/src/retail_flow.rs` ~535-547 | M. Display, sound, and end-flow timing only. Keep the end frame the .slp and compare logic use. |
| 5 | **Post-game linger** | GAME! think, then the CSS on the next scene change. | `slippi_linger_ms` waits 1500 ms after the end, plus `linger = 90` frames. That is about 3 s before the CSS, plus one 17-55 ms tick at `match->select`. | med | `melee/src/play_net.rs` ~2453 and ~2513; `melee/src/retail_flow.rs` ~549 | S, but it touches when the link is let go. Shorten only after checking that the peer's last frames and the .slp end are still in. |
| 6 | **Audio latency** | Dolphin's default backend latency is roughly 20-40 ms in practice (unverified for the owner's setup). | In fights the cushion is 60 ms (`DriverConfig::from_env` default of 12 sub-frames), measuring 66-75 ms (up to 80). Outside fights it is deliberately 160 ms (`LOAD_CUSHION_MS`). Even at 60 ms the log has one underrun event per session at a stall or close: 3471, 1878 and 41140 frames. | med | `melee_audio/src/output.rs` ~723-760; `melee/src/audio.rs` ~346 | S, host-only: a lower in-fight default (30-40 ms) or a settings toggle. **Not changed:** the owner's machine already underruns at 60 ms, and a lower cushion trades latency for crackle. Needs his ear first (`MELEE_AUDIO_LATENCY_MS=35` to try). |
| 7 | **Chat** | D-pad chat on the CSS (SlippiCSS.dat), with the "Use D-Pad to Chat" line. | Not ported. | med | `slippi_css.rs` header; Hero `mu_slippi_chat.c` | L (Hero's native form is 1000 lines; needs SlippiCSS.dat art loading) |
| 8 | **Ranked, Teams, Party** | Full modes. | Ranked is greyed, and Teams and Party are absent (`slippi_online.rs` `row_unlocked`). | high for ranked players | `melee_modes/src/tu/slippi_online.rs` | L (protocol, rating, game prep) |
| 9 | **Delay setting and "Delay: Nf"** | User delay of 1-9 (default 2), shown in the in-game HUD (InitInGame). | Fixed at 2 for Slippi matches, with no user setting and no in-game delay line. | low-med | `melee/src/slippi_np.rs` ~557, `melee/src/play_net.rs` ~1357 | The HUD line is S (display). The setting is M and changes netcode timing (owner decides). |
| 10 | **Opponent-left sound** | A drop on the CSS shows as an error (sound 3) with the server's text. | Idle with "Opponent left" and the "back" sound (0). This follows Hero's rule. | low | `slippi_css.rs` `sound_edge`, `slippi_css_host.rs` ~168 | S if wanted; kept as is for now (Hero parity) |
| 11 | **Character announcer on the splash** | PlayOpponentCharAnnouncer says the opponent's character. | No splash, so no announcer. | low-med | part of item 1 | with item 1 |
| 12 | **"A new version has been released" error** | The server's text plus "Press Z to clear error". | The same text (now with Z). Nothing tells the player that our app is not the one to update. | low | `slippi_css.rs` `wrap_error` | S: a line under it saying the Slippi service reports a new version |

Already the same as Slippi: one Start searches and locks in; no unselect or colour change once locked; hold Z to
disconnect; the loser picks the stage in Direct; the online stage set; LRAS (L+R+A+Start) client pause and
no-contest; pause off in Unranked and on in Direct. A+B+X+Y+Start does nothing special in either; Slippi's online asm
has no hook for it, and our engine has no soft reset (`melee_engine/src/engine.rs` ~145).

## Item 1: the VS splash

What Slippi Dolphin shows (`Online/Slippi Online Scene/main.asm` minor table, `Menus/VSScreen/*`):

- **Unranked and Direct:** `CSSSceneDecide` calls `SplashSceneInit` (copies the negotiated match into the VS data)
  and sets the next minor to the splash: the game's Classic-mode "versus" splash (common minor 0x20,
  `SceneLoad_ClassicModeSplash`). In Direct, the loser goes to the SSS first and then to the splash. The splash
  shows:
  - the fighters posed with their Classic intro motions, the local player's side on the left;
  - Slippi's text overlay (InitVsSplash): each player's name, coloured by port or team, on the left and right,
    and the stage name in the middle (CheckAltStageName). The game's own stage preview and "stage N" lettering
    are hidden (HideAllJObjs, HideLetterJObjs, SkipStageNumberShow);
  - the announcer calling the opponent's character (PlayOpponentCharAnnouncer).

  When it ends, `SplashSceneDecide` goes to the VS match. Its length is the game's Classic splash timing, about
  2-3 s, during which both sides load.
- **Ranked:** CSS -> the game-prep scene (minor 5, common 0x50: set score, game N of 3, tie-breaks), then the
  same splash, then VS.
- After the match: Unranked and Direct go straight back to the CSS (no results). Party goes to results.

What we show: the CSS lock-in, then the match window's black "Waiting for opponent..." / "Opponent is loading..."
wait screen while the start is held for the peer's first inputs (log: start hold of 135-160 ticks, about 2.5 s,
against Slippi Dolphin), then the match. The wait screen fills the same time the peer spends on its splash.

Build plan (L, display and sound only):

1. **Splash state in the online major.** Add a third `STATES` entry in `slippi_css.rs` (state 2, the Classic splash
   minor, `GS_*` for 0x20) between `css_decide` and the match handoff. It runs while the host's session waits.
   Hero's `mu_slippi_menu.c` `splash_prep` (lines ~758-830) shows the intro-data layout to fill: sides, fighters,
   colours, and the empty-place value for unknown characters. Our `gmclassic.rs` (`gmClassicIntroDataBuffer`,
   `gmClassic_801B3500`) and `gm_186E.rs` already have the scene.
2. **The overlay:** names left and right, plus the stage name, using the online select's SIS text path
   (`slippi_css.rs` `text_think`), with the stage-name strings the game already has (SdMsgBox). Hide the stage
   preview joints as Slippi does.
3. **The announcer:** the game's own character call for the opponent's fighter.
4. **Timing:** the match handoff (`GO` -> `slippi_css_host` handoff -> `play_net`) must not wait on the splash.
   Either start the link handoff at lock-in as now and let the splash run during the start hold (the hold already
   waits about 2.5 s for Dolphin), or end the splash early when the peer's first inputs arrive. No change to the
   start sync or the wire.
5. **Checks:** loopback menu pair (`tools/rust-port/slippi/menu_direct_pair.sh`, `menu_rematch_three.sh`): same
   hashes and .slp, start hold no longer than now, plus splash screenshots for the owner at 720p and 1080p.

Risk: the splash builds fighter models (Classic intro motions). Hero hit a crash for characters without intro
motion (mod fighters), so empty places must be handled. Estimate 3-5 days.

## Item 2: the "most laggy games" (owner, Nov 29, log from line ~13282)

Evidence (one opponent, three games):

| game | stalls (ticks) | rollbacks (max depth) | input arrived | time sync | start hold |
|---|---|---|---|---|---|
| A | 95 | 115 (7) | -2.94 frames | held 15, advanced 0 (old rule) | 40 ticks |
| B | 44, up to 117 ms each | 40 (7) | -1.92 | | 144 |
| C (another opponent) | 38 in 2244 frames | 8 (3) | -1.64 | | 155 |
| earlier 4 games | 0 | 5-26 (1-3) | -1.0 | held 6-7 | 135-161 |

- Nearly every stall reads "no peer input within the rollback window; lag 8 frames past the newest confirmed
  (max 7)". Ping at stall end varies from 47 to 104 ms, against a steady 48-50 ms.
- Our own ticks were fine (1-3 ticks over 16 ms per game).

How the numbers are made:

- "input arrived X frames after due" is the mean of `local frame - confirmed frame` at the moment each peer
  input arrives (`melee_net/src/session.rs` ~669). Negative means the peer's inputs arrive before we reach their
  frame.
  - At -1.0 and 50 ms ping (delay 2), the clocks are about level.
  - At -2.94, the peer runs about 2 frames **ahead** of us on average.
- The stall line's lag is `local frame - newest confirmed` during the stall (session.rs ~1080-1120). It hits the
  limit (8 > `maxb` 7) only when the peer's input stream stops for about 8+ frames.

Verdict: **a jittery peer or path, which Slippi Dolphin would also stutter on.** The mean says the peer was ahead,
not late, so we were not running ahead and then freezing. The stalls are gaps in the peer's input stream of about
130-200 ms: their sends or the network path stopped in bursts, and the ping spikes line up with the stalls.
Ishiiruka halts on exactly the same condition: in `prepareOpponentInputs`, the remote's latest frame must be at
least `frame - ROLLBACK_MAX_FRAMES`, otherwise "Halting for one frame due to rollback limit". Slippi Dolphin
facing this peer would have frozen at the same moments.

What Slippi does differently, and what is left on the table:

1. **Ahead-side skips.**
   - Ishiiruka `shouldSkipOnlineFrame` checks every 30 frames. Up to frame 120, it skips up to 5 frames at an
     offset over 10 ms.
   - **After frame 120, it skips at most 1 frame, and only at an offset over 43.4 ms** (2 frames plus 10 ms).
   - Our old rule holds up to 5 frames at any offset over 10 ms for the whole match. Game A's 15 held frames are
     visible hitches that Slippi would have smoothed or skipped, and with a jittery ping the offset estimate is
     noisy, so some holds were likely spurious (the mean says we were behind).
2. **Behind-side catch-up.** Ishiiruka `shouldAdvanceOnlineFrame` advances up to 3 frames, one every 5th frame,
   after frame 120 at an offset below -26.7 ms. The old rule has none, so we stayed about 2 frames behind all game.
   Being behind is not the stall cause (it gives us more cushion), but the peer's Dolphin, seeing itself ahead,
   skips frames, and those skips are pauses in its input stream.
3. **Continuous speed nudge.** Ishiiruka also adjusts emulation speed: outside -250..8000 us offset, it runs up to
   1 % faster when behind or 0.5 % slower when ahead. That keeps the two clocks together without visible holds. We
   have no equivalent.

Recommendation (owner decides; no time-sync change was made here):

- **Step 1 (safe, logging only).** Log each 30-frame offset check (offset us, rtt, hold or advance taken) for
  Slippi-wire matches, so the next laggy set shows whether the estimate said "ahead" while the arrival mean said
  "behind". Display or log only.
- **Step 2.** Make the old rule's mid-match hold match Ishiiruka: after frame 120, hold at most 1 frame, and only
  above 43.4 ms. This is what `hold_frames` (the new rule) already does for the hold side, without enabling the
  new rule's catch-up.
  - Risk: the new rule as a whole once coincided with an instant HARD desync against a real Slippi player (the
    `time_sync.rs` header: Dream Land, online frame 125). That desync was never shown to be caused by the hold
    change, and holds only change local pacing (no wire or sim change).
  - Test it against the local mainline Dolphin (`np_dolphin_pair*.sh`), then in ≤2 unranked real-person
    sessions.
- **Step 3 (later).** The 0.5-1 % tick-clock nudge (host pacing in `melee_platform` `clock.advance`). It is purely
  local timing, but it changes frame pacing, which the zero-lag and no-interpolation rules care about.

Neither step removes the stalls against a peer whose input stream stops for 150 ms. Those happen on Slippi Dolphin
too.

## Checks for this lane

- `RELEASE=1 tools/rust-port/gate.sh`: all ok. Goldens 4/4 at their recorded counts, synctest, the audio mix hash,
  sfx, baselines, lints, snapguard.
- `cargo check -p melee --features real-net`: ok.
- Chirp proof: `tools/rust-port/slippi/menu_rematch_three.sh OUT --a-quits 400` (loopback, mock matchmaking, test
  identities). PASS.
  - Three rematch selects per side took the live link ("panel: connection 0 -> 4"), with **0 panel sounds**.
  - A left on game 4's select. B logged `online css: panel: sound 0 (connection 4 -> 0, ...)` once.
  - Per-side `MELEE_SFX_LOG` files sit beside the logs.
- Readout crops: four short loopback `play --netplay` pairs (4:3 and widescreen, 1280- and 1920-wide windows,
  before = `MELEE_PERF_OVERLAY_ONLINE=0`). The shots are of the render target (1280x960, 1707x960, 1920x1440,
  2560x1440), and the panel scales with height (`overlay::layout`, one 8x8 cell per 480 lines). The crops are in
  `scratch/slippifeel/crops-{720,1080}.png` and are not committed.

## Round 3: who owns a search (Nov 29)

The review's four findings, each fixed in its own commit, with a test:

| # | Finding | Fix | Test |
|---|---------|-----|------|
| 4 | `slippi_np::HOLD` (`Mutex<Option<PortHold>>`), `room_keeper::KEEPER`, and in melee_modes `slippi_css::ONLINE` / `USER` and `slippi_online::CODE_DONE` were plain statics in game crates, which a rollback load rewinds (`snapmask`: every melee* crate but the four host crates). A host thread writing one while a match's snapshots were alive would get an old heap header back: a double free. This predates the slippifeel work. The normal flow never triggers it, but a late search thread could. | The first two are now `SysStatic`. The melee_modes ones keep their text inline (`Text`, no heap) in a `HostCell`: a pointer set once at start to a `Mutex` off the image. `rbstatics_lint.py` now sees this class: it names Arc, Rc and JoinHandle, follows struct fields for locked values, and scans `tu/slippi_*.rs`. | `shared_text_is_inline_and_cut_on_a_boundary`; the lint flags all five on the old tree |
| 1 | `Paired.hold` was a number with no drop. A matched `Paired` dropped unlinked (the cancel drain, a late Blend result, a timeout, an `Err` after the STUN) leaked the port. | `HoldRef` owns the hold. A drop or `release()` lets it go, its own only. `PortHold` joins its thread on drop. | `slippi_np::hold_tests` (3) |
| 2 | The search lock was let go after matchmaking, so link and lock_in, with their unchecked panel writes, ran beside the next search. The 8 s bind retry ignored the cancel, and a late room start or close could hit a newer search's room. | `one_session` holds the lock from search to handoff or give-up (a set's next game too). `with_session` is the one host-thread writer: it refuses an older session and any write while a `RollbackLive` game exists. The bind retry ends at a cancel. | `host_writes_are_for_their_session_and_never_during_a_match`, `a_cancel_ends_the_busy_port_retry_at_once`, `one_session_at_a_time` |
| 3 | `css_decide` cancelled on a held B after both lock-ins, leaving LOCKED set for good. | `exit_of`: once accepted, the match goes on. | `back_held_after_both_locked_in_goes_on_to_the_match` |

Checks: `RELEASE=1 tools/rust-port/gate.sh` GATE OK (rbstatics 63/63 reviewed). `cargo check -p melee --features
real-net` ok. The unit tests pass. `menu_rematch_three.sh --a-quits 400` PASS in-process, with one panel sound and
no write refused, so the rollback guard is gone before the next game's select writes. `menu_zcancel_research.sh`
PASS: the cancelled search ended in 67 ms, and Start searched again and reached a match. The same set with
`MELEE_SLIPPI_INPROCESS=0` (relaunched windows, TCP handoff) PASS.
