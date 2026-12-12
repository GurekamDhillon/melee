# Audio (melee_audio and the audio proofs)

Moved verbatim from RUST_PORT.md (original lines noted per block). Current truth: docs/rust-port/STATUS.md. Append new notes here, not in RUST_PORT.md.

<!-- RUST_PORT.md lines 400-417 -->
## Platform track, night 3 step 4: melee_audio connected (2026-10-21)
- `melee_audio::Sound` = AX + 16 MB ARAM + the synth.c and axdriver.c state; `Sound::boot(fs, banks)`
  is lbAudioAx's audio init (HSD_AudioInitMultiPStream, reverb-std 1.88 on aux A, delay on aux B,
  three banks, stereo, `/audio/us/smash2.sem`, `/audio/us/main.ssm` into bank 0). `sub_frame()` =
  HSD_SynthCallback (8-node sweep, envelope, AXDriverCallback, PStream clock) + the AX mix.
- Sim side: `melee_audio::sim::{install, lbaudioax_800237a8, lbaudioax_80023870, lbaudioax_80024b94,
  virtual_frame, Output}`. `melee golden --audio` installs it and sets the fighter hooks (minimal
  call-site change in rust/melee: Cargo.toml dep, main.rs). The golden's frames never reach a sfx
  call yet, so its CSV is unchanged.
- Audible check: `cargo run -p melee_audio --release --bin sfx_play -- --iso <disc> [--id 0xC1]
  [--bgm menu01.hps] [--wav out.wav] [--scan N]`. `--scan` lists each main.ssm script's handle,
  length and peak headless.
- Floats: axdriver's sqrtf/powf are the game's (melee_runtime gekko::sqrtf, lb_00ce::powf),
  synth's sqrtf_accurate is gekko's; no fused site in either file.
- Left: a C oracle for synth/axdriver (needs the game-TU retarget pipeline), group 1's lbAudioAx
  tables (bank lookup, SSM-per-scene loading, fighter voice limiter 80026510/800265C4), a mixer
  thread, user listening test.


<!-- RUST_PORT.md lines 1329-1342 -->
## Platform track, audio proof (plat-audio, 2026-10-24)
- C side: `MELEE_AUDIO_TRACE=<path>` (shim_ax.c `gw_ax_trace`) logs every game-facing axdriver.c / synth.c call
  (`<sub-frame> OP args`; START with its returned handle, KO*, PAN/VOL/PITCH/MIX, MIXGRP, PAUSE/RESUME, PSTART,
  UAV, SSV); calls made inside the synth callback are not logged. With `MELEE_TURBO=1` + `MELEE_AUDIO_DUMP` the C
  mix is on the virtual 5 ms clock and run-to-run identical (two runs: identical trace and WAV).
- Port side: `melee_audio::replay` + `sfx_replay` bin replay a trace into the Sound (boot, `lb_audio_ax_80028690`
  scene init, `lb_load_announcer` = gm_LoadAnnouncer / nr_vs.ssm, match banks) and `--check` against the C WAV.
- Result (pad_fixed.lua Falcon v Fox FD, 6106 sub-frames = 30.5 s): 1953920 samples, 0 differ, 176/176 voice handles
  equal; `melee_audio/tests/replay.rs` pins the trace + C mix fingerprint (needs the disc).
- Fix found by it: the C runs in sound mode 0 (mono, `OSGetSoundMode` shim); the port's boot forced stereo.
- Not yet: the native sim's own SFX calls (golden --audio) match the C bit for bit only up to the first
  game-driven sound (sub-frame ~2003; the sim does not issue the announcer/entry sounds yet), so the end-to-end
  native capture is not equal; positional/KO/PAN paths unused in this scenario (no trace lines).


<!-- RUST_PORT.md lines 1488-1549 -->
## Platform track, audio round 2 (plat-audio, 2026-10-25): pause and time-up proven against the C mix
- No OS input anywhere: every run below is `melee golden --audio --idle-pads` (headless, virtual DSP clock) against the C build
  on `MELEE_TURBO=1` + `MELEE_AUDIO_DUMP` with Lua pad scripts. `golden` gained `--idle-pads`, `--cpu LEVEL`, `--pause F:T`
  (START after logic frame F, resume T-F frames later, the audio running on the held frames) and `--time-secs N` (the clock).
