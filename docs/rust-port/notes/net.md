# Netplay and rollback

Moved verbatim from RUST_PORT.md (original lines noted per block). Current truth: docs/rust-port/STATUS.md. Append new notes here, not in RUST_PORT.md.

<!-- RUST_PORT.md lines 381-399 -->
## Platform track, night 3 step 2: gw_rollback.c session + SyncTest (2026-10-21)
- `melee_net::session` is gw_rollback.c: `RbSession<G: RbGame>` holds the C's file-static `rb`
  (used/truth rings of 64, conf_slot, first_wrong, plan, hring, early buffers, fake network,
  latches). The C's externs are `RbGame`: `frame` (gw_Replay_Frame), `peek_input`
  (gw_Replay_PeekInput), `save`/`load` (gw_snap_save/load: the native game state; the session keeps
  a ring of maxb+3), `state_hash` (gw_Snap_Checksum), `game_hash` (gw_RB_GameHashForFrame, the
  neutral hash), `run_frame(inputs, resim)`. `run_tick` is the scene loop: `iterations` ->
  per iteration `iter_start` / `run_frame` / `iter_end`. Netplay: `RbConfig { net: true }` and
  `NetAdapter::tick(&mut net, &session)` before `run_tick` (the C calls gw_Netplay_Tick inside
  gw_RB_Iterations; the transport's callbacks borrow the session, so the poll is hoisted).
- `SyncTest<G>`: gw_snap.c's SyncTest on native snapshots (whole-state and curated hash compared at
  the start of each resimulated frame and at the end of the window).
- Verified: `cargo test -p melee_net --test session_oracle` (rb_hash/rb_gen/rb_arrival vs the C cut
  from gw_rollback.c, `oracle/rb_oracle.sh`), `--test session` (see the row). Snapshot lesson: the
  state is restored in place as bytes, so pointers into the fighters (e.g. CpuFighter.csP) stay valid;
  a snapshot that moved the Fighter would break them.
- Not done: wiring into a game loop (needs a Sim that reads pads), the Slippi mode, and comparing
  the stateful session against the C session itself (only its pure functions are oracle-checked).


<!-- RUST_PORT.md lines 1414-1469 -->
## Platform track: netplay on the real game loop (port/plat-net, 2026-10-24)
- `melee netplay` (`rust/melee/src/netplay.rs`, `netmatch.rs`, `np_env.rs`) drives the native VS match
  (`VsMatch`) through `melee_net::session::RbSession` over `melee_net::Net` on real UDP. `NetMatch` is the
  `RbGame`: `save`/`load` = `VsMatch::rb_save/rb_load` (the `state_dump` component set, fighters restored in
  place), the desync checksum = the neutral hash (`game_hash`), pads from the session replace the script
  (`pad_feed`). `RbGame::halted` (new): a frame that died half-stepped in code that is not ported yet
  (typically a mispredicted input) is neither snapshotted nor hashed; the next tick reloads the clean
  snapshot of that frame (`iter_start`), so the confirmed inputs roll it back like any misprediction.
- App layer, `melee_net::app` (gw_netplay.c, direct and server paths): `scene` (np_build_scene and its
  parse), `lobby` (lb_apply_, S/L/A/J/N/C/G messages, strike 1-2-2, ban/pick, counterpick characters,
  3 s countdown; 5 unit tests), `rdv` (the matchmaking client: REG/JOIN/PEER/CODE, hole punch `GDPH`,
  relay `GDMD`, RAND/MATCH/QUEUED/TIMEOUT, STUN, LAN pick; unit test), `room` (np_start_session, np_poll,
  guest hello, ACCEPT "J c0 c1 scene" blob, lobby enter/tick, lb_go, deferred session start for room codes
  and random matches).
- Proofs (all on this machine, UDP loopback, `GW_ISO_VANILLA`, pad_falcon_fox_fd, 1801 golden frames):
  - `melee synctest --depth 12 --golden docs/rust-port/golden/pad_falcon_fox_fd.csv` (12 = the max rollback
    depth, `maxb` clamp): 1802 frames, 21504 hash checks, 0 mismatches, 1801/1801 frames golden-equal
    (the run stops at frame 1802: `ftCo_RunBrake_Enter` is not ported).
  - two Rust instances, `melee netplay --host` / `--join`, 60 fps pacing: 0 rollbacks, 1801/1801 equal to the
    golden on both, identical CSVs. With `--lag-ms 70 --loss-pct 5` (inbound, both sides): 78 rollbacks,
    depth 6-7, 0 session or transport desyncs, still 1801/1801 golden-equal and identical CSVs
    (`--lag-ms 90 --loss-pct 10` too).
  - the same through the lobby (`--lobby`: blind character pick, strike, ready, countdown, `G`), through
    `tools/netplay/server/gdmelee_server.py` room codes (`--host --server S` then `--room CODE --server S`) and
    through random matchmaking (`--random --server S` on both): all golden-equal, identical CSVs, rollbacks
    included when lag/loss are on.
- Golden comparison needs `--seed 12345` on the host (the match seed is random otherwise, so the hashes differ from the golden CSV from frame 0 while both peers still agree). Re-verified 2026-10-24 on the merged tree (no window, no OS input): synctest depth 12 0 mismatches / 1801 golden-equal; host+guest `--seed 12345 --lag-ms 70 --loss-pct 5`: 78 rollbacks, 0 desyncs, 1801/1801 golden-equal, identical CSVs.
- `--live-rng`: the online per-frame RNG rule (`gw_Replay_ChecksumSeed`: a frame starts from
  `seed + ((frame + 123) << 16)`), needed to match a C netplay match; the checksum uses it too. Off by default
  (the golden CSVs are offline).
- Not ported: UPnP, Envoy/stage-run/saved-run lobby messages, mod sync and the identity exchange (tokens are
  `ck:N` / `ext:N`; the Rust sim plays Falcon, Fox on Final Destination, Battlefield is only a lobby stage),
  controls words other than 0, Turbo rules, rematch/rejoin after a match, CPUs/items in the scene.
- C interop: see the section below for what was measured.

