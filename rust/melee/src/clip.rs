//! `melee clip`: a range of a Slippi replay rendered headless on the GPU and encoded by the GPU's hardware encoder
//! (the highlight-clips proof of concept). Offline only: nothing here runs unless the command is invoked.
//!
//! * **Playback** is `melee play --replay`'s setup (slp_play.rs: `slp_open`, `replay_modes_active`, `Engine::boot_vs`,
//!   `install_replay`, the same audio boot), with no window and no pacing: the ticks run as fast as the GPU allows.
//!   Frames before `--from` are simulated and not drawn (except a short warm-up for the EFB copies), so the sim is the
//!   playback's own, tick for tick.
//! * **Render**: the wgpu renderer on a headless target ([`melee_gx::render::Renderer::new`]), which must be an NVIDIA
//!   adapter. No CPU / software adapter is ever used: anything else fails loudly.
//! * **Video**: each frame of the range goes through the frame dump's async readback ring ([`crate::frame_dump::Dump::pipe`])
//!   straight into an ffmpeg child's stdin as raw RGB0, encoded by `h264_nvenc` (or `hevc_nvenc` / `av1_nvenc`,
//!   `--codec`). The CPU only moves bytes; the colour conversion and the encode are NVENC's. No software encoder
//!   fallback: a missing ffmpeg, encoder or NVIDIA GPU stops the run with a message.
//! * **Audio**: the headless mix (crate::audio, the 32 kHz capture) of the same ticks, written as a WAV and muxed in as
//!   AAC by a second ffmpeg pass (`-c:v copy`; audio on the CPU is fine).
//!
//! `--from` / `--to` are Slippi frame numbers (the replay's own, the first being -123); `--last SECS` instead takes the
//! replay's last SECS seconds.
use std::io::Read;
use std::process::{Command, ExitCode, Stdio};
use std::time::Instant;

fn log(m: &str) {
    eprintln!("clip: {m}");
}

const USAGE: &str = "usage: melee clip --iso DISC.iso --replay FILE.slp (--from F --to F | --last SECS) --out CLIP.mp4 [--scale N] [--fps 60] [--codec h264|hevc|av1] [--bitrate 20M] [--msaa N]";

/// Frames drawn (not captured) before `--from`, so EFB copies the first frames sample exist.
const WARM: i32 = 10;

/// ffmpeg: `MELEE_FFMPEG`, else `ffmpeg(.exe)` on PATH.
fn find_ffmpeg() -> Result<std::path::PathBuf, String> {
    if let Some(p) = std::env::var_os("MELEE_FFMPEG").filter(|v| !v.is_empty()) {
        let p = std::path::PathBuf::from(p);
        return if p.is_file() { Ok(p) } else { Err(format!("MELEE_FFMPEG={} is not a file", p.display())) };
    }
    let exe = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    std::env::var_os("PATH")
        .and_then(|path| std::env::split_paths(&path).map(|d| d.join(exe)).find(|p| p.is_file()))
        .ok_or_else(|| "ffmpeg not found: put it on PATH or set MELEE_FFMPEG (the NVENC encoders are required)".to_string())
}

