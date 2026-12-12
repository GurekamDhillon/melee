//! Bit-for-bit check against the C/C++ source compiled natively (oracle/build.sh ->
//! tests/data/pad_oracle.txt): Aurora's PADClamp family over every input. The adapter decode over a
//! 4000-report stream with periodic recalibration is checked against the console chain instead (Slippi
//! Dolphin hands the report's bytes and the first report's origin to the game; the SDK's SPEC2_MakeStatus
//! subtracts it with ClampS8 / ClampU8, pad.c): the C build's gc_adapter_decode.h, which the data file
//! still holds as `decode` (kept for reference only; nothing checks it), stretched the triggers and masked
//! buttons held at the capture.
use melee_platform::adapter::decode::{gc_decode, Calibration};
use melee_platform::pad::*;

struct Section {
    lines: Vec<String>,
}
impl Section {
    fn new() -> Self {
        Self { lines: Vec::new() }
    }
    fn line(&mut self, s: String) {
        self.lines.push(s);
    }
    fn hash(&self) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        for l in &self.lines {
            for &c in l.as_bytes().iter().chain(b"\n") {
                h ^= c as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
        }
        h
    }
}

fn expected() -> std::collections::HashMap<String, (usize, u64, Vec<String>)> {
    let text = include_str!("data/pad_oracle.txt");
    let mut m = std::collections::HashMap::new();
    let mut shown = Vec::new();
    for l in text.lines() {
        if l.starts_with('#') {
            continue;
        }
        if let Some(s) = l.strip_prefix("  ") {
            shown.push(s.to_string());
            continue;
        }
        let f: Vec<&str> = l.split(' ').collect();
        m.insert(
            f[0].to_string(),
            (f[1].parse().unwrap(), u64::from_str_radix(f[2], 16).unwrap(), std::mem::take(&mut shown)),
        );
    }
    m
}

fn check(name: &str, s: &Section) {
    let e = expected();
    let (n, h, shown) = &e[name];
    for (i, l) in shown.iter().enumerate() {
        assert_eq!(&s.lines[i], l, "{name} line {i}");
    }
    assert_eq!(s.lines.len(), *n, "{name} count");
    assert_eq!(s.hash(), *h, "{name} hash");
}

#[test]
fn clamp_stick_all_inputs() {
    use clamp_region::*;
    let mut s = Section::new();
    for r in 0..2 {
        for x in -128i32..128 {
            for y in -128i32..128 {
                let (mut px, mut py) = (x as i8, y as i8);
                if r == 0 {
                    clamp_stick(&mut px, &mut py, MAX_STICK, XY_STICK, MIN_STICK);
                } else {
                    clamp_stick(&mut px, &mut py, MAX_SUBSTICK, XY_SUBSTICK, MIN_SUBSTICK);
                }
                s.line(format!("{r} {x} {y} {px} {py}"));
            }
        }
    }
    check("clamp_stick", &s);
}

#[test]
fn clamp_circle_all_inputs() {
    use clamp_region::*;
    let mut s = Section::new();
    for r in 0..2 {
        for x in -128i32..128 {
            for y in -128i32..128 {
                let (mut px, mut py) = (x as i8, y as i8);
                if r == 0 {
                    clamp_circle(&mut px, &mut py, RAD_STICK, MIN_STICK);
                } else {
                    clamp_circle(&mut px, &mut py, RAD_SUBSTICK, MIN_SUBSTICK);
                }
                s.line(format!("{r} {x} {y} {px} {py}"));
            }
        }
    }
    check("clamp_circle", &s);
}

#[test]
fn clamp_trigger_all_inputs() {
    use clamp_region::*;
    let mut s = Section::new();
    for t in 0..256u32 {
        let mut v = t as u8;
        clamp_trigger(&mut v, MIN_TRIGGER, MAX_TRIGGER);
        s.line(format!("{t} {v}"));
    }
    check("clamp_trigger", &s);
}

fn st_str(s: &PADStatus) -> String {
    format!(
        "{:04x} {} {} {} {} {} {} {} {} {}",
        s.button, s.stickX, s.stickY, s.substickX, s.substickY, s.triggerLeft, s.triggerRight, s.analogA, s.analogB, s.err
    )
}

