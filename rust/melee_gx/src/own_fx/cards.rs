//! Workshop v1. Names are the file format. Only the compiler can address registers or emit bytecode.
use super::Drawing;
use std::path::PathBuf;
use std::sync::{RwLock, atomic::{AtomicU64, Ordering}};

mod checks;
mod generate;
pub(super) use checks::check_workshop;
pub use generate::generate_preset;

pub const MAX_OPS: usize = 64;
pub const MAX_COST: u32 = 96;
const MAX_BYTES: usize = 8192;
/// The programs: the file's name, the drawing whose quad it takes, the style number it is in that move's picker, and the
/// text built in.
pub const PRESETS: [(&str, Drawing, u8, &str); 5] = [
    ("reflector.fx", Drawing::Shine, 3, include_str!("reflector.fx")),
    ("prism.fx", Drawing::Shine, 4, include_str!("prism.fx")),
    ("plasma.fx", Drawing::Laser, 3, include_str!("plasma.fx")),
    ("flame.fx", Drawing::FireBird, 3, include_str!("flame.fx")),
    ("vortex.fx", Drawing::Aura, 6, include_str!("vortex.fx")),
];

// One 32-byte record per instruction. Two vec4<u32> in storage, float operands as bits.
// R0 selects an immediate. R1..11 are signals, R12 and R13 die after each card.
type Instruction = [u32; 8];

pub struct Program {
    pub(super) ops: Vec<Instruction>,
    pub cost: u32,
}

impl Program {
    pub fn len(&self) -> usize {
        self.ops.len()
    }

    /// Unique signal names referenced by remap instructions in this program.
    pub fn used_signals(&self) -> Vec<&'static str> {
        let mut seen = [false; 13];
        for op in &self.ops {
            if op[0] == 1 && (op[2] as usize) < seen.len() {
                seen[op[2] as usize] = true;
            }
        }
        let names = [
            "", "age", "radius", "angle", "base_r", "base_a",
            "width", "glow", "trail", "noise", "dist", "mask", "cycle",
        ];
        (1..seen.len()).filter(|&i| seen[i]).map(|i| names[i]).collect()
    }

    fn info(&self, index: usize) -> ProgramInfo {
        ProgramInfo { index, len: self.len(), cost: self.cost, signals: self.used_signals() }
    }

    fn emit(&mut self, inst: Instruction, cost: u32) -> Result<(), String> {
        if self.ops.len() == MAX_OPS {
            return Err(format!("more than {MAX_OPS} instructions"));
        }
        self.cost += cost;
        if self.cost > MAX_COST {
            return Err(format!("cost exceeds {MAX_COST}"));
        }
        self.ops.push(inst);
        Ok(())
    }
}

#[derive(Clone, Copy)]
#[repr(u32)]
enum Signal {
    Age = 1, Radius, Angle, OriginalRadius, OriginalAngle, Width, Glow, Trail, Noise, Distance, Mask, Cycle,
}

#[derive(Clone, Copy)]
enum Param {
    Fixed(f32),
    Link(Signal, f32, f32),
}

fn param(s: &str, min: f32, max: f32) -> Result<Param, String> {
    let number = |v: &str| v.parse::<f32>().ok().filter(|x| (min..=max).contains(x))
        .ok_or_else(|| format!("expected {min}..{max}, got {v}"));
    let Some((name, range)) = s.split_once(':') else { return number(s).map(Param::Fixed) };
    let (lo, hi) = range.split_once(':').ok_or("expected signal:min:max")?;
    let signal = match name {
        "age" => Signal::Age,
        "cycle" => Signal::Cycle,
        "radius" => Signal::Radius,
        "angle" => Signal::Angle,
        "base_radius" => Signal::OriginalRadius,
        "base_angle" => Signal::OriginalAngle,
        "width" => Signal::Width,
        "glow" => Signal::Glow,
        "trail" => Signal::Trail,
        "noise" => Signal::Noise,
        "distance" => Signal::Distance,
        "mask" => Signal::Mask,
        _ => return Err(format!("unknown signal {name}")),
    };
    Ok(Param::Link(signal, number(lo)?, number(hi)?))
}

enum Card {
    Warp(Param, Param),
    Rotate(Param),
    ResetUv,
    Noise(Param),
    Disk(Param),
    Ring(Param, Param),
    Hex(Param),
    Mask(Param),
    ClearMask,
    Fill(bool, Param, Param),
    Glow(bool, Param, Param),
    Offset(Param, Param),
    Scale(Param, Param),
    Repeat(Param),
    Spin(Param),
    Scroll(Param, Param),
    Beam(Param),
    Edge(Param),
}