/// Run ffmpeg to completion; Err carries its stderr.
fn ffmpeg_run(ff: &std::path::Path, args: &[String]) -> Result<(), String> {
    let out = Command::new(ff).args(args).stdin(Stdio::null()).output().map_err(|e| format!("{}: {e}", ff.display()))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("ffmpeg exited with {}: {}", out.status, String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// The hardware encoder really opens on this machine: a tenth of a second of black through it. A missing encoder or
/// NVIDIA GPU / driver fails here, before anything is played.
fn nvenc_preflight(ff: &std::path::Path, enc: &str) -> Result<(), String> {
    let a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "color=c=black:s=256x144:r=60:d=0.1", "-pix_fmt", "rgb0", "-c:v", enc, "-f", "null", "-"].iter().map(|s| s.to_string()).collect();
    ffmpeg_run(ff, &a).map_err(|e| format!("the hardware encoder {enc} did not open (an NVIDIA GPU with NVENC and an ffmpeg built with it are required; no software fallback): {e}"))
}

pub fn clip(args: &[String]) -> ExitCode {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let fail = |m: String| {
        eprintln!("clip: FAILED: {m}");
        ExitCode::FAILURE
    };
    let (Some(path), Some(out)) = (get("--replay"), get("--out")) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let from: Option<i32> = get("--from").and_then(|v| v.parse().ok());
    let to: Option<i32> = get("--to").and_then(|v| v.parse().ok());
    let last_secs: Option<f64> = get("--last").and_then(|v| v.parse().ok());
    if (from.is_none() || to.is_none()) && last_secs.is_none() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let scale: u32 = get("--scale").and_then(|v| v.parse().ok()).unwrap_or(2).clamp(1, melee_gx::render::Renderer::MAX_SCALE);
    let fps: u32 = get("--fps").and_then(|v| v.parse().ok()).filter(|&f| f > 0).unwrap_or(60);
    let enc = match get("--codec").as_deref().unwrap_or("h264") {
        "h264" | "h264_nvenc" => "h264_nvenc",
        "hevc" | "h265" | "hevc_nvenc" => "hevc_nvenc",
        "av1" | "av1_nvenc" => "av1_nvenc",
        o => return fail(format!("--codec {o}: want h264, hevc or av1 (NVENC only)")),
    };
    let bitrate = get("--bitrate");
    // SAFETY: single-threaded start-up, before the renderer reads it.
    if let Some(m) = get("--msaa") {
        unsafe { std::env::set_var("MELEE_MSAA", m) };
    }
    unsafe { std::env::set_var("MELEE_RENDER_SCALE", scale.to_string()) };

    // the encoder first: no point playing a replay we cannot encode
    let ff = match find_ffmpeg() {
        Ok(f) => f,
        Err(e) => return fail(e),
    };
    if let Err(e) = nvenc_preflight(&ff, enc) {
        return fail(e);
    }
    log(&format!("ffmpeg {} ({enc} opens)", ff.display()));

    let Ok(iso) = crate::iso_path(args) else {
        return fail("no disc image (--iso or GW_ISO_VANILLA)".into());
    };
    crate::crash::note_disc(&iso);
    // slp_play::play's setup, in its order: the mods, the sound, the replay, the boot, the player
    if let Err(er) = crate::set_engine_mods(args) {
        return fail(format!("mods: {er}"));
    }
    let mut audio = match crate::audio::Audio::boot(&iso, true) {
        Ok(a) => {
            crate::engine_audio::attach(false);
            // SAFETY: single-threaded start-up, before the engine reads it (slp_play: the stage BGM pick's draw)
            unsafe { std::env::set_var("MELEE_ENGINE_PRE_DRAWS", "0") };
            a
        }
        Err(e) => return fail(format!("audio: {e}")),
    };
    let (pl, scn, seed) = match crate::slp_open(&path, None) {
        Ok(x) => x,
        Err(e) => return fail(format!("--replay {path}: {e}")),
    };
    let last = pl.r.last;
    let (from, to) = match (from, to) {
        (Some(a), Some(b)) => (a, b),
        _ => (last - (last_secs.unwrap_or(20.0) * fps as f64).round() as i32 + 1, last),
    };
    let (from, to) = (from.max(-123), to.min(last));
    if to < from {
        return fail(format!("empty range {from}..{to} (the replay's frames are -123..{last})"));
    }
    log(&format!("{path}: frames -123..{last}; clip {from}..{to} ({} frames) at scale {scale}, {fps} fps, {enc}", to - from + 1));
    // SAFETY: single-threaded start-up, before the engine reads them.
    unsafe {
        std::env::set_var("MELEE_TEST_SEED", seed.to_string());
        if std::env::var_os("MELEE_ENGINE_PRE_DRAWS").is_none() {
            std::env::set_var("MELEE_ENGINE_PRE_DRAWS", "1");
        }
        melee_engine::engine::RENDER = true;
    }
    if melee_engine::view::sim_view().is_none() {
        melee_engine::view::set_sim_view((1920.0f32 / 1080.0f32).to_bits());
    }
    crate::replay_modes_active(pl.slippi_version());
    let booted = crate::engine_disc(&iso).and_then(|disc| melee_engine::Engine::boot_vs(disc, 64 << 20, melee_platform::PadSystem::headless(), scn));
    crate::install_replay(pl);
    let mut e = match booted {
        Ok(e) => e,
        Err(er) => return fail(format!("boot: {er}")),
    };
    crate::engine_audio::start_stage_bgm();

    // the GPU: an NVIDIA adapter, nothing else
    let mut r = match melee_gx::render::Renderer::new(640, 480) {
        Ok(r) => r,
        Err(er) => return fail(format!("renderer: {er} (an NVIDIA GPU is required; no software rendering)")),
    };
    let ai = r.adapter_info.clone();
    if ai.vendor != 0x10DE || ai.device_type == wgpu::DeviceType::Cpu {
        return fail(format!("the renderer's adapter is {} (vendor {:04x}, {:?}, {:?}): clips render on an NVIDIA GPU only", ai.name, ai.vendor, ai.device_type, ai.backend));
    }
    log(&format!("GPU {} ({:?}, driver {})", ai.name, ai.backend, ai.driver_info));
    // GX decode on its thread (slp_play / slpcheck); wait_frame: each tick's own frame
    if std::env::var_os("MELEE_GX_SYNC").is_none() {
        melee_engine::gxbridge::enable_async();
        let sh = melee_engine::gxbridge::shim();
        sh.gx.set_pipe_factory(r.pipe_factory());
        sh.wait_frame = true;
    }

    let tmp_video = format!("{out}.video.tmp.mp4");
    let tmp_wav = format!("{out}.audio.tmp.wav");
    let mut child: Option<(std::process::Child, std::thread::JoinHandle<String>)> = None;
    let mut dump: Option<crate::frame_dump::Dump> = None;
    let mut dims = (0u32, 0u32);
    let (mut a0, mut a1) = (None::<usize>, None::<usize>);
    let t_start = Instant::now();
    let mut t_first: Option<Instant> = None;
    let mut frames = 0u32;
    let mut err: Option<String> = None;
    loop {
        crate::hang::beat();
        crate::slp_play::replay_frame();
        let alive = e.tick();
        let fr = unsafe { crate::r_in() }.frame;
        let frame = melee_engine::gxbridge::take_frame();
        let packed = melee_engine::gxbridge::shim().gx.packed.take();
        if fr == from {
            a0 = audio.capture.as_ref().map(Vec::len);
        }
        audio.tick();
        if fr == to {
            a1 = audio.capture.as_ref().map(Vec::len);
        }
        let mut render_us = 0;
        if fr >= from - WARM {
            if let Some(f) = frame {
                r.set_target(scale, melee_engine::view::aspect());
                if let Some(pk) = packed {
                    r.set_packed(pk);
                }
                let t = Instant::now();
                r.render_frame(&melee_engine::gxbridge::shim().gx.state, &f);
                render_us = t.elapsed().as_micros() as u32;
            }
        }
        if let Some(g) = r.gpu_fault() {
            err = Some(format!("GPU error: {g}"));
            break;
        }
        if fr >= from && fr <= to {
            if dump.is_none() {
                // the encoder starts at the first frame: the target's size is known now (even, for NVENC)
                dims = (r.width & !1, r.height & !1);
                let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb0"].iter().map(|s| s.to_string()).collect();
                a.extend(["-video_size".into(), format!("{}x{}", dims.0, dims.1), "-framerate".into(), fps.to_string(), "-i".into(), "-".into()]);
                a.extend(["-c:v", enc, "-preset", "p5", "-tune", "hq", "-rc", "vbr"].iter().map(|s| s.to_string()));
                match &bitrate {
                    Some(b) => a.extend(["-b:v".into(), b.clone()]),
                    None => a.extend(["-cq", "19", "-b:v", "0"].iter().map(|s| s.to_string())),
                }
                a.extend(["-an".into(), "-f".into(), "mp4".into(), tmp_video.clone()]);
                let spawned = Command::new(&ff).args(&a).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn();
                let mut c = match spawned {
                    Ok(c) => c,
                    Err(er) => {
                        err = Some(format!("ffmpeg: {er}"));
                        break;
                    }
                };
                let stdin = c.stdin.take().expect("ffmpeg stdin");
                let mut se = c.stderr.take().expect("ffmpeg stderr");
                let rd = std::thread::spawn(move || {
                    let mut s = String::new();
                    let _ = se.read_to_string(&mut s);
                    s
                });
                log(&format!("encoding {}x{} (EFB {}x{}) with {enc}", dims.0, dims.1, r.width, r.height));
                dump = Some(crate::frame_dump::Dump::pipe(Box::new(stdin), dims.0, dims.1));
                child = Some((c, rd));
                t_first = Some(Instant::now());
            }
            if r.width < dims.0 || r.height < dims.1 {
                err = Some(format!("the render target shrank to {}x{} mid-clip (encoding {}x{})", r.width, r.height, dims.0, dims.1));
                break;
            }
            if let Err(er) = dump.as_mut().unwrap().capture_r(&r, render_us, (fr - from) as u32) {
                err = Some(format!("capture: {er}"));
                break;
            }
            frames += 1;
        } else if let Some(d) = dump.as_mut() {
            if let Err(er) = d.pump_r(&r) {
                err = Some(format!("capture: {er}"));
                break;
            }
        }
        if !alive || fr >= to {
            if fr < to {
                log(&format!("the replay ended at frame {fr}, before --to {to}"));
            }
            break;
        }
    }
    let t_sim = t_start.elapsed();
    // every frame in flight read back and piped; the writer closes ffmpeg's stdin
    let mut stages = String::new();
    if let Some(d) = dump.as_mut() {
        if let Err(er) = d.finish_r(Some(&r)) {
            err.get_or_insert(format!("frame pipe: {er}"));
        }
        stages = d.stages.clone();
    }
    drop(dump);
    if let Some((mut c, rd)) = child.take() {
        let st = c.wait();
        let se = rd.join().unwrap_or_default();
        match st {
            Ok(s) if s.success() => {}
            Ok(s) => {
                err.get_or_insert(format!("ffmpeg ({enc}) exited with {s}: {}", se.trim()));
            }
            Err(er) => {
                err.get_or_insert(format!("ffmpeg: {er}"));
            }
        }
    }
    let t_enc = t_first.map(|t| t.elapsed());
    if let Some(er) = err {
        let _ = std::fs::remove_file(&tmp_video);
        return fail(er);
    }
    if frames == 0 {
        return fail("no frame of the range was played".into());
    }
    // the audio of the same ticks (s16 stereo, 32 kHz), muxed in as AAC
    let cap = audio.capture.take().unwrap_or_default();
    let (s0, s1) = (a0.unwrap_or(0) & !1, a1.unwrap_or(cap.len()).min(cap.len()) & !1);
    let mut mux: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y", "-i"].iter().map(|s| s.to_string()).collect();
    mux.push(tmp_video.clone());
    let have_audio = s1 > s0;
    if have_audio {
        if let Err(er) = crate::write_wav(&tmp_wav, &cap[s0..s1]) {
            let _ = std::fs::remove_file(&tmp_video);
            return fail(format!("{tmp_wav}: {er}"));
        }
        mux.extend(["-i".into(), tmp_wav.clone(), "-map".into(), "0:v:0".into(), "-map".into(), "1:a:0".into(), "-c:a".into(), "aac".into(), "-b:a".into(), "192k".into(), "-ar".into(), "48000".into()]);
    } else {
        log("WARNING: no audio was captured for the range; the clip is silent");
    }
    mux.extend(["-c:v".into(), "copy".into(), "-movflags".into(), "+faststart".into(), out.clone()]);
    let res = ffmpeg_run(&ff, &mux);
    let _ = std::fs::remove_file(&tmp_video);
    let _ = std::fs::remove_file(&tmp_wav);
    if let Err(er) = res {
        return fail(format!("mux: {er}"));
    }
    let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    let enc_s = t_enc.map_or(0.0, |d| d.as_secs_f64());
    log(&format!("stages: {stages}"));
    log(&format!("playback to the clip's end {:.2} s (incl. the {} frames before it, simulated undrawn)", t_sim.as_secs_f64(), (from + 123).max(0)));
    println!(
        "clip: {frames} frames, {:.2} s, encode {:.1} fps, {:.2} MB, {}x{} {enc}{} -> {out}",
        frames as f64 / fps as f64,
        if enc_s > 0.0 { frames as f64 / enc_s } else { 0.0 },
        size as f64 / 1e6,
        dims.0,
        dims.1,
        if have_audio { " + aac" } else { "" },
    );
    ExitCode::SUCCESS
}
