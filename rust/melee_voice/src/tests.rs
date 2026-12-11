//! Hero's `port_voice_test`, the parts that apply: a tone through Opus, the jitter buffer and the mixer (loudness,
//! side, menus, per-player mute, voice off). The process-wide state makes these one test.
use super::*;

fn tone_frames(n: usize, hz: f64) -> Vec<Vec<u8>> {
    let mut enc = capture::encoder().unwrap();
    let mut phase = 0f64;
    (0..n)
        .map(|_| {
            let mut f = [0f32; FRAME];
            for v in f.iter_mut() {
                *v = (0.25 * phase.sin()) as f32;
                phase += std::f64::consts::TAU * hz / SAMPLE_RATE as f64;
            }
            let mut p = [0u8; 255];
            let k = enc.encode(&f, FRAME, &mut p).unwrap();
            assert!(k > 0 && k <= 255, "a version 1 frame: {k} bytes");
            p[..k].to_vec()
        })
        .collect()
}

/// Plays `frames` of player 1's voice through the mixer at 48 kHz in 10 ms device callbacks; RMS of each ear over the
/// last half.
fn play(frames: &[Vec<u8>]) -> (f32, f32) {
    let mut out = Vec::new();
    let mut buf = vec![0f32; 960];
    for (i, f) in frames.iter().enumerate() {
        receive(1, i as u16, if i + 1 == frames.len() { 1 } else { 0 }, f);
        for _ in 0..2 {
            buf.iter_mut().for_each(|v| *v = 0.0);
            mix(&mut buf, 48_000, 1.0);
            out.extend_from_slice(&buf);
        }
    }
    let half = &out[out.len() / 2..];
    let rms = |c: usize| (half.iter().skip(c).step_by(2).map(|v| v * v).sum::<f32>() / (half.len() / 2) as f32).sqrt();
    (rms(0), rms(1))
}

fn place_players(me: f32, other: f32) {
    let mut p = [Vec2::default(); PLAYERS];
    p[0].x = me;
    p[1].x = other;
    set_scene(true, &p, 0b11, 0);
}

#[test]
fn tone_through_opus_and_the_mixer() {
    reset_for_tests();
    configure(Settings { enabled: true, ..Default::default() });
    let frames = tone_frames(60, 440.0);
    // menus: centred, full volume (the tone is 0.25 peak: RMS ~0.177)
    set_scene(false, &[Vec2::default(); PLAYERS], 0, 0);
    let (l, r) = play(&frames);
    assert!(l > 0.12 && (l - r).abs() < 0.01 * l, "menus: centred, loud: {l} {r}");
    let full = l;
    // in a match, close: full volume, centred
    reset_for_tests();
    place_players(0.0, 10.0);
    let (l, r) = play(&frames);
    assert!((l - full).abs() < 0.15 * full && r >= l, "close: {l} {r}");
    // the other on the right at 130 (half the range): quieter, and right louder than left
    reset_for_tests();
    place_players(0.0, 130.0);
    let (l, r) = play(&frames);
    let want = scene::place(Vec2::default(), Vec2 { x: 130.0, y: 0.0 }, 260.0);
    let (el, er) = scene::ears(want.pan);
    assert!(r > l * 1.5, "right side: {l} {r}");
    let got = (l * l + r * r).sqrt() / (full * std::f32::consts::SQRT_2);
    let expect = want.volume * ((el * el + er * er) / 2.0).sqrt();
    assert!((got - expect).abs() < 0.12 * expect + 0.01, "loudness {got} vs formula {expect}");
    // on the left: the mirror
    reset_for_tests();
    place_players(0.0, -130.0);
    let (l2, r2) = play(&frames);
    assert!(l2 > r2 * 1.5 && (l2 - r).abs() < 0.15 * r, "left side: {l2} {r2}");
    // past the range: silent
    reset_for_tests();
    place_players(-200.0, 200.0);
    let (l, r) = play(&frames);
    assert!(l < 1e-3 && r < 1e-3, "out of range: {l} {r}");
    // per-player mute
    reset_for_tests();
    place_players(0.0, 10.0);
    set_player_muted(1, true);
    let (l, r) = play(&frames);
    assert!(l < 1e-3 && r < 1e-3, "muted player: {l} {r}");
    // the easy mute
    reset_for_tests();
    configure(Settings { enabled: true, muted: true, ..Default::default() });
    let (l, r) = play(&frames);
    assert!(l < 1e-3 && r < 1e-3, "muted: {l} {r}");
    // voice chat off: frames are not even taken
    reset_for_tests();
    configure(Settings { enabled: false, ..Default::default() });
    let before = received_frames();
    let (l, r) = play(&frames);
    assert!(l == 0.0 && r == 0.0 && received_frames() == before);
    // a lost frame in the middle: rebuilt or concealed, the voice goes on
    reset_for_tests();
    configure(Settings { enabled: true, ..Default::default() });
    let mut lossy = frames.clone();
    lossy.remove(30);
    let (l, _) = play(&lossy);
    assert!(l > 0.08, "with a loss: {l}");
    reset_for_tests();
}