fn parse(words: &[&str]) -> Result<Card, String> {
    use Card::*;
    let freq = |v| param(v, 0.1, 32.);
    let radius = |v| param(v, 0.01, 1.5);
    let unit = |v| param(v, 0., 1.);
    // below 0 towards black, above 1 towards white
    let tone = |v| param(v, -1., 2.);
    let shift = |v| param(v, -1.5, 1.5);
    let factor = |v| param(v, 0.1, 8.);
    let front = |s| match s {
        "front" => Ok(true),
        "back" => Ok(false),
        _ => Err("expected front or back"),
    };
    Ok(match *words {
        ["warp", f, k] => Warp(freq(f)?, param(k, -0.4, 0.4)?),
        ["rotate", a] => Rotate(param(a, -32., 32.)?),
        ["reset_uv"] => ResetUv,
        ["noise", f] => Noise(freq(f)?),
        ["disk", r] => Disk(radius(r)?),
        ["ring", r, w] => Ring(radius(r)?, param(w, 0.001, 0.5)?),
        ["hex", r] => Hex(radius(r)?),
        ["mask", w] => Mask(unit(w)?),
        ["clear_mask"] => ClearMask,
        ["fill", p, t, a] => Fill(front(p)?, tone(t)?, unit(a)?),
        ["glow", p, t, k] => Glow(front(p)?, tone(t)?, param(k, 0., 3.)?),
        ["offset", x, y] => Offset(shift(x)?, shift(y)?),
        ["scale", x, y] => Scale(factor(x)?, factor(y)?),
        ["repeat", n] => Repeat(param(n, 1., 16.)?),
        ["spin", k] => Spin(param(k, -1., 1.)?),
        ["scroll", x, y] => Scroll(param(x, -1., 1.)?, param(y, -1., 1.)?),
        ["beam", r] => Beam(radius(r)?),
        ["edge", w] => Edge(param(w, 0.001, 0.5)?),
        _ => return Err("unknown card or wrong operand count".into()),
    })
}

fn compile(cards: &[Card]) -> Result<Program, String> {
    use Card::*;
    let mut out = Program { ops: Vec::new(), cost: 0 };
    let (mut shape, mut field, mut painted) = (false, false, false);
    let zero = Param::Fixed(0.);
    for (index, card) in cards.iter().enumerate() {
        if matches!(card, Mask(_) | Fill(..) | Glow(..) | Edge(_)) && !shape {
            return Err(format!("card {} needs a preceding shape", index + 1));
        }
        // opcode, weight, arguments, target pass. Keep opcode numbers in sync with cards.wgsl.
        let (op, cost, a, b, front) = match *card {
            Warp(f, k) => (2, 16, f, k, false),
            Rotate(a) => (3, 4, a, zero, false),
            ResetUv => (4, 1, zero, zero, false),
            Noise(f) => (5, 8, f, zero, false),
            Disk(r) => (6, 2, r, zero, false),
            Ring(r, w) => (7, 2, r, w, false),
            Hex(r) => (8, 2, r, zero, false),
            Mask(w) => (9, 1, w, zero, false),
            ClearMask => (10, 1, zero, zero, false),
            Fill(p, t, a) => (11, 3, t, a, p),
            Glow(p, t, k) => (12, 5, t, k, p),
            Offset(x, y) => (13, 1, x, y, false),
            Scale(x, y) => (14, 1, x, y, false),
            Repeat(n) => (15, 6, n, zero, false),
            Spin(k) => (16, 4, k, zero, false),
            Scroll(x, y) => (17, 1, x, y, false),
            Beam(r) => (18, 2, r, zero, false),
            Edge(w) => (19, 1, w, zero, false),
        };
        let mut inst = [op, 0, 0, 0, 0, 0, front as u32, 0];
        for (i, arg) in [a, b].into_iter().enumerate() {
            match arg {
                Param::Fixed(value) => inst[4 + i] = value.to_bits(),
                Param::Link(signal, lo, hi) => {
                    if matches!(signal, Signal::Distance) && !shape || matches!(signal, Signal::Noise) && !field {
                        return Err(format!("card {} reads an undefined signal", index + 1));
                    }
                    let dst = 13 + i as u32;
                    let weight = if matches!(signal, Signal::Angle | Signal::OriginalAngle) { 5 } else { 1 };
                    out.emit([1, dst, signal as u32, 0, lo.to_bits(), hi.to_bits(), 0, 0], weight)?;
                    inst[2 + i] = dst;
                }
            }
        }
        out.emit(inst, cost)?;
        shape |= matches!(card, Disk(_) | Ring(..) | Hex(_) | Beam(_));
        field |= matches!(card, Noise(_));
        painted |= matches!(card, Fill(..) | Glow(..));
    }
    if !painted {
        return Err("no fill or glow".into());
    }
    Ok(out)
}