/// pad.c `ClampS8` (the stick against its origin, both as signed bytes around 128).
fn clamp_s8(var: i8, org: i8) -> i8 {
    let mut v = var;
    if org > 0 {
        v = v.max((-128i16 + org as i16) as i8);
    } else if org < 0 {
        v = v.min((127i16 + org as i16) as i8);
    }
    v.wrapping_sub(org)
}

/// pad.c `ClampU8` (a trigger against its origin).
fn clamp_u8(var: u8, org: u8) -> u8 {
    var.max(org) - org
}

/// What the game reads on console / Dolphin for one adapter port: the report's buttons, the sticks and
/// triggers through SPEC2_MakeStatus (analog mode 3) against `origin` (the 9-byte port block it was taken from).
fn console_port(p: &[u8], origin: &[u8]) -> PADStatus {
    let mut s = PADStatus::zeroed();
    let map1 = [PAD_BUTTON_A, PAD_BUTTON_B, PAD_BUTTON_X, PAD_BUTTON_Y, PAD_BUTTON_LEFT, PAD_BUTTON_RIGHT, PAD_BUTTON_DOWN, PAD_BUTTON_UP];
    let map2 = [PAD_BUTTON_START, PAD_TRIGGER_Z, PAD_TRIGGER_R, PAD_TRIGGER_L];
    for (i, b) in map1.iter().enumerate() {
        if p[1] >> i & 1 != 0 {
            s.button |= b;
        }
    }
    for (i, b) in map2.iter().enumerate() {
        if p[2] >> i & 1 != 0 {
            s.button |= b;
        }
    }
    let sx = |v: u8| v.wrapping_sub(128) as i8;
    s.stickX = clamp_s8(sx(p[3]), sx(origin[3]));
    s.stickY = clamp_s8(sx(p[4]), sx(origin[4]));
    s.substickX = clamp_s8(sx(p[5]), sx(origin[5]));
    s.substickY = clamp_s8(sx(p[6]), sx(origin[6]));
    s.triggerLeft = clamp_u8(p[7], origin[7]);
    s.triggerRight = clamp_u8(p[8], origin[8]);
    s.err = 0;
    s
}

#[test]
fn adapter_decode_stream() {
    let mut rng: u32 = 12345;
    let mut next = || {
        rng = rng.wrapping_mul(1103515245).wrapping_add(12345);
        rng >> 8
    };
    let mut cal = Calibration::default();
    let mut origins: [Option<Vec<u8>>; 4] = Default::default();
    for f in 0..4000 {
        let mut snap = [0u8; 37];
        snap[0] = 0x21;
        for b in snap.iter_mut().skip(1) {
            *b = next() as u8;
        }
        for c in 0..4 {
            let k = next() % 8;
            // C evaluates the conditional's operands left to right; next() inside it runs only for k >= 6.
            let ty = if k < 3 { 1 } else if k < 5 { 2 } else if k == 5 { 0 } else { next() % 16 };
            snap[1 + c * 9] = ((ty << 4) | (next() & 15)) as u8;
            if next() % 4 != 0 {
                snap[2 + c * 9] &= next() as u8;
                snap[3 + c * 9] &= 0x0F;
            }
        }
        let recal = f % 97 == 0;
        let mut st = [pad_disconnected(); 4];
        let any = gc_decode(&mut cal, &snap, &mut st, if recal { 0xF } else { 0 });
        // the console model: a port's origin is its block on the first report since it (re)connected, or on a
        // recalibration (Dolphin's new connection / X+Y+Start)
        let mut want = [pad_disconnected(); 4];
        let mut want_any = false;
        for c in 0..4 {
            let p = &snap[1 + c * 9..1 + c * 9 + 9];
            // Dolphin's IdentifyControllerType: bit 4 wired, bit 5 wireless
            if p[0] & 0x10 == 0 && p[0] & 0x20 == 0 {
                origins[c] = None;
                continue;
            }
            if origins[c].is_none() || recal {
                let mut o = p.to_vec();
                // pad.c UpdateOrigin: XPatchBits covers every port, so an origin stick X past +0x40 is centred
                if (o[3].wrapping_sub(128) as i8) > 0x40 {
                    o[3] = 128;
                }
                origins[c] = Some(o);
            }
            want[c] = console_port(p, origins[c].as_ref().unwrap());
            want_any = true;
        }
        assert_eq!(any, want_any, "report {f}");
        for c in 0..4 {
            assert_eq!(st_str(&st[c]), st_str(&want[c]), "report {f} port {c}");
        }
    }
}