#[test]
fn gate_push_to_talk_and_open_mic() {
    let cfg = Settings { enabled: true, ..Default::default() };
    let mut t = capture::Talker::default();
    let mut quiet = [0f32; FRAME];
    let mut loud = [0f32; FRAME];
    for (i, v) in loud.iter_mut().enumerate() {
        *v = (0.25 * (i as f32 * 0.0576).sin()) as f32;
    }
    // no session: nothing goes out, whatever is pressed
    assert!(capture::process(&mut t, &mut loud.clone(), &cfg, false, 0, true).to_peer.is_none());
    // push to talk: only while pressed, plus the 160 ms hold, then a last frame flagged end
    let mut t = capture::Talker::default();
    let mut sent = 0;
    let mut last_flags = 0;
    for i in 0..20 {
        if let Some(p) = capture::process(&mut t, &mut loud.clone(), &cfg, true, 1, i < 5).to_peer {
            let f = melee_net::voice::wire::decode(&p).unwrap();
            assert_eq!((f.player, f.sequence), (1, sent as u16));
            sent += 1;
            last_flags = f.flags;
        }
    }
    assert_eq!(sent, 5 + capture::HOLD_PUSH_TO_TALK as usize - 1, "pressed frames and the hold");
    assert_eq!(last_flags, melee_net::voice::wire::FLAG_END);
    // open mic: over the threshold, then the 260 ms hang
    let open = Settings { mode: 1, threshold: 35, ..cfg.clone() };
    let mut t = capture::Talker::default();
    let mut sent = 0;
    for i in 0..40 {
        let mut f = if i < 10 { loud } else { quiet };
        if capture::process(&mut t, &mut f, &open, true, 0, false).to_peer.is_some() {
            sent += 1;
        }
    }
    assert_eq!(sent, 10 + capture::HOLD_OPEN_MIC as usize - 1);
    // under the threshold: nothing
    let high = Settings { threshold: 100, ..open.clone() };
    let mut t = capture::Talker::default();
    assert!((0..10).all(|_| capture::process(&mut t, &mut loud.clone(), &high, true, 0, false).to_peer.is_none()));
    // muted, or voice off: nothing
    let mut t = capture::Talker::default();
    assert!(capture::process(&mut t, &mut loud.clone(), &Settings { muted: true, ..cfg.clone() }, true, 0, true).to_peer.is_none());
    assert!(capture::process(&mut t, &mut loud.clone(), &Settings { enabled: false, ..cfg.clone() }, true, 0, true).to_peer.is_none());
    // gain 0: the meter reads nothing
    let mut t = capture::Talker::default();
    capture::process(&mut t, &mut loud.clone(), &Settings { gain: 0, ..cfg.clone() }, true, 0, false);
    assert!(capture::mic_level() < 0.01);
    let _ = &mut quiet;
}

#[test]
fn version_one_frames_at_24_kbps() {
    // 24 kbit/s at 20 ms is 60 bytes a frame, far under a version 1 frame's 255
    let f = tone_frames(50, 300.0);
    let avg = f.iter().map(|p| p.len()).sum::<usize>() as f32 / f.len() as f32;
    assert!((40.0..=80.0).contains(&avg), "{avg} bytes a frame");
}