pub(super) fn from_text(src: &str) -> Result<Program, String> {
    if src.len() > MAX_BYTES {
        return Err("file too large".into());
    }
    let mut lines = src.lines().enumerate().map(|(i, s)| (i + 1, s.split('#').next().unwrap().trim())).filter(|(_, s)| !s.is_empty());
    if !matches!(lines.next(), Some((_, "fx 1"))) {
        return Err("expected fx 1".into());
    }
    let mut cards = Vec::new();
    for (line, s) in lines {
        if cards.len() == MAX_OPS {
            return Err("too many cards".into());
        }
        cards.push(parse(&s.split_whitespace().collect::<Vec<_>>()).map_err(|e| format!("line {line}: {e}"))?);
    }
    compile(&cards)
}

struct SavedProgram {
    source: String,
    program: Program,
}

impl SavedProgram {
    fn new(source: String) -> Result<Self, String> {
        let program = from_text(&source)?;
        Ok(Self { source, program })
    }
}

fn load(name: &str, built_in: &str) -> Result<SavedProgram, String> {
    if let Some(home) = home() {
        let file = home.join(name);
        match melee_core::inlimits::read_capped(&file, MAX_BYTES) {
            Ok(bytes) => return SavedProgram::new(String::from_utf8(bytes).map_err(|_| "invalid UTF-8")?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.to_string()),
        }
    }
    SavedProgram::new(built_in.to_owned())
}

/// Owned metadata snapshot returned by [`program`] so callers don't hold the live lock.
#[derive(Clone, Debug)]
pub struct ProgramInfo {
    pub index: usize,
    pub len: usize,
    pub cost: u32,
    pub signals: Vec<&'static str>,
}

#[derive(Default)]
struct LiveSlot {
    saved: Option<SavedProgram>,
    draft: Option<Program>,
}

impl LiveSlot {
    fn active(&self) -> Option<&Program> {
        self.draft.as_ref().or_else(|| self.saved.as_ref().map(|saved| &saved.program))
    }

    fn saved_seed(&self) -> Option<String> {
        self.saved.as_ref().map(|saved| encode_text(&saved.source))
    }

    fn preview(&mut self, slot: usize, source: &str) -> Result<ProgramInfo, String> {
        let draft = from_text(source)?;
        let info = draft.info(slot);
        self.draft = Some(draft);
        Ok(info)
    }

    fn end_preview(&mut self) -> bool {
        self.draft.take().is_some()
    }
}

static LIVE: RwLock<Option<[LiveSlot; PRESETS.len()]>> = RwLock::new(None);
static GENERATION: AtomicU64 = AtomicU64::new(0);
static HOME: RwLock<Option<PathBuf>> = RwLock::new(None);

/// Where the player's own `.fx` files are, set by the Toy Box's room. Loads them.
pub fn set_home(dir: PathBuf) {
    *HOME.write().unwrap_or_else(|e| e.into_inner()) = Some(dir);
    reload();
}

pub fn home() -> Option<PathBuf> {
    HOME.read().unwrap_or_else(|e| e.into_inner()).clone()
}

fn load_all() -> [LiveSlot; PRESETS.len()] {
    PRESETS.map(|(name, _, _, built_in)| match load(name, built_in) {
        Ok(saved) => {
            let p = &saved.program;
            eprintln!("FX: {name}, {} ops, cost {}", p.len(), p.cost);
            LiveSlot { saved: Some(saved), draft: None }
        }
        Err(e) => {
            eprintln!("FX: {name} rejected ({e}), using the move's first style");
            LiveSlot::default()
        }
    })
}

fn ensure_loaded() {
    if LIVE.read().unwrap_or_else(|e| e.into_inner()).is_some() {
        return;
    }
    let mut guard = LIVE.write().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = Some(load_all());
    }
}

/// Current render generation, incremented when reload or preview changes the table.
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

/// Re-reads every `.fx` file from [`home`]. A successful reload replaces that slot and ends its preview.
/// Returns `(reloaded_count, errors)`.
pub fn reload() -> (usize, Vec<String>) {
    let mut errors = Vec::new();
    let mut reloaded = 0usize;
    let mut guard = LIVE.write().unwrap_or_else(|e| e.into_inner());
    let table = guard.get_or_insert_with(load_all);
    for (n, (name, _, _, built_in)) in PRESETS.iter().enumerate() {
        match load(name, built_in) {
            Ok(saved) => {
                let p = &saved.program;
                eprintln!("FX reload: {name}, {} ops, cost {}", p.len(), p.cost);
                table[n] = LiveSlot { saved: Some(saved), draft: None };
                reloaded += 1;
            }
            Err(e) => {
                let msg = format!("{name}: {e}");
                eprintln!("FX reload kept previous {msg}");
                errors.push(msg);
            }
        }
    }
    if reloaded > 0 {
        GENERATION.fetch_add(1, Ordering::Relaxed);
    }
    (reloaded, errors)
}