- Pause (pad_pause.lua, C trace `pse`): PAUSE x4 + the pause sound + duck at sub-frame 1110, RESUME at 1510, the indicator's
  sound (menu sound 4) two frames after the resume. 2440 sub-frames, 0 samples differ (`native_pause_resume_mix_equals_c`).
- Time-up (pad_idle_long.lua, 1 minute, Falcon v Fox FD): the clock starts when Go has played out (`go_frame + 40`), callouts
  5..1 on the 60 frame marks before `clock_end`, the sim holds from `clock_end - 1`, then fn_8016C7F0's audio: AXDriverStop
  (music fades), KOALL, lbAudioAx_80024C84, lbAudioAx_80024D50 (the reset twice), and TIME! nine frames after the hold. 12856
  sub-frames identical (`native_timer_callouts_and_time_up_mix_equals_c`); the C then loads sudden death (a new scene).
  The play loop used `frame >= secs*60` for the time-up, 124 frames early; it now uses `audio::clock_end`.
- `Audio::match_leave` is once per match (`in_match`), and undoes the pause duck only when it is on (a normal leave emits no extra RESUME).
- Still open: GAME! (stock-out) call timing and leave order unproven; results/sudden-death scene audio; the sound-options volume
  settings and positional SFX through the live `melee play` loop have no C capture compared yet (positional/KO paths are in
  `melee_audio::posobj` and covered by the trace replays only where a scenario triggers them).

- Round 3 (plat-audio, 2026-10-25): re-verified after merging port/platform-integ: `melee_audio` (14) and the 4 `audio_match` tests pass, all headless. Master volume
  (`MELEE_VOLUME` / audio.cfg, applied as output gain only, so `MELEE_AUDIO_DUMP` stays full scale as in shim_ax.c) is ported in `output.rs`. GAME! cannot be compared yet:
  the native sim has no KO / blast-zone / death path (only the C build can `gd.teleport` a fighter out and `gd.set_stocks 1`), so a stock-out capture needs the
  fighter Dead* states first. Results / sudden-death scene audio and in-game menu sounds depend on the stand-in ui.rs menus.
- Round 4 (plat-audio): merged port/platform-integ again; added `output::tests::master_volume_env_clamps_and_sets_gain` (MELEE_VOLUME parse/clamp like gw_Audio_Volume, gain = pct/100 on the device path); 15 melee_audio tests pass, headless, no OS input. Open items unchanged (GAME! needs sim death path; results/sudden-death/menu audio need the real menus).