### Rust vs C build over the wire (2026-10-24)
- The wire protocol allows it. The C build (this tree, `GW_BUILD_ROOT=_build/agents/plat-net`) plays scripted
  netplay (`MELEE_NETPLAY=host|join:`, `tools/rust-port/golden/pad_np.lua`); the Rust peer takes the C's
  handshake words (`--exe-hash` = the C `build id`, `MELEE_NP_GLOBAL_HASH` = `mods=` of the new "handshake
  words" log line) and the C's content identities (`MELEE_NP_IDS`, run time only). HELLO/ACCEPT, the
  `J c0 c1 scene` blob (tokens `ck:N`/`ext:N` are accepted by the C scene parser), hold/START, inputs and
  checksums all interoperate in both directions.
- C change needed: the C's netplay checksum is RB_GameHash (a wider word set), not the neutral hash. With
  `MELEE_RB_NEUTRAL_HASH=1` (gw_rollback.c + `RB_NeutralHashForFrame` in fighter.c, same online seed rule) both
  sides compute NHV1. The Rust peer also needs `--live-rng` (the C live-mode per-frame seed rule).
- C vs C (neutral checksum, scripted pads): 3224 frames, both neutral CSVs identical, no desync.
- Rust guest vs C host, full match (1893 frames, 2 rollbacks C side / 1 Rust side): 0 desyncs reported by either
  side; the Rust per-frame words (fighters, items) equal the C's MELEE_NEUTRAL_HASHLOG on all 1893 frames.
  Only the post-frame seed column differs on 548 frames (more or fewer logic RNG draws per frame in effect /
  particle code; the seed is re-forced every frame online, so it cannot reach the next frame's state).
- Rust host vs C guest: identical for 205 frames, then a checksum DESYNC reported at session frame 89 (golden
  index ~212): at index 205 the C draws 38 logic RNG values and the Rust 7 (an effect / particle spawn the
  Rust effect code does not make on that path), and at index 211 Falcon's landing word differs (5715B485 vs
  5615B536). This is a sim gap found by netplay (different input timing from the offline golden), not a
  transport problem; fixing it belongs to the fighter / effect ports.

## Netplay and replays in `melee play` (port/netplay, 2026-11-03)
- `melee play --netplay host [--np-port 51500]` / `--netplay join 127.0.0.1[:PORT]`: a 2-player rollback match on the
  retail flow (`rust/melee/src/play_net.rs`, `retail_flow.rs` `step`). The connection is the direct room of
  `melee_net::app::room` (HELLO / ACCEPT / the `J c0 c1 scene` blob, the same wire as `melee netplay` and the C
  build's gw_netplay.c), made before the window opens. The host's `--match a,STAGE` gives its fighter and the stage,
  the guest's `--match b` its fighter; `--stocks N`, `--time-secs S` (minutes, rounded up) the rules. Port 1 is the
  host, port 2 the guest; each plays with its own port-1 controller. Options: `--np-delay D` (input delay, default 2,
  the guest adopts the host's), `--np-rollback N` (window, default 7, max 12), `--np-seed`, `--np-lag-ms` /
  `--np-loss-pct` (inbound degradation, the loopback test), `--np-hash-out F.csv` (final hash per frame),
  `--np-timeout S`. The socket binds 127.0.0.1 (loopback only in this build).
- The session (`RbSession` over `ModesGame`, the mode loop's engine) takes over one frame into the VS scene; before that
  both peers run the boot with neutral pads, so they enter it in the same state. Desync check: the transport's
  checksum exchange (neutral hash per final frame); a mismatch ends both peers with `netplay host|guest: ERROR: DESYNC
  at frame F (game frame G): local hash X, peer hash Y` and a non-zero exit. One match per connection: after the
  match's last confirmed frame both peers linger 1.5 s (the peer's last checksums) and quit. The CSS/SSS flow over the
  wire is not done (follow-up: a session governing the CSS scene too).
- `MELEE_SHOW_FPS=1`: the title line gets `netplay host | ping N ms | delay D | rollbacks R/s (total T, max K frames)
  | frame F` (`Game::status_line`, melee_platform), also logged as `gw: status:`.
- `MELEE_PLAY_SYNCTEST=K`: GGPO SyncTest on every match frame of `melee play` (windowed or headless).
- Replays: `melee play ... --record FILE|auto` (auto = `Replays/melee-<unix time>.mrpl`), `melee play --replay FILE`
  [`--headless`]. Native format `.mrpl` (play_net.rs `Replay`): `MRPL`, u16 version 1, u16 flags (bit 0: recorded with
  the rollback allocator modes), u32 + UTF-8 header (`arg=` the play options that set the boot up, `seed=`, `build=`,
  `np_scene=` / `np_role=` for a netplay match), u32 count, then per engine tick 4 x 16-byte pads (button u16, stick,
  c-stick, L, R, analog A/B, err, extButton u32) and the u32 neutral hash (|1) after a match frame (0 elsewhere). The
  playback feeds the same pads to the same boot and checks every hash; `replay: N ticks played, M match frames
  hashed, K mismatches, final hash H (file H)`. A netplay peer records the confirmed inputs (both ports), so either
  peer's file replays the whole match offline. `.slp`: not written (follow-up: a Slippi exporter needs the pre/post
  frame records per fighter, which the engine can produce from the same playback; the reader is melee_data::slp).
- Memory rules a rollback in the windowed process needs (all in this branch): the arena is the game thread's only
  (`arena::GAME_THREAD`); a system-heap block the game frees or grows while a snapshot base exists is kept
  (`main.rs rollback_pinned`); the drawn frame is detached from the arena with fresh Arcs (`play_net::detach_frame`);
  the GX shim is created inside the game scope; the sound mixes on the game thread (`MELEE_AUDIO_GAME_THREAD`: the
  mixer thread held the sound's lock while a snapshot copied it, and a load restored it locked = a hang); a
  resimulated frame runs its render pass with display lists suppressed; disc reads pre-touch their buffer while the
  arena is copy-on-write (`ReadFile` fails with ERROR_NOACCESS on a protected page). `MELEE_HANG_SECS=N` with
  `MELEE_SAMPLE` prints the main thread's stack of a tick that has not returned for N s.
- Rule: no static may hold system-heap or GPU state that changes during a rollback match. A load rewrites every
  static (the executable's writable sections) and the arena; only system blocks freed or grown INSIDE the game scope
  are pinned (`rollback_pinned`), so a static touched outside it (presenter, render thread, network) would be put
  back pointing at freed or reused memory. Keep such state in values the harness owns (`play_net::Detacher` is a
  field of `ModesGame` / the retail flow; the renderer's caches and `GpuHealth` are in `Renderer`). Statics the
  game itself fills inside the game scope live in the arena and roll back consistently. Audit (#42): the statics of
  melee / melee_platform / melee_gx are OnceLocks set before the match, the test-only log capture, and
  `melee_gx`'s thread-local error guard (empty between calls); no wgpu handle is stored in game memory.
  Geno define audio (port/genorb): the clip cache / PCM / start ledger are in `geno_host::GnHost` (system heap, set-once
  pointer `GN_HOST`, every change under `host_heap`), the mixer's native clip slots in `Ax`'s boxed `ClipBank`; resim and
  confirmed frames reach it through `geno_host::net_frame` / `net_confirmed` called by the harness (no rewritten static).
- Headless 50 ms crash (`access violation (execute at 0x0)` in ~1 of 3 `play_pair.sh NAME 50 5 --headless` runs, often
  both peers at the same tick): `Audio::capture` (the headless mix kept for `--audio-wav`, a harness value) grew inside
  the game scope (`retail_flow` ticks the audio under `GameScope` in a rollback run), so its buffer moved into the arena.
  A load put the free lists back to a state where that block was free; the game handed it out again (decoded archive
  objects) and the capture's next growth freed it under them; `reclaim_overlapping` later dropped a `GcArena` whose
  `Owned` entries had been overwritten and called a null `free`. Fix: the capture grows with the arena off. Guard:
  arena free blocks carry a mark (`arena::FREE_MARK`); a double free or a write after free prints
  `melee: ARENA MISUSE: ...` with raw return addresses (symbolise with llvm-symbolizer against the exe). The fault
  report now lists the code addresses on top of the faulting stack, which is what a call through null leaves.
- #42 (windowed peers losing the GPU device, "Texture with 'GX texture' label is invalid"): `detach_frame` made
  fresh `Arc`s every frame, and the renderer caches GPU textures by the data `Arc`'s address, so every texture
  missed every frame: ~63k live textures, ~2.7 GB of video memory per peer by the 600-frame eviction (offline:
  ~200). With other games open the driver reset the device. `Detacher` now keeps the copies by a 128-bit content
  hash (~380 textures, ~100 MB per peer). The panic itself: wgpu error scopes are per device, not per thread, so
  the decode thread's pipeline scope swallowed the main thread's `create_texture` error and the next use of the
  invalid texture hit wgpu's panicking default handler. `melee_gx` now installs an uncaptured-error handler and a
  device-lost callback (`Renderer::gpu_fault`): device lost / unexpected errors stop the game cleanly with
  `gx: GPU error: ...`; out of video memory on a texture evicts the texture cache and retries once.
- Proofs (`bash tools/rust-port/netplay/play_pair.sh NAME LAG LOSS [args]`: two windowed peers on 127.0.0.1, scripted pads
  np_fight.txt / np_fight2.txt, Falcon v Fox on FD, 4 stocks, 1 minute; per-frame hash CSVs compared; the host's
  replay played back headless):
  - 0 ms: 2936 frames, all equal; rollbacks 34 / 25 (max depth 2 / 5); replay final 1A9DC5B9 = live.
  - 50 ms inbound each side + 5 % loss (ping ~160 ms): 2121 frames, all equal; rollbacks 263 / 256 (max 7); replay equal.
  - 150 ms + 5 % loss, `--np-delay 4 --np-rollback 12` (ping ~335 ms): 2050 frames, all equal; rollbacks 247 / 241
    (max 10 / 12); replay equal.
  - `MELEE_NP_TEST_DESYNC=600` on the guest: both stop at game frame 601 with the DESYNC error.
  - windowed `MELEE_PLAY_SYNCTEST=4`, whole match: 0 neutral mismatches (the whole-state hash differs on resimulated
    frames because their display lists are not decoded).
- Melee Unlocked (reference only, nothing taken): its players use `mu_net` v1 (docs/mu-net-protocol.md there: ENet
  framing, Ed25519 identities, X25519 + XChaCha20-Poly1305, its own message ids), not this wire, so the two cannot
  meet; joining his launcher as a third engine would need a `mu_net` implementation. His users expect `.slp` replays
  in `Replays\` and `--replay <file.slp>`, so the `.slp` exporter is the replay follow-up that matters for them.

## Slippi export, CSS netplay with rematches (port/net2, 2026-11-03)
### `.slp` export (`--slp FILE|auto`, `rust/melee/src/slp_export.rs`)
- Written from the public spec (slippi-wiki SPEC.md), declared Slippi 3.18.0: Event Payloads; Game Start (0x36); per
  frame Frame Start (0x3A), one Pre-Frame (0x37) and one Post-Frame (0x38) per fighter (port order, leader before
  follower), Frame Bookend (0x3C, latest finalized = the frame); Game End (0x39); UBJSON `metadata` (`startAt`,
  `lastFrame`, `players.N.characters` / `names.netplay`, `playedOn`). No Item Update / Message Splitter / Gecko list.
- Sources: VS `Replay_RecordMatch` (gmvs fn_8016E730: the StartMeleeData and the seed), the fighter code's
  `Replay_RecordInput` (the pre-frame point) and `Replay_TraceFighter` at the 3.x post-frame point
  (`Replay_TraceAtProcMap` = 0). `begin_tick` / `end_tick` around each engine tick of `retail_flow::step` group them; the
  first tick with fighter input is frame -123. `auto` = `MELEE_SLP_DIR` (default `Replays`) `/Game_<UTC>.slp`; later
  matches of a run with an explicit name get `-2`, `-3`.
- Rollback runs: the hooks also fire on resimulated frames, so a netplay peer with `--slp` needs `--record` and exports
  after the match from a headless child `melee play --replay <mrpl> --slp <spec>` (a linear playback). `--slp` with a
  synctest run is refused.
- Faithful (engine values at the spec's points): Game Info Block (encoded GC-style field by field from the native
  StartMeleeData: bitfields, stage, timer, item bits, damage ratio, the six player records), Random Seed, frame
  numbers, pre-frame seed / action / position / facing / processed sticks, trigger and buttons / percent, post-frame
  internal character, action, position, facing, percent, shield, last hitting attack (`x208C`), combo count (`x2090`),
  stocks, action state frame, ground/air, the five speeds, hitlag. Game End method: GAME! (one or no fighter with
  stocks), TIME! (timed match past its clock), else No Contest; placements by stocks then percent.
- Derived / approximate: physical buttons (the PADStatus bits, which are the spec's), physical L/R (`analog / 140`),
  raw UCF stick bytes (the pad's sticks), last hit by (`dmg.x18c4_source_ply`, 6 = none), misc AS (first word of the
  motion vars), last ground id (`coll_data.floor.index`), jumps remaining (`max_jumps - jumpsUsed`), hurtbox state
  (`x198C`), animation index (`anim_id`). Zero: state bit flags 1-5, L-cancel status, instance ids, nametags, display
  names / codes, dashback / shield-drop fixes (vanilla: off, which is the truth), scene frame counter is the frame index.
  `playedOn` is `network` for a netplay match and `console` otherwise (py-slippi accepts only Slippi's values).
- Validation, three independent readers: peppi-py 0.8 and py-slippi 1.6 (pip, outside the repo) parse every file
  (version, stage, players, frame count, end, metadata); `melee slpcheck` (melee_data::slp + the engine) re-simulates
  each export from its Game Start and pre-frame inputs and compares every post-frame row: netplay 0 ms (from the
  .mrpl) 6722 fighter-frames equal, offline vs a level-9 CPU 7448 equal, netplay 50 ms + 5 % loss 3240 equal; the two
  peers' exports of one match are byte-identical.
- Launcher seam: `--replay-dir D` -> `MELEE_SLP_DIR=D --slp auto` (his users' Replays folder).

### Own online replays play back exactly (port/ownreplays, 2026-12-04)
Every online `.slp` the engine had written (53 local files, Nov 29 - Dec 4) diverged in its own playback at frame -119,
and Slippi Dolphin would not have recorded the same file. Three faults, each checked against Dolphin-peer pairs of one
match (`_build/dolphinpeer`):
- the first tick was missing: the scene's first tick (Slippi frame -123, global frame 0) runs before the rollback session
  (`slippi_pre_tick`, play_net's hand-over), and `begin_tick` / `end_tick` returned at once in live-rollback mode, so the
  file started at the session's first frame and numbered every frame one lower than Dolphin (a shift of one makes our
  and Dolphin's Pre-/Post-Frame and Frame Start events of one match byte-equal). Now recorded per tick until the
  session's first `begin_frame`;
- Game Start was written before InitOnlinePlay: gmvs `fn_8016E730` called `Replay_RecordMatch` before the online block,
  so the seed was the RNG state of the moment (not rng_offset) and the match block lacked friendly fire, +0x9, the item
  mask and per player slot 0 / spawn point i / CPU level 1. SendGameInfo (0x8016E74C) records after InitOnlinePlay
  (0x8016E748); so does gmvs now, online;
- playback never armed the codes the match ran: our files carry `gameplayCodes`, no Gecko list. An Ice Climbers file
  diverged at 4542 without Disable Wobbling (see gameplay-codes.md).
- SendGameInfo's display names, connect codes, uids, match id and game number are written now (Shift-JIS, as Dolphin's
  ConvertStringForGame / ConvertConnectCodeForGame) with metadata `names.netplay` / `names.code`, from matchmaking's
  players (`MELEE_SLIPPI_MM_IDS`) or the select's login and opponent (`MELEE_SLIPPI_IDS`). Never logged.
- the title screen's attract demo (GM_OPENING_MV's VS scene) is not recorded (Slippi's FN_ShouldRecord).
- `play --replay` and `golden --slp` start the match from the file's seed and item mask (`slpcheck::arm_match_start`), as
  slpcheck does: per-frame hashes equal slpcheck's on a new file and a repaired one.
Files written before the fix are read in the fixed form (`melee_data::slp::repair_own_online`, in `read_replay`):
rng_offset comes back exactly from the first Frame Start seed (fmix32 is invertible: global frame 1 there), the block
fields are the constants InitOnlinePlay writes, and the missing tick is rebuilt from the next one (neutral pads; post
rows copied: the fighters are frozen in Entry there). All 53 then play back to the end. Gate:
`tools/rust-port/slippi/own_slp_check.sh` (six loopback matches, 40 ms each way, fake identities): Game Start, the first
frame, the names, both peers' files agree, slpcheck matches, and the live match's checksums equal the playback's at
Slippi frame = online frame - 124.

### Netplay from the retail CSS (`--np-css`) and rematches
- `melee play --netplay host|join ... --np-css`: after the room handshake both peers boot straight into VS mode
  (`MELEE_RETAIL_FIRST=2`, no memory card: a card's unlocks would differ per machine) and play the character select,
  the stage select and the results in **lockstep** (`np_lockstep.rs`, its own socket at room port + 1: every packet
  repeats the unacknowledged pads, a frame runs when both ports' pads are in; port 1 = host, port 2 = guest). Each
  render tick schedules one local pad, so a pad script's frame k is menu frame k + delay whatever the stalls. The match
  scene is handed to the rollback session as before; the hand-over now counts engine frames (`e.frames`), not render
  ticks, so a stall cannot move it.
- After a match both peers go back to the menus (results -> CSS -> START -> SSS) and the next match opens a new direct
  room on port base + 1 + k (a `Net` is one session from frame -123; reusing it would need a frame base like mu_net's).
  `--quit-after-matches N` ends the run after N results. Both peers must pass the same rules options (`--time-secs`,
  `--stocks`, `--items`): the menus' rules come from each side's presets.
- The `.mrpl` of such a run (meta `np_css=1`) holds the menu ticks and every match; the end frame of each match is
  recorded at the hand-back (`flush_rec`: it has no start-of-next-frame checksum).
- Test: `bash tools/rust-port/netplay/css_pair.sh NAME LAG LOSS [args]` (pad scripts generated by
  `gen_css_scripts.py`: Mario v Fox, two matches, the second a rematch from the results; match 1 on Battlefield,
  match 2 wherever the SSS cursor then is, ext 9 in the runs).
- Verified (windowed peers, loopback, this machine): 0 ms: 2 matches, 12681 frames, 0 hash differences; 50 ms + 5 % loss
  with `--slp auto`: 8051 frames (3973 in match 2), 0 differences, host replay 9792 ticks / 8053 match frames, 0
  mismatches; four .slp files (two per peer, one per match) parse in peppi and py-slippi. `play_pair.sh` after the
  change: 0 ms 2154 frames, 50 ms + 5 % 1727, 150 ms + 5 % (`--np-delay 4 --np-rollback 12`) 3080, all equal on both
  peers and in the replay.
- Fixed (port/disctests): `melee slpcheck` (SLPCHECK_VANILLA_SPAWN=1) on the exports of the CSS-started matches
  diverged (frames ~870-2014). The exports were right; slpcheck never applied the Game Start seed: gmvs calls
  `Replay_ApplyMatch` only when `Replay_Active()`, which the engine's seam answers 0, so the fighters were created from
  the boot's RNG (the first Frame Start resync comes after creation). A direct `--match` start has the same RNG at
  creation as slpcheck's boot, so it matched anyway; a match started from the character select carries the menus' seed.
  slpcheck now loads the seed in its `Replay_RecordMatch` hook (the next call, before any draw): both matches of a CSS
  pair (Mario v Fox) match over all 7448 fighter-frames. Found by diffing slpcheck's `--wide-out` against the same
  fields of the .mrpl replay. Host and guest .slp files of a pair are byte-identical.
- Slippi playback caveat: Slippi players apply Neutral Spawn (and UCF) to every replay; these exports were played
  without either, so a Slippi Dolphin viewer can drift from frame -123 on stages whose vanilla spawns differ (FD
  matched in slpcheck with Neutral Spawn on, Battlefield did not).

## Internet play (port/net3, 2026-11-03)
### How two people play
Both players need the same `melee.exe` build (the same git commit; the handshake refuses another build with
`different game build (host X, you Y)`), the same disc and the same mods (`different global game data; host has: mods
...`). The host's rules are sent to the guest: the guest's own `--stocks` / `--time-secs` / `--items` are replaced (the
log says `the host's rules win: ...`), so only the host sets them.

**Direct IP** (one player can receive UDP: a port forward, the same LAN, or IPv6 without a blocking firewall):
- host: `melee play --iso DISC --netplay host [--np-port 51500] [--np-css] [--stocks 4 --time-secs 480]`
- guest: `melee play --iso DISC --netplay join HOST[:PORT] [--np-css]`, where HOST is an IPv4 address (`203.0.113.7`),
  an IPv6 address (`[2001:db8::7]:51500`, or bare without a port) or a host name. Port default 51500.
- The host binds UDP `--np-port` on all interfaces, IPv4 and IPv6 (`--np-bind IP` binds one address). Across the
  internet over IPv4 the host's router must forward UDP 51500 to the host PC, and UDP 51501 for who watches a match from
  the menus' Host a match; on a LAN use the host's LAN address.

**Match code** (neither can receive: hole punching through a rendezvous server, relay as the fallback):
- someone runs the server, `melee_relay [--port 51600] [--bind 0.0.0.0] [--bind6 ::|off]` (rust/melee_relay, std only,
  no state on disk) on a machine both can reach (a VPS, or a PC with UDP 51600 forwarded). Nothing is baked in: the
  address is `--np-server HOST[:PORT]`, `MELEE_NP_SERVER` or `np_server` in settings.cfg.
- host: `melee play ... --netplay host --np-server SERVER` prints `netplay host: MATCH CODE K7QX`;
- guest: `melee play ... --netplay join K7QX --np-server SERVER`.
- The server tells each side the other's public and LAN address (`PEER`); both send punch packets and the room's
  HELLO to it (same public IP = dial the LAN address). With no direct packet after 3 s both switch to the server's relay
  (`no direct path after 3000 ms - relaying through the server`); `--np-relay` forces it. The log says which:
  `path direct (hole punched)` / `path RELAYED through the server`. The relay costs the server about 60 small packets
  a second each way.

**Windows firewall**: the first time `melee.exe` listens on a non-loopback address Windows asks whether to allow it;
allow it on Private networks (Public if the internet link is classed public). Without that, inbound UDP is blocked and
only the outbound half of hole punching works (direct IP as the host fails; match codes usually still work, or fall
back to the relay). An explicit rule, for whoever runs it (not done by any agent): `netsh advfirewall firewall add rule
name="melee netplay" dir=in action=allow protocol=UDP localport=51500` (51600 for `melee_relay`). The guest needs no
rule. Routers: forward UDP 51500 for direct IPv4 hosting; nothing for match codes.

**Errors** end the run with a reason: no answer in `--np-timeout` s (default 60, with what to check); refused for
build / mods / protocol; `connection lost: peer timed out (the other player quit, or the network dropped)` after 5 s
of silence in a match; `no packets from the other player for 20 s in the menus` in the lockstep menus; DESYNC as
before. No reconnect.

### What changed
- `melee_net::transport`: `Addr` gains `ip6` (IPv6; `ip` is then a fold used only as a hash input), `Display`
  (`1.2.3.4:5` / `[v6]:5`), `addr_resolve` (literals of both families and host names). `UdpTransport::open(0, port)`
  binds IPv4 and IPv6 on the same port (two sockets: Windows' IPv6 sockets are V6ONLY); `open_at(ip)` one address.
  The netcode compares whole addresses. `rdv` (the server client) reads `[v6]:port` addresses and resolves the server
  by name; `stun` is not used by `melee play` (it would contact public STUN servers).
- `rust/melee/src/np_mux.rs`: one socket per run. The first room is unprefixed (gw_net `GN` packets, C-compatible), the
  lockstep menus `MLS1`, rematch room k `MRM`+k. So a punched NAT mapping / relay serves every match of `--np-css`
  (before, the lockstep was room port + 1 and rematch k room port + 1 + k: three ports through a NAT).
- Handshake words: exe = `build_hash()` (git commit of the build; `MELEE_NP_BUILD_HASH=hex` fakes another for the
  test), global data = `mods_identity()` (FNV of the mounted mod ids + the mod set fingerprint, 0 = vanilla, described
  as `mods a, b (fingerprint)`). Before, both words were the git hash and the mods were not compared. A dirty tree on
  the same commit has the same hash.
- Host rules: the agreed scene carries `;np_rules=s<stocks>,t<secs>,i<items>` (`-` = default). The guest adopts it
  for the presets (CSS) and for its replay's boot options; the `--match` path takes `t` as the time limit.
- Network simulation (`Degraded`, inbound): `--np-lag-ms`, `--np-jitter-ms` (uniform extra 0..J), `--np-loss-pct`,
  `--np-dup-pct`, `--np-reorder-pct` (held lag/2 + 10 ms behind its successors).
- MTU: the largest datagram is a lockstep packet, now at most 90 pads (1093 bytes; + 4 relay + 48 IPv6/UDP < 1280).
- Fixed: the menus' 20 s silence check counted the match's duration (the lockstep is idle during a match), so a
  peer that reached the results a moment later ended the run; `Lockstep::resume` at the hand-back.
- Test pads: `MELEE_NP_SCRIPT_NO_START=1` (set by css_pair.sh) drops START inside a match: the scripts are timed in
  render ticks, and with the match-code flow (both peers start together) a results START landed in match 2 and paused it.

### Verified (one machine; non-loopback = the Hyper-V adapter 172.21.48.1, IPv6 = ::1; local melee_relay)
- `play_pair.sh` (scripted pads, per-frame hashes of both peers + the host's replay): loopback 0 ms 2011 frames equal;
  `NP_BIND=172.21.48.1` 50 ms + 5 % loss + 30 ms jitter + 5 % dup + 10 % reorder 2230 equal (281 rollbacks, max 7);
  `NP_BIND=::1` 150 ms + 5 % loss + 20 ms jitter + 3 % dup + 5 % reorder, `--np-delay 4 --np-rollback 12`: 2687
  equal (max depth 12); match code over IPv6 (`NP_SERVER=[::1]:51990`): 2893 equal, punched; match code with the LAN
  address made unreachable (`--np-lan 127.0.0.2`): relay fallback after 3 s, 50 ms + 5 %, 2152 equal. Replays equal.
- `css_pair.sh` (CSS, two matches, rematch on the same socket): loopback 0 ms 7911 frames equal; match code on
  172.21.48.1 0 ms 7674 equal (punched); forced relay 50 ms + 5 % loss + jitter / dup / reorder 7674 equal.
- Refusals: guest with another build hash, host with a mod the guest lacks; timeouts on both sides; guest killed
  mid-match -> host `connection lost: peer timed out ...` 5 s later.
- Not verified: two real machines, a real NAT (hole punching was only exercised between two local sockets), the
  firewall prompt path, IPv6 over a real network, host names.

## Early inputs (port/earlyin, 2026-11-03)
Credit: our early inputs are modelled on Hero's early-input work in **melee-unlocked**. His work in turn credits
**Arte** (JulienBernard3383279) for subframe rollback, from the Kristal build and the "Subframe rollback" draft
for Slippi's Dolphin. Thanks to both. The first version of `melee_net/src/early.rs` (port/earlyin) followed Hero's early-input code too
closely, including some of his comment wording, while claiming to share nothing with it; Hero pointed this out.
On 2026-11-05 (port/hero-fix) the file was rewritten clean-room from our own tests and this note only, without
opening his source; behaviour is unchanged (the existing tests plus a 2.5M-case randomized old-vs-new comparison of
every function, run once and not kept).

### What it does
Prediction used to be repeat-last only. Now a sampler thread reads the local controller about every millisecond
between the game's polls, and when the pad changes in a way the game acts on, it sends the new pad to the peer at once,
stamped with the session frame it will first appear in. The receiver predicts an unconfirmed frame from the newest
early pad for a frame in (last confirmed, frame]; with none it repeats the last confirmed input as before. **A
confirmed input always wins** (a misprediction rolls back exactly as before), so the simulation, the replays, the
`.slp` exports and the checksums are unchanged; only how often a prediction is right changes.

- Rules (`melee_net::early::matters`, Melee Unlocked's thresholds): A/B/Start pressed or released; X/Y/Z/L/R either
  way; no D-pad; main stick X 23 / 64, Y 23 / 53 / -23 / -56, -53 while shielding (shield drop), C-stick X 23 / 64,
  Y 23 / 53, both signs; analog trigger 43. Sticks within 2 of neutral count as zero for the judgement only (the bytes
  sent are the pad as read, which is what the confirmed input will carry). `MELEE_EARLY_RULES=presses` = outward
  crossings and presses only. Follow-ups: after a crossing for frame F, any further byte change before F's poll is
  sent too, at most one per 2 ms. After a tick that scheduled no pad (stall / time-sync wait) the next read is sent if
  it differs at all.
- Target frame: the game thread tells the sampler each local frame it schedules (`after_tick`, from the session's
  local truth) and when it read the controller (`note_poll`, right after `PadSystem::read`). A change is for
  last scheduled + 1, or + 2 between the read and the scheduling.
- Packet: `MEI1` | room number u8 (rematch rooms of `--np-css` ignore each other's) | target i32 BE | in-game port u8 |
  the 11 `np_encode` bytes; 21 bytes, unreliable, never retransmitted. Mux channel `EARLY_CH` (np_mux.rs).
- Sending off the game thread: `Transport::thread_sender` gives cloned sockets (`ThreadSender`, with the rendezvous
  relay's `GDMD` wrapping when relayed), so a send never waits for a tick. Reading off the game thread:
  `PadSystem::sampler()` = `PadSampler` (the same keyboard / gamepad maps / adapter pipeline, its own gilrs instance,
  `AdapterPeek` over the adapter's newest report; no script, no reset combo, no F9).
- Receiver (`RbSession::submit_hint` / `prepare`): at most 8 entries per remote slot, a second pad for one target
  replaces the first, entries at or before the confirmed frame are dropped as inputs arrive.
- Trust: a peer whose early guesses are over half wrong after 24 judged guesses (Melee Unlocked's numbers since
  2026-12-09; before, 60 % of 64) has its early pads ignored for the rest of the match, logged once (`the peer's early
  pads are IGNORED for this match` in a Slippi match; the summary says `IGNORED (wrong W of G)`). `MELEE_TEST_EARLY_LIE=1` sends
  made-up early pads (first button byte inverted).
- Compatibility: a trailing capability byte on HELLO (guest) and ACCEPT (host), bit 0 = early inputs. It is only
  written when non-zero, so with the feature off the wire is byte-identical to the C build's (net_oracle); the C
  build and older Rust builds ignore trailing bytes and never announce the bit, and nothing is sent to (or used
  from) a peer that did not announce it (`early inputs off for this match: the peer does not announce them`).
- Settings: on by default. Off: `--np-no-early` (or `--np-early 0`), `MELEE_EARLY_INPUTS=0`, or `early_inputs=0` in
  settings.cfg (cfg.rs, env wins). The match summary line ends with `early inputs: sent N changes (...), received R,
  predicted P frames from them: right / wrong (helped H = right where repeat-last was wrong, hurt = wrong where
  repeat-last was right); repeat-last right / wrong`.
- Scripted tests: a pad script changes exactly at a poll, so nothing ever changes between polls.
  `MELEE_TEST_EARLY_LEAD_MS=N` makes the sampler send the script's next pad (`PadScript::peek_next`) N ms before the
  poll that takes it: the same inputs reach the game either way, only when the peer learns them differs.
  **A scripted native run without it shows `the peer's early pads were IGNORED`** (checked on loopback, `--np-lag-ms 40`,
  1800 frames, scripted pads: no lead: both sides IGNORED after 64 guesses, wrong 60 and 64 of 64; with
  `MELEE_TEST_EARLY_LEAD_MS=8`: nobody ignored, right 140 / wrong 6 and right 186 / wrong 114 of the predicted frames).
  It is harness configuration, not a game bug: the sampler reads the script between polls and sees the pad the game
  already took, so its early pad is a stale guess and the trust rule drops it, as designed. Every scripted native test
  that wants early inputs working sets `MELEE_TEST_EARLY_LEAD_MS=8`; a run without it should be read as early inputs
  off. Real controllers are unaffected.
- A run that ends on `--max-frames` (or a closed window) in the middle of a match still writes its end-of-match summary
  line and the `--np-hash-out` CSV (`NetDriver::write_evidence_at_exit`, from `RetailPlay::on_quit`), and for a Slippi-wire
  match the `--slippi-out` CSV; the log says `the run ended mid-match; writing the evidence`.
- The connection timeout (`--np-timeout`, 60 s) reports what it was waiting for when the room has no status line yet
  (`waiting for the guest's first packet: none arrived`, `waiting for the host's answer: no reply to our hello`).

### Over the Slippi wire, with Melee Unlocked (2026-12-09, branch early-inputs)
The owner asked for feature parity with Melee Unlocked (Dec 9), reversing the Nov 27 no. The Slippi transport is
ported from Melee Unlocked 1.0.64 (`port/runtime/hle/slippi_net.cpp`, `docs/early-inputs.md`; Hero, GPL-2.0-or-later,
used under GPL-3.0+), so early pads cross between our build and his Source Port:
- Announcing: Melee Unlocked's build message (0xE0) has a capability byte whose bit 0 says "takes early pads". We do
  not send a build message on our own: when a peer's 0xE0 arrives and our setting is on, we answer once per link with
  `E0 'M' 'U' 'B' 01 <port> 00 00 00 01 00` (no mod, capability 0x01 only, no shield colour, nothing after: Melee
  Unlocked reads the missing second capability byte as 0, an 0.9.x-layout build, so no later feature is claimed).
  Between two of our builds the hello (0xDE) carries `FEAT_EARLY_INPUTS` (bit 3) instead, so neither sees a 0xE0.
  Stock Slippi Dolphin sends neither and gets nothing new.
- The early pad: `E1 'M' 'U' 'E' 01 <sender port> <target i32 BE, online frame> <8 pad bytes>`, unsequenced on
  channel 1, sent only when the peer announced it; a received one is dropped unless both sides have it on and it is
  from the remote player's port (`melee_net::slippi::{encode,decode}_early_pad`, `Client::early_both`).
- Off the game thread: `enet::Host::unseq_sender` builds the datagram itself (header without a sent time, one
  SEND_UNSEQUENCED command); the link's unsequenced group counter is an `Arc<AtomicU16>` shared with the host, so the
  sampler's packets and the host's pads never collide in the peer's duplicate window. The game thread replaces the
  sender when the match's active link changes (the decider keeps the link the peer's pads arrive on).
- In the match (`play_net` `pre_tick` / `tick_slippi`): `np_early::EarlySender::start_slippi` judges the eight wire
  bytes only (analog A/B never travel); targets are session frames converted to online frames on send and back on
  receipt; received pads go to `RbSession::submit_hint`. The end of a Slippi match logs `netplay <side>: Slippi; early
  inputs: ...; early pad messages received R, dropped D`.
- Setting: "Early inputs" (Settings, Game; label as Melee Unlocked's, owner approval pending), on by default;
  `MELEE_EARLY_INPUTS=0|1`. Read when the Slippi client is made: a change applies from the next connection.
- Measured (2026-12-10, windowed loopback pairs of the play exe, Falcon v Fox, `MELEE_SLIPPI_TEST_RNG_OFFSET=1234`,
  delay 2, inbound lag 30 ms + 0-10 ms jitter, `MELEE_TEST_EARLY_LEAD_MS=8`, np_fight / np_fight2 four times over,
  2,520 frames): rollbacks decider 261 -> 230 (-12 %), guest 244 -> 203 (-17 %); resimulated frames 385 -> 360 and
  376 -> 307; early guesses right 61 and 73, wrong 0. Per-frame checksums identical with early inputs on, off and with
  a lying peer (2,521 frames each side). Tick work max 10.6 ms on / 10.4 ms off, 0 of 2,614 ticks over 16 ms either
  way (the sampler is its own thread; the game thread only notes the poll and the scheduled frame). At 40 ms lag the
  8 ms lead lands too late for most frames (right 1-2 per 720 frames), as Melee Unlocked's doc says of ~41 ms one way.
  Trust: a peer with `MELEE_TEST_EARLY_LIE=1` was ignored after 24 of 24 wrong guesses, logged once.
- Not done: Melee Unlocked's "early rollback" (an early pad that contradicts a frame already run on a guess starts the
  rollback before the confirmed pad), Slippi 3.7.0 input suggestions (0x87), and the P2P SAMPLE path is unchanged.

### Measured (play_pair.sh, windowed peers on loopback, Falcon v Fox FD, `MELEE_TEST_EARLY_LEAD_MS=8`, jitter 10 ms)
Rollbacks per 1000 match frames, host / guest (match lengths differ run to run, so per 1000 frames):

| run | early on | early off (`--np-no-early`) |
|---|---|---|
| 50 ms each way + 10 ms jitter, run 1 | 74.9 / 66.8 (resim 246 / 224) | 105.2 / 100.2 (resim 371 / 340) |
| 50 ms, run 2 | 72.1 / 71.2 (resim 240 / 271) | 106.7 / 95.8 (resim 366 / 351) |
| 150 ms + 10 ms jitter, delay 4, window 12, run 1 | 74.5 / 80.9 (resim 342 / 394) | 94.8 / 98.6 (resim 365 / 427) |
| 150 ms, run 2 | 63.7 / 79.9 (resim 322 / 518) | 90.8 / 96.5 (resim 496 / 572) |

About 30 % fewer rollbacks at 50 ms and about 20 % fewer at 150 ms. Rollback depth is set by the lag (max 7 at
50 ms, 12 at 150 ms) in both modes; total resimulated frames drop at 50 ms and drop less at 150 ms. Early-pad
predictions: right 65-87 % (most of the misses are the frame right after a script segment change), helped 250-390
frames per match, hurt at most 7. The second 150 ms "off" run is m150off3 (m150off2 crashed on both peers at once with
a wgpu `GX texture is invalid` panic; early inputs were off and no sampler was running; its replay matched; rerun).

### Verified
- Desync tests with early inputs on (`MELEE_TEST_EARLY_LEAD_MS=8`): 0 ms, 50 ms + 5 % loss, 150 ms + 5 % loss
  (`--np-delay 4 --np-rollback 12`): every frame's hash equal on both peers (0 differences), the host's replay played
  back with 0 mismatches. Early pads were used in all three (predicted 69..1039 frames per peer).
- The live sampler with no lead (scripted, so it never sees the script's pads: 0 sent) at 50 ms + 5 %: equal, replay
  equal.
- Lying peer (`MELEE_TEST_EARLY_LIE=1`): both sides IGNORED the other's early pads after 64-65 guesses (all wrong);
  hashes equal.
- Mixed peers (host on, guest `MELEE_EARLY_INPUTS=0`): no caps bit from the guest, the host logs `early inputs off for
  this match: the peer does not announce them`, nothing is sent; equal.
- `melee_net` unit tests: thresholds (every line both ways, both rule sets, shield drop, rest clamp), wire,
  buffer order / replace / cap / best, trust, sender targets / follow-ups / skips.

### Open
- Not tested with a real controller (agents send no OS input): the live sampler's device path (gilrs second
  instance, `AdapterPeek`, keyboard via the shared key set) only ran with no devices. A second gilrs instance
  should see the same pads in the same order; unverified.
- Two runs out of about 16 ended in a wgpu panic in `Presenter::present_frames` (`Texture with 'GX texture' label is
  invalid`, crashlogs/crash-20261103-1638*, -1648*); one of them had early inputs off and no sampler running, so it is not
  this change; not investigated.
- (Fixed by port/npsend, below.) The local input used to be sent at the NEXT tick's `Net::poll`, ~16 ms late.
- `MELEE_EARLY_ROLLBACK` (roll back as soon as an early pad contradicts a frame already run) is not implemented.

## Local input sent right after run_tick (port/npsend, 2026-11-04)
- `tick_match` calls `Net::send_local_now(current_frame)` right after `run_tick` (the session borrow is dropped first,
  because the callbacks borrow it): it pulls the inputs `run_tick` just scheduled and sends an INPUT packet at once if
  there were any. Same packet, so no protocol change and no handshake bump. The next tick's `poll` still sends as before
  (acks, checksums, resends). Early inputs untouched. No new static: the A/B toggle `MELEE_NP_LATE_SEND=1` (old timing,
  for measurements) is a `NetDriver` field read when the driver is made.
- New session stat `arrive_n` / `arrive_sum`: for each remote frame confirmed in order, this side's current frame minus
  that frame. The match summary prints the mean as `input arrived X frames after due` (the effective input lag, in frames).
- Measured: play_pair.sh `--headless`, loopback, `MELEE_TEST_EARLY_LEAD_MS=8`, jitter 10 ms, no loss; 150 ms with
  `--np-delay 4 --np-rollback 12`; two runs each. host / guest:

| run | before (`MELEE_NP_LATE_SEND=1`) | after |
|---|---|---|
| 50 ms, input lag (frames) | 2.15 / 2.37, 2.28 / 2.62 | 2.00 / 1.10, 1.99 / 1.14 |
| 50 ms, rollbacks per 1000 frames (resim) | 114 / 113 (934 / 984), 109 / 117 (1067 / 1325) | 114 / 157 (1027 / 1012), 113 / 155 (1024 / 1022) |
| 50 ms, max depth | 7 / 7 | 4-5 / 3-7 |
| 150 ms, input lag | 6.88 / 5.99, 6.89 / 5.99 | 3.67 / 3.65, 5.12 / 6.12 |
| 150 ms, rollbacks per 1000 frames (resim) | 115 / 117 (2825 / 2558), 113 / 118 (2785 / 2565) | 102 / 126 (1733 / 2097), 116 / 158 (2210 / 3519) |

  All 8 matches had every frame's hash equal on both peers, 0 session/checksum desyncs, and the host's replay played back
  with 0 mismatches. Input lag goes down in every run (about 0.2-1.3 frames at 50 ms, up to 3 frames at 150 ms). Rollbacks:
  shallower at 50 ms, but the guest rolls back more often (more of its rollbacks are 1 frame, total resim about the same).
  At 150 ms run 2 the time sync settled differently (h150after4: guest lag 6.1, 158 rollbacks per 1000 frames), so the
  150 ms rollback count is noisy and two runs do not settle it. Windowed runs of the same set lost the GPU device on both
  peers (driver reset, the environment issue described under #42); those runs were dropped.
- Verified: GATE OK, `rematch.sh css` OK, `cargo test -p melee_net` OK.

## slippi-netplay: stale links, slow boots, silent stalls (port/npboot)
- Symptom (LAN test PC <-> Linux laptop, direct mode, peers restarted repeatedly on fixed ports 43211/43212): both sides
  exchanged selections, booted, then sat at "frame 10 confirmed 2 compared 0 ping 0" forever, no pads either way.
- Root cause reproduced on loopback (host up, guest killed 3 s into the match and restarted on the same port): the new
  guest connects to the old host as a second ENet link from the same address. `Client` kept the dead link as its active
  one, sent its pads into it, ignored the new process' MATCH_SELECTIONS (they only reset `head_frame`), and when the dead
  link timed out (30 s) quietly failed over to the new link, which belongs to a different match. Nothing told the frame
  loop, so it stalled until --max-seconds. Debug log (MELEE_NP_DEBUG=1): host `Connect peer 0` at 3.1 s with
  active=Some(1), then `Disconnect peer 1` at 33 s, still Connected; the new guest gave up at 48 s waiting for selections.
- A second cause, for a boot longer than ENet's 30 s timeout: nothing serviced the ENet host during `open_scene`. With
  MELEE_NP_BOOT_DELAY_S=40 on the guest the host stalled at frame 10 with 0 pads received and then timed the link out.
- Fix: `Client` has an in-game state from `start_game`. In a match, MATCH_SELECTIONS from the peer means a restarted
  peer: every link is dropped and `Note::Disconnected { reason: REASON_PEER_RESTARTED }` is reported. The active link
  going down in a match ends the session (as Slippi's in-game DISCONNECT event does) instead of failing over. A pump
  thread polls the client every 2 ms while the scene loads. The frame loop logs the boot time and its first status line
  at once, exits on Failed/Disconnected, and gives up with a report when no pad has arrived for --first-pad-seconds (120)
  before the first pad or --silence-seconds (10) after it.
- Late peer: pads sent before the peer is up are not lost: every unacked pad (up to 128) is resent in each pad
  message, so the first message the peer reads covers them.
- Verified on loopback: guest boot delayed 60 s (MELEE_NP_BOOT_DELAY_S=60, --padgen 7) completes, CSV-EQUAL 1993 rows,
  0 desyncs. Restart repro: both sides exit within 4 s with a reason. np_pair.sh --frames 3600 unchanged (1178 rows,
  CSV-EQUAL, the usual game end at 1179).
- Not reproduced here: the exact LAN freeze (that would need the LAN). If it comes back, run with MELEE_NP_DEBUG=1 and the
  new messages ("no pads from the peer for N s", link state) show which side stops hearing the other.

## Displayed ping, the stray second link, Linux falling behind (port/npping)
- Ping read ~2 frames high (LAN 33 ms, hotspot 100-114 ms for a 70-80 ms network). Cause: every round trip was timed
  at the frame poll. A datagram waits in the socket until the next 16.7 ms poll on each side, and the pad ack is
  only sent at the peer's next flush. Slippi's pad-ack ping and gw_net's `rtt_ms` both include those waits.
  They also feed game timing (Slippi's time offset, gw_net's frame advantage, start time and `--np-delay auto`),
  so they are unchanged. The display now uses a separate network round trip:
  - `UdpTransport::stamp_arrivals` (used by slippi-netplay, `play --netplay` and `melee netplay`) adds reader
    threads that take each datagram off the socket as it lands and record the time (`transport::rx_stamp`).
    `recv` is still non-blocking and returns the same datagrams in the same order, so each poll sees what it saw
    before. Lag simulators (`Degraded` in netplay.rs and play_net.rs) and the mux keep a simulated arrival time
    for each datagram they hold.
  - ENet (Slippi wire, format unchanged): an ENet ack's 16-bit echo of the sender's time is moved forward by how
    long we held the command (landing to flush, NTP style). `Client` queues a standard ENet PING every 250 ms,
    because nothing reliable is acked during a match. `Peer::net_rtt` is the ack's landing time minus the echo.
    Slippi Dolphin acks from its own ENet thread, so its hold is already small. `Peer::rtt` (retransmit timer) is
    computed as before, but from the moved echo.
  - gw_net: flags bits 1-7 carry how long the echoed packet sat before our poll read it (ms, saturating at 127).
    Older builds and the C only test bit 0 and send 0. `net_rtt_ms` = landing - t_echo - echo_delay - peer wait.
    The math is in `net::net_rtt_ms_sample` and `enet::ack_rtt_ms`, which have unit tests.
  - Shown: slippi-netplay logs `ping N us (pad acks M us)`, where M is the old figure. The `play --netplay` title
    line, the overlay and the final line show `net_rtt_ms`. The overlay's "auto, next" hint still uses `rtt_ms`.
  - Loopback np_pair: ping 0-1.3 ms (pad acks 33-34 ms). With --lag-ms 40: 81.4 ms (pad acks 133 ms). With
    --lag-ms 50: 101 ms.
- Stray `Connect`/`Disconnect` a few seconds into a match: both sides connect to each other. When a side's first
  CONNECT reached a port that was not open yet, ENet kept resending it with backoff (0.5, 1.5, 3.5, 7.5 s...)
  while the other link came up. The late resend opened a second link, which the duplicate-link rule then dropped.
  On loopback the host logged `Connect peer 0` at 523 ms, after its incoming link at 10 ms. Fix: when the first
  link connects, `Client` silently resets its other links that are still Connecting to the same address. Both
  sides now log a single Connect.
- PC rolled back far more than the Linux laptop: the Linux build could not run 60 fps. On Linux the snapshot had
  no write watch, so every save and load treated the whole arena and host block as written and compared the 9 MB
  of statics in full. slippi-netplay's tick took 26.9 ms on WSL (1.6 ms on Windows, same machine), so the Linux
  side fell behind its schedule by seconds. Its offset sat near -85 ms, while the Windows side waited and stalled
  and took the rollbacks. Before, Windows host vs WSL guest, --lag-ms 50 --padgen 7: Windows 1618 rollbacks /
  541 stalls / 297 waits, WSL 36 / 0 / 0, WSL tick lateness mean 7.5 s. Fix: Linux snapshots use the kernel's
  soft-dirty bits (/proc/self/pagemap bit 55, cleared once per refresh through /proc/self/clear_refs, after a
  self-test; a read between clears sees a superset). The statics use them too. `MELEE_SNAP_NO_SOFTDIRTY=1` turns
  this off. After: WSL tick 6.8 ms (9.5 ms with rollbacks at lag 50). Same run: Windows 1428 / 10 / 32,
  WSL 1822 / 0 / 33, offsets within ±17 ms, CSV-EQUAL. Windows sleep was not a cause: tick wake lateness averages
  0.4 ms on Windows (std's sleep uses a high-resolution timer). slippi-netplay now prints the tick wake lateness
  and the work per tick.
- MELEE_SNAP_CHECK=1 fails in slippi-netplay with rollbacks on both Windows (range 2) and Linux (range 3), with
  or without soft-dirty. That failure was already there and is not covered here.

## slippi-netplay pads flushed at once (port/npsend, 2026-11-08)
- `play --netplay` already sends right after `run_tick` (above). slippi-netplay queued the frame's pad (`send_pad`, before
  `run_tick`) but ENet only put it on the wire at the next tick's `Client::poll` (`host.service`), ~16 ms later. Now
  `Client::flush` (`enet_host_flush`) runs right after the pads are queued, as Slippi Dolphin's ENet thread sends them
  without waiting a frame. Same packets, same frames, same delay; acks/pings still go out at poll.
  `MELEE_NP_LATE_SEND=1` keeps the old timing for A/B.
- np_pair.sh `--lag-ms 50 --padgen 7`, loopback, two runs each, host / guest:

| | before (`MELEE_NP_LATE_SEND=1`) | after |
|---|---|---|
| rollbacks | 1418/1417, 1396/1390 | 1393/1430, 1455/1439 |
| max depth | 7/7, 7/6 | 5/5, 4/4 |
| resim | 4096/4198, 4104/4096 | 2944/2875, 2819/3066 |
| stalls | 0/3, 3/0 | 1/0, 1/0 |
| waits | 35/35, 37/36 | 12/11, 10/8 |
| net ping (ms) | 101.2/101.0, 101.1/101.2 | 101.1/100.9, 101.0/101.0 |
| pad-ack ping (ms) | 133.8/133.4, 133.3/133.2 | 116.7/133.5, 116.8/116.9 |

  All CSV-EQUAL, 0 desyncs. The network round trip is unchanged (it excludes poll waits by design); the pad-ack ping drops
  ~16.6 ms (one frame), resimulated frames ~30%, depth 7 -> 4-5, waits ~3x fewer. Rollback count is unchanged: at 50 ms
  one-way the peer's pads are still ~3 frames late with delay 0.

## CPUs under two-peer rollback (Envoy milestone 0, risk R1, 2026-11-09)

`tools/rust-port/envoy/m0_np_envoy.sh` (on `play_pair.sh`): two `melee play --netplay` peers on loopback, scripted pads on
ports 1-2 (no OS input), two CPU9 seats on ports 3-4 (`--cpu falco/9,samus/9`, agreed in the handshake), 30 ms inbound
delay and 3 % loss on each peer, the tag mod (partners Marth / Peach, D-pad-down holds in the scripts) and the stage_switch
mod (C twin) shifting the stage every 1800 frames, a 4-stock / 240 s match:

* 14213 frames finalised on both peers, **0 with different hashes**, 0 session / checksum desyncs;
* 2248 host rollbacks (max depth 3) and 124 guest rollbacks: the CPUs were resimulated thousands of times;
* 7-8 stage-switch executions per peer (resimulations included) and a tag on both peers;
* the host's recorded replay plays back to the same final hash (029B8A45).

An earlier run without the tag landing (14637 frames, 2380 rollbacks, 8 switch executions) was also 0 differing hashes.
With the in-place tag prototype (`TAG_INPLACE=1`, notes/envoy-tag-swap.md): 7503 frames, 0 differing, 1210 rollbacks.
So R1 holds for CPUs + stage shifts + a tag; not yet covered: an Envoy-armed run (the reward hold, the boss) over two
peers, which needs the `envoy=` handshake token (milestone 6).

## Particle-bank memo outliving a decode (port/desync1, 2026-11-13)
- Symptom (Linux soak, envoy `switch_torture.sh` fight 3, `v3_slice` loop3): synctest full-hash mismatches with the
  curated hash equal (744 at depth 4 from frame 3088, right after a stage switch), values varying run to run; and
  under load an endless busy-spin after a stage switch (perf: `dat_custom::ptcl_cmd` -> `memo` -> hashbrown probe).
- Cause: `dat_custom::BANKS` (the particle cmd/tex bank memo) is a thread-local whose HashMap table is a game-arena
  block. On the in-place decode path (`archive::host_parse` when the asset service is absent: every non-Windows
  build, since the recording heap is Windows-only) it lived across frames, trimmed per file by `forget_banks`. A
  snapshot load rewinds the arena but not the thread-local, so after a rollback the map pointed at a rewound table:
  lookups hit entries from the discarded timeline (the resimulated stage load skipped building banks the first pass
  built: different heap layout, the full-hash mismatch) or probed a table whose control bytes had been overwritten
  (the endless probe). Windows normal runs use the asset service, whose `begin_prepare`/`end_prepare` already reset
  the memo per decode, so they were unaffected.
- Fix: the memo lives for one decode on every path (`dat_custom::reset_banks` before and after the in-place decode).
  `MELEE_ASSET_SERVICE=off` runs the in-place path on Windows (repro: 744 mismatches before, 0 after at depths 4/7).
- `MELEE_SYNCTEST_DIFF=1` prints the page diff (first pass vs resimulation) at the first synctest mismatch.

## Mod content identity (port/netid, 2026-11-13)
The handshake's "global data" word (`play_net::mods_identity`) used to fold each mod's file paths and sizes
(`ModSet::fingerprint`): two installs with a same-size edit to an animation, script or data file matched and desynced.
It now hashes contents (`rust/melee_data/src/netid.rs`):
- **What**: every regular file under each mounted mod's folder (the folder holding `mod.json`: `files/`, `geno.json`,
  `anim_overrides`, `script_overrides`, wasm, anything a future loader reads). No hand-kept list; dot-files and
  dot-folders are skipped, and never mounted (`Overlay::scan`). `files` can be a link, but no folder in it. Wasm code
  mods (`MELEE_WASM_MODS`), Geno salts and gameplay codes enter as before.
- **Left out**: costumes and stage looks that pass their checks (`play_net::is_cosmetic_mod`), but not one with a file
  of the same name as a mod that counts: the order of the two says which file the game reads (`Mods::shares_a_name`).
- **Order and normalisation**: relative path with `/`, ASCII-lowercased, sorted bytewise; mod ids sorted lowercased. The
  directory listing order, the OS separator and timestamps never enter. Text files (`.lua .json .md .txt .wgsl .csv .cfg
  .toml .xml .glsl .yml .yaml .ini`, as `fingerprint_size`) hash with CR LF folded to LF (a lone CR is kept); binary
  files hash exact bytes. Two names differing only in case both count. Hash: FNV-1a 64 (the handshake's own; no crate).
- **Cache**: `<mods>/.netid-cache`, path + size + mtime (ns) -> hash. It can go stale only if a file is rewritten with
  the same size and its mtime restored to the nanosecond, so **netplay connect never trusts it** (`Mode::Force`
  re-reads every byte and refreshes the cache). Spectator identities use the cache (`Mode::Cached`). The log says
  `netid: N mod(s), F file(s), R read, C from cache, T ms (Force|Cached)` and one `netid file <mod>/<path> <hash>`
  line per file, so two players can diff their logs to find the file.
- **Refusal text**: the description lists `id#hhhhhhhh` per mod (low 32 bits of the mod's digest). The guest compares
  the host's list with its own (`melee_net::mods_diff`): `different global game data: mod X differs (host 1a2b3c4d, you
  5e6f7a8b); only the host has Y; only you have Z; host has: ...; you have: ...`. The wire is unchanged (the host's
  refusal still carries only its own list), so the host side does not learn which mod the guest has.
- **Hot reload**: connect computes the identity, then `netid::freeze()`; the lock lives in the `NetDriver` and thaws
  when it is dropped. Every hot reloader must check `netid::frozen()` and refuse with `netid::FROZEN_MSG`
  (`geno_host::Reload` does). A file changed on disk mid-session is therefore not read until the session ends; it
  enters the next connect's forced hash.
- **No mods**: the word stays 0 / "no mods", so vanilla peers and existing replays are unchanged.

## --np-css multi-match sessions (2026-11-21, port/netfix)
- **Held first room timed out after long menus.** The first match's room is opened at the connection and held
  (`hold_start`) through the character and stage select; a held session sends nothing and is not polled then (the
  lockstep checks liveness). On release its silence clock still counted from before the menus, so menus of 90 s
  (`HOLD_TIMEOUT_MS`) or more killed match 1 at its first poll ("peer timed out" on both peers). `Net::release` now
  restarts the clock. Seen with the stage-seek scripts (89.6 s of menus); real players at the CSS hit it the same way.
- **The third-match drift was the test scripts.** css_pair's pad scripts were open loop: a results screen detour that
  only some matches show (scene kind 39) shifted every later press, so START landed on the CSS, the SSS opened early,
  the pick went to the wrong stage and the guest's script ended a match early (the host then lost the peer). The
  fastpick SSS moves also missed Dreamland in netplay. Hashes stayed equal throughout (not an engine desync).
  Pad scripts now take `until <scene> [buttons on period]` and `seek <stage_kind> sx sy [on period max]` lines
  (melee_platform::script; the scene flow publishes the scene and the SSS hover); gen_css_scripts.py's NP_CSS_STAGES
  scripts wait for the CSS and the match and seek each stage by its hover. `play: netplay ...: started (... match N,
  stage ext K)` and `tick N: sss hover K` show what was picked.
- The DL->FoD CSS hang itself was fixed in 9e070c9e4 (lbdvd preload waits fire the compaction alarm); no repro since.

## Slippi spectating (port/slpspectate, 2026-11-22)
- Online play (2026-12-05): a Slippi online session serves live_out.rs's feed on 127.0.0.1:51441 instead (one feed per run;
  the netplay default moved to 41441), see notes/slippi-online.md 19.8.
- Broadcast: while a match is exported as `.slp` (`--slp`, the launcher's `--replay-dir`), melee/src/slippi_spectate.rs serves
  Slippi Dolphin's spectator feed on 127.0.0.1 (settings `slippi_spectator` default on, off under YouGame; `slippi_spectator_port`
  default 51441), as Hero's `slippi_spectate.cpp`: ENet, JSON `connect_request` / `connect_reply` / `start_game` /
  `game_event` (base64 event groups) / `end_game` / `menu_event`, sorted keys, late clients caught up from the game's start.
  Protocol state is `melee_net::slippi_spectate` (our own code, unit-tested). slp_export hands it each group it writes, so a rollback
  run feeds only confirmed frames; the feed never touches the game.
- melee_net ENet gained reliable fragments (SEND_FRAGMENT send + reassembly; tests/enet_fragments.rs, 70 KB packets): a 4-port
  Ice Climbers frame is over one datagram.
- Watch: `melee slp-spectate --connect 127.0.0.1:PORT --out FILE.slp` writes the feed as a `.slp` (raw length 0 while in progress,
  replaced atomically every 100 ms). `melee play --replay FILE.slp` on a file still being written plays it as it grows (slp_play live
  mode, `Player::reload_slp`), which is what Hero's launcher "Watch live" does with the Slippi Launcher's Spectate folder (it passes
  the same `--replay` args, already mapped by launcher_compat).
- Proof (loopback, scratch/specaudio/specrun.sh): CPU Fox v Marth, 2400 frames, broadcasting on a test port; our spectator and our live
  viewer at the same time. Spectator raw == player's .slp raw (783191 bytes); the live viewer's per-frame hash CSV == `golden --slp`
  on the player's file, 3001/3001 rows; the same match with the feed off gives a byte-identical .slp (no effect on the match).
- Not done: the Slippi Launcher reading our feed (real Launcher / slippi-js against our ENet is untested here); watching a remote
  player's broadcast needs the Slippi Launcher and Slippi's broadcast servers (real servers, real people), so our part is the
  Spectate-folder file it writes. Menu frames are not fed (our export has no menu events).

## Slippi broadcast viewer (slpviewer, 2026-12-05)
`melee slippi-viewer` receives Slippi broadcasts headlessly: the Slippi Launcher's Spectate page without the Launcher,
a window, a GPU or an ISO. The ladder server runs it on Linux in place of a signed-in Launcher with Spectate Remote
Control. Code: `melee_net::slippi_viewer` (protocol state `Viewer`, file writer `SlpWriter`, loop `run`); CLI in
melee/src/slippi_spectate.rs (`viewer_cmd`), dispatched in main.rs before saves, YouGame or any window.

```
melee slippi-viewer (--refresh-token-file PATH --firebase-api-key-file PATH | --token-file PATH) --out-dir DIR
                    [--server wss://...] [--notify http://127.0.0.1:PORT/PATH] [--poll-secs N]
```
- `--server` (or `SLIPPI_WS_SERVER`): Slippi's broadcast WebSocket. It is a build-time secret of the Launcher (its public
  source only has `SLIPPI_WS_SERVER=example`), so the owner supplies it; `wss://` needs a `real-net` build (owner builds).
  Plain `ws://` is refused except to a literal 127.x address (a local test server): the bearer token never goes out
  unencrypted.
- `--refresh-token-file` + `--firebase-api-key-file` (the service's way): the viewer account's Firebase refresh token
  and the Slippi project's Firebase web API key, one line each. The viewer signs itself in and stays signed in (below).
- `--token-file`: instead, a one-hour Firebase ID token that something else keeps fresh; re-read on every (re)connect.
  The two are mutually exclusive (the CLI refuses both at once). Neither token is ever logged.
- `--out-dir`: one folder per broadcast (`DIR/<broadcastId>/`), a `Game_yyyyMMddTHHmmss.slp` per game (UTC; a second
  game in the same second, as in one catch-up batch, gets `-2`, `-3`: a file is never overwritten). The Launcher
  writes every broadcast into one Spectate folder; two broadcasts of one game start in the same second and collide there
  (docs/ladder.md in the ladder repo), so this keeps them apart.
- `--poll-secs`: the list interval, never under 30 s (the Launcher's auto refresh).
- Logs one line per broadcast start / stop and per game file; nothing on stdout.

**Protocol** (Launcher src/broadcast/spectate_manager.ts, as the viewer speaks it): one WebSocket, subprotocol
`spectate-protocol`, headers `api-version: 2` and `authorization: Bearer <token>` (:98-101, :186); nothing else is
sent (the `websocket` npm client adds no User-Agent or Origin, and neither do we). `{"type":"list-broadcasts"}` (:194-198)
-> `list-broadcasts-resp` `{broadcasts:[{id,name,broadcaster:{name,uid}}]}` (:162-169, types.ts:4-11);
`{"type":"watch-broadcast","broadcastId"}` (:264-269) -> `events` `{broadcastId,cursor,events:[{type,payload}]}`
(:46-88): `start_game` opens the game, `game_event` payloads (base64) go to the writer only while a game is open,
`end_game` ends the file. The message's `cursor` is kept; after a reconnect every open broadcast is watched again
with `startCursor` (:115-128). `{"type":"close-broadcast","broadcastId"}` stops one (:201-210).

**Files** are slippi-js's `SlpFileWriter` / `SlpFile` / `SlpStream` (AUTO mode), so a file is what the Launcher writes:
a new file at each Message Sizes (0x35) event, whole events only (a partial one waits for the next payload; bytes of
unknown or zero-size commands and `HELO\0` are skipped), the event written then the file ended at Game End (0x39);
header `{U\x03raw[$U#l` + length 0 while the game goes on, then the metadata (`startAt` ISO ms, `lastFrame`,
`consoleNick` "unknown", `players{i{characters{id:frames}, names{netplay, code}}}`, `playedOn` "network") and the
raw length patched at offset 11. Names are decoded from Shift-JIS for ASCII, fullwidth forms and kana; a name with
kanji gets U+FFFD where slippi-js (full cp932) has the character: only that metadata string differs.

**Behaviour as one Launcher viewer.** One connection; the list on connect and every 30 s
(use_auto_refresh.ts:5 `AUTO_REFRESH_INTERVAL_MS`); every listed broadcast watched (the Launcher's user clicks Watch;
remote-control clients do the same); a broadcast missing from two lists in a row is closed (`close-broadcast`, the
file ended). On any disconnect: reconnect after 2 s, doubling to 5 min (the broadcaster's own retry,
broadcast_manager.ts:18, :162-172), reset after a link that held 60 s; the Launcher reconnects at once with a fresh
token after an abnormal close (1006, "auth token expired", spectate_manager.ts:139-144) and drops everything after a
normal one, but the viewer always resumes, so a server restart loses no game. An `events` message without a usable
cursor keeps the last one. A `start_game` / `end_game` forgets a partial event and the size table, so a broadcaster
that dropped mid-event cannot eat the next game. Messages up to 64 MiB are read and parsed (`Json::parse_capped`) and
fragmented messages are joined (slippi_mm `Ws` gained both: a catch-up `events` answer carries a whole game). A dead
link is noticed: no message for `2 x poll + 15 s` (the list is answered every poll; pings do not count) redials. Each
read waits at most 250 ms, so pings or a slow drip never hold up the stop flag or the poll; control frames over 125
bytes or fragmented are a protocol error (no echo of a huge ping); the handshake has one deadline (10 s). At most 512
broadcasts are watched at once.

**Tests**: melee_net/tests/slippi_viewer.rs, a fake broadcast server on loopback: two broadcasts at once, 3000-frame
synthetic recording, fragmented messages with a ping between pieces, a 2 MB catch-up message, the connection dropped
mid-game with no close frame; and the review's regressions (`reg_*`: a 17 MiB catch-up, two games in one second,
`ws://` off loopback, a ping-only server, a 4 KB ping, a partial event across games, a missing cursor, the broadcast
cap, stale fragments, a frame-length overflow, a split HTTP status line). Asserts one socket at a time, the three headers, resume with `startCursor`, and each
file byte-identical to the source events with slippi-js's header and metadata; the token is in no notice. Unit tests
in slippi_viewer.rs (writer, names, ISO time, the two-miss close).

**Staying signed in** (`melee_net::slippi_token`, slpviewer 2026-12-05). A Firebase ID token lasts an hour; the
Launcher renews it through the Firebase SDK (`getIdToken()`, auth.service.ts:158). With `--refresh-token-file` the
viewer does the same exchange itself: `POST https://securetoken.googleapis.com/v1/token?key=<web API key>`, form body
`grant_type=refresh_token&refresh_token=...`, answer `id_token`, `expires_in` (s), `refresh_token`.
- When: at start, then 5 minutes before the ID token expires (a new token waits for the next connect; the link is
  not dropped for it), and after a drop without a close frame or an upgrade refused with 401/403 (the Launcher's
  1006 "auth token expired", spectate_manager.ts:139-144).
- Rotation: a new `refresh_token` in the answer is written back atomically (a temp file beside it, mode 0600,
  fsync, rename over). The folder must be writable by the service (the unit below).
- Failure: retried from 5 s, doubling to 10 min; each failure is one line, `token refresh failed (HTTP n)` (or the
  network error kind), never a body. After 24 h of failures the viewer exits 1, so systemd restarts it and the
  failure shows in `systemctl status` / alerts.
- Secrets: neither token, the API key nor an answer's body is in a log line, notice or error. On Unix the token file
  gets a startup warning when group or others can read it. Only `https://securetoken.googleapis.com` is contacted (TLS
  via `melee_net::https`, public addresses only, certificate checked); the library's endpoint override, for tests,
  takes only `http://127.x`.
- The web API key is not in the public Launcher source (`.env.example`: `FIREBASE_API_KEY=example`; the build
  injects it), so it comes from `--firebase-api-key-file`. It is a public client key (it ships inside every
  Launcher), not a secret; the owner's steps below take it from his own Launcher's stored login, which names it.
- Tests: melee_net/tests/slippi_viewer_refresh.rs (fake token endpoint and broadcast server on loopback): refresh
  before expiry without a reconnect, rotation saved (no temp file left, 0600 on Unix) and used next, a fresh token
  on the connect after a drop, `HTTP 400` logged without its body and the give-up, endpoints off Google's host or
  loopback refused before any connection; no token, key or body text in any log line.

**Getting the refresh token (the owner, on his own PC; agents never read these files).** The Launcher keeps its
Firebase login in its IndexedDB (multi_account.service.ts: one database per signed-in account,
`firebaseLocalStorageDb:app-account-<uid>`); each entry has the key `firebase:authUser:<web API key>:...` and the
account's `refreshToken`.
1. In the Slippi Launcher, be signed in to the ladder's Slippi account only (sign out of other accounts). Sign out of
   it and back in once, so the login is freshly written.
2. Quit the Launcher completely (tray icon too).
3. In PowerShell, run (it copies the store, writes the two files, and prints only counts and lengths):
   ```powershell
   $src = Get-ChildItem "$env:APPDATA\Slippi Launcher\IndexedDB" -Directory | Where-Object Name -like '*.indexeddb.leveldb'
   $dst = "$env:USERPROFILE\slippi-viewer-login"; New-Item -ItemType Directory -Force $dst | Out-Null
   $text = ($src | Get-ChildItem -File | ForEach-Object { [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($_.FullName)) }) -join "`n"
   $rt  = [regex]::Matches($text, 'AMf-vB[0-9A-Za-z_-]{100,}') | ForEach-Object Value | Select-Object -Unique
   $key = [regex]::Matches($text, 'AIza[0-9A-Za-z_-]{35}') | ForEach-Object Value | Select-Object -Unique
   "refresh tokens found: $(@($rt).Count) (lengths $(@($rt | ForEach-Object Length) -join ', ')); API keys found: $(@($key).Count)"
   Set-Content -NoNewline -Encoding ascii "$dst\slippi-refresh-token" @($rt)[-1]
   Set-Content -NoNewline -Encoding ascii "$dst\firebase-api-key" @($key)[0]
   ```
   Expect 1 refresh token and 1 API key. More than one refresh token: another account is still stored; sign it out,
   repeat 1-3. None: the store keeps it compressed; repeat step 1 (a fresh sign-in is written uncompressed) and 3.
4. Copy the two files to the VPS over SSH (`scp`), into `/etc/ladder/slippi-refresh-token` and
   `/etc/ladder/firebase-api-key`; then on the VPS `chown ladder: /etc/ladder/slippi-*` and `chmod 600` them, and
   delete `%USERPROFILE%\slippi-viewer-login`.
5. Keep the Launcher signed in or not, as you like: signing out of the Launcher does not end the viewer's session.
   Changing the account's password does (Firebase revokes its refresh tokens); then repeat 1-4.

**Running on Linux** (systemd, a user without a login shell; `/etc/ladder` owned by it, mode 700, so a rotated
refresh token can be written back):
```
# /etc/systemd/system/slippi-viewer.service
[Unit]
Description=Slippi broadcast viewer (melee slippi-viewer)
After=network-online.target
Wants=network-online.target

[Service]
User=ladder
Environment=SLIPPI_WS_SERVER=wss://<from the owner>
ExecStart=/opt/melee/melee slippi-viewer --refresh-token-file /etc/ladder/slippi-refresh-token --firebase-api-key-file /etc/ladder/firebase-api-key --out-dir /var/lib/ladder/spectate --notify http://127.0.0.1:8791/ladder/internal/slp
Restart=always
RestartSec=5
NoNewPrivileges=yes
ProtectSystem=strict
ReadWritePaths=/var/lib/ladder/spectate /etc/ladder
PrivateTmp=yes

[Install]
WantedBy=multi-user.target
```
`chown -R ladder: /etc/ladder; chmod 700 /etc/ladder; chmod 600 /etc/ladder/slippi-refresh-token
/etc/ladder/firebase-api-key`; `systemctl enable --now slippi-viewer`; logs in
`journalctl -u slippi-viewer`. A stop (SIGTERM) leaves the game in progress as Slippi leaves a live file (raw length
0, no metadata): readers that take a live Dolphin file read it.

**What the ladder server changes** (melee-autobracket `crates/ladder_viewer`; done there in e60a7ee,
`[ladder.viewer] source = "slippi-viewer"`, a separate loopback listener `notify_listen`, default `127.0.0.1:8791`,
path `/ladder/internal/slp`; `--notify` must be `http://<notify_listen>/ladder/internal/slp` and `--out-dir` the
ladder's `out_dir`): instead of a client
of the Launcher's Spectate Remote Control (`ws://127.0.0.1:49809`, `list-broadcasts-request` /
`spectate-broadcast-request` / `new-file-event` / `game-end-event`), it takes `--notify` POSTs (JSON, one per event,
`Content-Type: application/json`):
- `{"op":"broadcast-start-event","broadcastId","name","broadcaster":{"name","uid"},"dir"}`
- `{"op":"new-file-event","broadcastId","name","broadcaster":{...},"filePath"}`: a game began; the file grows
- `{"op":"game-end-event","broadcastId","name","broadcaster":{...},"filePath"}`: the file is complete
- `{"op":"broadcast-stop-event","broadcastId","name","broadcaster":{...},"reason"}`

`new-file-event` / `game-end-event` keep the remote control's names and `filePath`; the broadcaster (name, uid) is
now in every event, so the ladder maps a file to a player without a list call. Watching is automatic (every
broadcast sent to the viewer), so `WatchPolicy` / `one_per_set` and `max_watching` become filters on which files to
ingest. Without `--notify`, scanning `--out-dir/*/Game_*.slp` (a finished file has a non-zero raw length at offset
11) is enough.