/// Compiles and temporarily displays a local draft. Invalid drafts leave the last good program active.
pub fn preview(slot: usize, source: &str) -> Result<ProgramInfo, String> {
    if slot >= PRESETS.len() {
        return Err("invalid Workshop preset".into());
    }
    let mut guard = LIVE.write().unwrap_or_else(|e| e.into_inner());
    let info = guard.get_or_insert_with(load_all)[slot].preview(slot, source)?;
    GENERATION.fetch_add(1, Ordering::Relaxed);
    Ok(info)
}

/// Ends a local draft, revealing the exact saved program again. A missing preview is a no-op.
pub fn end_preview(slot: usize) {
    let mut guard = LIVE.write().unwrap_or_else(|e| e.into_inner());
    if guard.as_mut().and_then(|table| table.get_mut(slot)).is_some_and(LiveSlot::end_preview) {
        GENERATION.fetch_add(1, Ordering::Relaxed);
    }
}

/// Exports the exact last valid saved source, including built-in defaults, independently of local previews.
pub fn saved_seed(index: usize) -> Option<String> {
    PRESETS.get(index)?;
    ensure_loaded();
    LIVE.read().unwrap_or_else(|e| e.into_inner()).as_ref()?[index].saved_seed()
}

/// Loads every program; true when none was rejected.
pub(super) fn is_valid() -> bool {
    ensure_loaded();
    LIVE.read()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|t| t.iter().all(|slot| slot.saved.is_some()))
}

/// Metadata snapshot of `drawing`'s style `style`, including its place in [`PRESETS`].
pub fn program(drawing: Drawing, style: u8) -> Option<ProgramInfo> {
    let n = PRESETS.iter().position(|p| p.1 == drawing && p.2 == style)?;
    ensure_loaded();
    let guard = LIVE.read().unwrap_or_else(|e| e.into_inner());
    guard.as_ref()?[n].active().map(|p| p.info(n))
}

/// Whether `style` of `drawing` is a card style, valid or not.
pub fn is_card(drawing: Drawing, style: u8) -> bool {
    PRESETS.iter().any(|p| p.1 == drawing && p.2 == style)
}

/// Encodes a validated `.fx` program text into a versioned `FX1:<hex>` share seed.
pub fn encode_seed(src: &str) -> Result<String, String> {
    from_text(src)?;
    Ok(encode_text(src))
}

fn encode_text(src: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(4 + src.len() * 2);
    out.push_str("FX1:");
    for b in src.as_bytes() {
        write!(&mut out, "{b:02x}").unwrap();
    }
    out
}

/// Decodes and validates a versioned `FX1:<hex>` share seed back to `.fx` text.
pub fn decode_seed(seed: &str) -> Result<String, String> {
    let text = decode_text(seed)?;
    from_text(&text)?;
    Ok(text)
}

pub(super) fn seed_program(seed: &str) -> Result<Program, String> {
    from_text(&decode_text(seed)?)
}

fn decode_text(seed: &str) -> Result<String, String> {
    let hex = seed.trim().strip_prefix("FX1:").ok_or("expected FX1: prefix")?;
    if hex.len() > MAX_BYTES * 2 || hex.len() % 2 != 0 {
        return Err("invalid seed length".into());
    }
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid hex byte".into());
    }
    let mut bytes = Vec::with_capacity(hex.len() / 2);
    for i in (0..hex.len()).step_by(2) {
        bytes.push(u8::from_str_radix(&hex[i..i + 2], 16).unwrap());
    }
    String::from_utf8(bytes).map_err(|_| "invalid UTF-8 in seed".into())
}

/// One record for each preset (`code`: where it starts, `dst`: how long it is), then the programs.
pub(crate) fn buffer() -> Vec<u8> {
    let wanted = LIVE.read().unwrap_or_else(|e| e.into_inner()).is_some();
    let mut table = vec![[0u32; 8]; PRESETS.len()];
    if wanted {
        ensure_loaded();
        let guard = LIVE.read().unwrap_or_else(|e| e.into_inner());
        if let Some(programs) = guard.as_ref() {
            for (n, slot) in programs.iter().enumerate() {
                if let Some(p) = slot.active() {
                    table[n] = [table.len() as u32, p.len() as u32, 0, 0, 0, 0, 0, 0];
                    table.extend_from_slice(&p.ops);
                }
            }
        }
    }
    bytemuck::cast_slice(&table).to_vec()
}