## Platform track, audio round 5 (plat-audio, 2026-10-25): menu / title / results / sudden death replayed against the C mix
- No OS input, headless (`MELEE_TURBO=1`, virtual DSP clock, Lua / text pad scripts). The C trace (`MELEE_AUDIO_TRACE`) gained the
  ops a scene-spanning capture needs: `BANKREQ path bank entry` / `BANKDONE entry bank` (HSD_SynthSFXLoad request and its
  completion), `BANKUNL` / `BANKDFL` (unload, deflag), `DSTOP` / `DPAUSE` / `DRESUME` (AXDriverStop/Pause/Resume), `SHDR` / `SDATA`
  (the HPS start's deferred DevCom completions: header, first block). `MELEE_AX_DBG=<lo>-<hi>` prints the C mixer's per-voice
  state (and every AXSetVoiceVe / VeDelta) for those sub-frames on stderr.
- Port side: `replay` applies them (`Sound::defer_stream` is turned on by a trace that has SHDR: PSTART then waits for the
  recorded completions); `Sound::boot_engine` / `replay::boot_bare` = the audio engine with nothing loaded, so a trace brings
  its own banks; `sfx_replay --bare`.
- What it found: AXDriverPause right after a stream start (opening.hps) runs between the start and the first-block completion, so
  the C starts the voice from volume 0 with a ramp (flags 14 at the first-data callback); the port completed the start
  synchronously and was +-1..3 off for 8 sub-frames. With the completions replayed in place: 0 samples differ.
- Proven sample for sample (`melee_audio/tests/replay.rs`, needs the disc): opening movie + title + attract demo (16412 sub-frames,
  opening.hps, per-scene fighter banks, nr_vs, greatbay.hps); CSS cursor / A / B / START clicks (5650); Falcon v Fox FD stock-out
  with GAME!, the KO and the results screen with its victory theme (5780, 18 handles equal); one-minute time match through TIME!
  into the sudden-death scene (18233, 29 handles equal). Two C runs of the KO capture give identical trace and WAV.
- Fixed: `melee/tests/audio_match.rs` shared one temp dir between its three falcon_fox scenarios and failed ~1 run in 3 when run in
  parallel; each scenario has its own dir now (8 parallel runs pass).
- Still open: the native sim cannot issue the GAME! / KO / results calls itself (no death path), so those are proven for the audio
  engine given the C's calls, not for the sim's call timing; the Atlas main menu / SSS / trophy screens were not driven (the
  title Start lands in the Atlas menu scene; navigating it by pad script was not worked out); volume settings are output gain
  only (the C dump is full scale by design); nothing was listened to.

## Platform track, audio round 6 (plat-audio, 2026-10-25): retail main menu, stream block refills chunk by chunk
- Reached the retail main menu headless: `MELEE_ATLAS=0`, `MELEE_TURBO=1 MELEE_UNATTENDED=1`, Lua pad script: A past the memory
  card and movie, START at the title, A through the unlock notices until `GS_FRONTEND`, stick up/down on the menu, A into `GS_MENU`
  (1P / VS), B back. (Run `tools/port/run.sh` WITHOUT `--test` for this; `--test` runs the self-test suite instead. Export
  `GW_MELEE=<worktree>` too or build.sh builds the shared `melee/` checkout.)
- Mismatch found: 31 sub-frames differed (max 9267) where one HPS stream replaced another (s_info1 -> s_info2 ...). The new
  stream's first master-clock tick refills the next block into the slot the OLD stream is still fading out of. The C moves that block
  as DEVCOM_BUF_SIZE (16 KB) ARQ chunks, one per DVD completion, so the old voice kept its data for ~7 sub-frames; the port wrote the
  block at once. New C trace ops: `HHDR` (HSD_SynthPStreamHakoHeaderCallback), `HDONE` (HSD_SynthResetStreamCounters), `DCHUNK n`
  (each 0x23 DevCom chunk's ARQ post, devcom.c). The replay applies the header at HHDR, each chunk at its DCHUNK, the counters at
  HDONE (`Sound::refill_chunked` / `defer_refill`; traces without these ops keep the synchronous refill).
- Pinned: `melee_audio/tests/replay.rs::frontend_menu_streams_mix_equals_c` (4483 sub-frames, 17 handles, 0 samples differ, needs
  the disc). melee_audio (15 unit, 2 oracle, 8 replay) and melee audio_match (4) pass. Two C runs gave identical WAVs.
- Still open: the older four captures were not re-recorded with the new ops (they match with the synchronous refill); the SSS, trophy
  and Atlas menus were not driven; nothing was listened to. Debug aid: `MELEE_REPLAY_DBG=lo-hi` prints the port's per-voice mixer
  state like the C's `MELEE_AX_DBG`.


<!-- RUST_PORT.md lines 1667-1675 -->
## Platform track, audio round 7 (plat-audio, 2026-10-25): driving past the main menu (no new capture)
- Run recipe gotchas for headless menu captures: pass `MELEE_PAD_SCRIPT` / `MELEE_AUDIO_*` as `E:/...` paths (an MSYS `/e/...`
  path silently loads no script and the run idles to the timeout), and seed a fresh sandbox with a copy of an existing
  `runs/<x>/card` (a sandbox without a memory card never leaves the card notices).
- From `GS_FRONTEND` the A button goes Versus -> Melee -> the Lua-hosted character select (the kit UI, scene name stays
  `GS_FRONTEND`). Scripted A / stick down / START presses (3 or 8 frames, up to 200 frames of waiting) did not change that screen
  in turbo (screenshots identical), so the SSS and the match start were not reached this way. Next step if wanted: an in-engine
  scripted-input hook for the kit UI, or `MELEE_SCENE` presets for the retail SSS. No audio fixture was added this round; the
  six pinned captures still match the C mix sample for sample. Nothing was listened to.

## SFX parity (port/sfxparity, 2026-11-02): every in-match sound reaches the mixed stack
- Method: the C build's `MELEE_AUDIO_TRACE` and `melee golden --audio --audio-trace` (same `<sub-frame> OP args` format) for the 4
  goldens + stage_03_stadium, stage_14_temple, items_hi_battlefield; compared as op sequences with voice handles masked and time re-based
  on the first START (scratch tool, not committed). Run golden with `MELEE_ENGINE_RENDER_AUDIO=1` against a C capture that rendered:
  the headless engine (no render pass) diverges from the goldens at frame 142 of cpu_fox_falco_dl.
- Found silent (calls reaching melee_runtime's own, unmixed lbaudio_ax/axdriver/synth): hit sounds (lbColl_80005BB0 called
  lbAudioAx_80024184 directly), hooks the bridge generator never saw (crowd, several stages, ifcoget; it read only the link table),
  and the scene loop's lbAudioAx_80027DF8 (a stub: sound objects never stepped, so no positional PAN/VOL). Sound objects now step
  after HSD_GObj_RunProcs (the C's HSD_GOBJ_PLINK_AUDIO_AX procs), the same frame they start.
- Result: 0 op differences on 5 of 7 scenarios (peach_samus and marth_sheik with 0 timing skew; the others +-1 sub-frame, the load phase
  of each C capture). Stadium / Battlefield: 2 crowd cheers each (0x13E/0x13F) the C plays twice and the port once. un_803224DC falls
  off the end without a return in the C; the PC build evidently returns 0 there (knockback is not cleared, so the cheer fires again),
  where the GameCube (r3 = un_8032201C's result) and the port return 1. Left as is: the port follows the GameCube.
- Live output: mixer thread (time-critical, 1 ms timer) once the device opens; sinc resampler; 3-minute 4-CPU live match: 112226
  underrun frames before, 0 after (process at idle priority). Mix WAVs vs these new C captures: same mean level, envelope correlation
  0.60-0.81 (the C's BGM started earlier in its own load); the gate's bit-exact mix check (pad_falcon_fox_fd) still passes.
- Not bridged (no hook statics): gmtou_*, gm_17c0, hsd, vi* cutscenes; menus (mn*, gmtitle) left to the retail-menu work.

## Low-latency output (port/audio2, 2026-11-04)
- Measurement: `melee_audio::output::Ring` stamps each 5 ms sub-frame when it is pushed and, when the device callback
  takes its first sample, adds the ring residency to the device hold time cpal reports (`Ring::latency`). Printed by
  `melee play`'s end line and by the probe `cargo run -p melee_audio --release --example latency -- 20` (a quiet tone on the
  default device with the mixer thread's 1 ms top-up; no window, no input; MELEE_VOLUME honoured). Start-up excluded
  (a WASAPI stream can take ~1.4 s to start pulling).
- Measured on this machine (48 kHz shared WASAPI, 10 ms device period, two runs each, 20 s):
  default (unchanged: 60 ms cushion, default device buffer) mean 73.2 ms (min 64, max 83);
  `MELEE_AUDIO_LOW_LATENCY=1` (or `MELEE_AUDIO_MODE=low`) mean 27.9 ms (min 18.5, max 35.1), 1 underrun frame in 20 s,
  after which the cushion settled at 15 ms. Hero's source port defaults to a 40 ms software buffer (audio_buffer_policy.h)
  before the device; his build was not measured here.
- Low mode: 10 ms cushion, asks for a 5 ms device buffer (`cpal::BufferSize::Fixed`; falls back to the default if refused).
  cpal 0.15 has shared mode only (no WASAPI exclusive); the shared engine kept its 10 ms period here, so the request made no
  measurable difference (MELEE_AUDIO_BUFFER_MS=0/3/5 all 28.5 ms). MELEE_AUDIO_LATENCY_MS now goes down to 5 ms.
- Underruns: a starved callback decays from the last frame to silence over 2 ms and fades back in over 4 ms (no click);
  each underrun event widens the cushion by one sub-frame (max 40 ms in low mode, +40 ms otherwise), and 10 clean
  seconds give one back. Drift: when resampling, the step is steered by the ring fill against the cushion (max 0.2%).
- All of it is consumer side: the sub-frame sequence the mixer produces is unchanged, so the mix hash (gate:
  pad_falcon_fox_fd, 6106 sub-frames, 0xf4956676e79a4037) is unaffected.

## Audio controls (port/audioctl, 2026-11-22): Music / SFX sliders, output device, Hero's setting names
- settings.cfg `music` and `sfx` (0..100, default 100; `MELEE_MUSIC` / `MELEE_SFX` win), live in the overlay's AUDIO page. Applied in
  `ax.rs`'s mix to each voice's sample before its sends: the HPS stream voices (`Voice::music`, set in `pstream_first_data`) take the
  music gain, every other voice and the native clips the SFX gain. Process-wide atomics, not `Ax` fields, so a rollback load never
  rewinds them. At 100/100 the mix is untouched (bit for bit).
- Combining: device gain = `volume`/100 (audio.cfg / MELEE_VOLUME) x the host page gain (port/volcache's rule), and the music/SFX
  gains multiply per voice under it. port/volcache was not in rust-port yet: this branch carries only its hidden+MELEE_AUDIO_DUMP
  deviceless driver path (same code), not host_volume.
- Output device: settings `audio_device` (Hero's key) = a device name, empty = the system default (`MELEE_AUDIO_DEVICE` wins);
  applies after restart, as in Hero's page. The device list goes to the log at boot. Hero's launcher `audio_device` is a WASAPI
  endpoint id, so launcher_compat maps only `music`.
- Jukebox: Hero's (and Slippi's) jukebox plays the stage HPS on the host because Slippi's netplay codes mute the game's own stream.
  Our engine plays that stream natively, so the Music slider covers it; no separate jukebox was added.
- Proof: `melee_audio/tests/mix_gain.rs` (music 0 = the SFX-only mix exactly, SFX 0 = the music-only mix exactly, 50% = a quarter of
  the energy, 100/100 bit for bit); hidden CPU match runs with MELEE_AUDIO_DUMP: RMS music-only 2906, music 50% 1453, SFX-only 3316,
  both 4406 (= sqrt of the sum of squares), device enumeration in the log.

## Audio mode and buffer rows (port/a23-audio-latency, 2026-12-11)
- The AUDIO page's "Audio mode" (settings.cfg `audio_mode`: `auto` | `low`) and "Audio buffer" (`audio_buffer_ms`:
  `auto` | 5..100) are the two environment switches above (`MELEE_AUDIO_MODE`, `MELEE_AUDIO_BUFFER_MS`) as settings:
  `audio.rs` answers those two names from settings.cfg through `DriverConfig::from_lookup`, and the environment wins
  (cfg.rs's rule, the overlay's "MELEE_... is set" notice). `MELEE_AUDIO_LOW_LATENCY=1` and `MELEE_AUDIO_LATENCY_MS` stay
  environment only.
- Both are read when the output device opens, at boot: they apply on the next launch (as Hero's Audio mode; his buffer
  slider is live because his host reopens its own output, ours does not reopen cpal's stream mid-run).
- Auto = the port's default (60 ms adaptive cushion, the device's own buffer); Low latency = 10 ms cushion and a 5 ms
  device buffer. The buffer row's Auto keeps the mode's own buffer; a number replaces it (0..100 ms, the old clamp). On
  shared WASAPI the engine period (10 ms here) bounds what a small request gains (see the measurement above).
- Melee Unlocked (pc_settings.cpp 5556-5600, render_options.h 38-42): "Audio mode" Auto: Windows shared (recommended) /
  Low latency: Windows shared / WASAPI exclusive / ASIO (restart), "Audio buffer" a 5..120 ms slider shown in Low latency
  only, default 40 ms (a software buffer before the device; picking Low latency sets 30). We have no exclusive / ASIO
  backend (cpal 0.15 is shared mode only), so two modes; and our buffer is the device request, default the device's own,
  so the default stays Auto rather than his 40 ms. port-settings.ini `audio_mode` / `audio_buffer_ms` are not mapped
  (his numbering and meaning differ).
