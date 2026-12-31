//! Typed `.fx` v1 card-program parser, compiler, validator, preview/live store, and `FX1:` codec.
//! Emits the exact `FxOp` layout and opcodes `1..=19` consumed by the verbatim recovered `cards.wgsl`.
use super::Drawing;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::RwLock;

mod checks;
mod generate;

pub use checks::check_workshop;
pub use generate::generate_preset;

pub const MAX_OPS: usize = 64;
pub const MAX_COST: u32 = 96;
pub const MAX_BYTES: usize = 8192;

/// Built-in Workshop card presets: `(name, drawing_family, style_index, source)`.
pub const PRESETS: [(&str, Drawing, u8, &str); 5] = [
    ("Lattice", Drawing::Shine, 3, include_str!("reflector.fx")),
    ("Prism+", Drawing::Shine, 2, include_str!("prism.fx")),
    ("Plasma+", Drawing::Laser, 2, include_str!("plasma.fx")),
    ("Flame+", Drawing::FireBird, 2, include_str!("flame.fx")),
    ("Vortex+", Drawing::Aura, 2, include_str!("vortex.fx")),
];

/// Exact GPU `FxOp` record matching `cards.wgsl` (32 bytes, 8 words).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct FxOp {
    pub code: u32,
    pub dst: u32,
    pub a: u32,
    pub b: u32,
    pub x: f32,
    pub y: f32,
    pub front: u32,
    pub pad: u32,
}

impl FxOp {
    const fn op(code: u32) -> Self {
        Self { code, dst: 0, a: 0, b: 0, x: 0.0, y: 0.0, front: 0, pad: 0 }
    }
}

/// Compiled, validated card program ready for upload to the GPU `fx_ops` storage buffer.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub ops: Vec<FxOp>,
    pub cost: u32,
    signals: Vec<&'static str>,
}

impl Program {
    pub fn len(&self) -> usize {
        self.ops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub fn used_signals(&self) -> Vec<&'static str> {
        self.signals.clone()
    }

    fn info(&self, index: usize) -> ProgramInfo {
        ProgramInfo { index, len: self.len(), cost: self.cost, signals: self.used_signals() }
    }
}

/// Owned snapshot of a live or previewed program for UI display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramInfo {
    pub index: usize,
    pub len: usize,
    pub cost: u32,
    pub signals: Vec<&'static str>,
}

/// Signal IDs match the exact register indices in the recovered `cards.wgsl`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Signal {
    Age,      // r[1]
    Dist,     // r[2] length(uv)
    Angle,    // r[3] fx_angle(uv)
    OrigDist, // r[4] length(original)
    OrigAng,  // r[5] fx_angle(original)
    Width,    // r[6]
    Glow,     // r[7]
    Trail,    // r[8]
    Noise,    // r[9]
    Shape,    // r[10]
    Phase,    // r[12]
}

impl Signal {
    fn from_name(name: &str) -> Result<Self, String> {
        match name {
            "age" => Ok(Self::Age),
            "dist" => Ok(Self::Dist),
            "angle" => Ok(Self::Angle),
            "orig_dist" => Ok(Self::OrigDist),
            "orig_angle" => Ok(Self::OrigAng),
            "width" => Ok(Self::Width),
            "glow" => Ok(Self::Glow),
            "trail" => Ok(Self::Trail),
            "noise" => Ok(Self::Noise),
            "shape" => Ok(Self::Shape),
            "phase" => Ok(Self::Phase),
            _ => Err(format!("unknown signal {name:?}")),
        }
    }

    fn reg(self) -> u32 {
        match self {
            Self::Age => 1,
            Self::Dist => 2,
            Self::Angle => 3,
            Self::OrigDist => 4,
            Self::OrigAng => 5,
            Self::Width => 6,
            Self::Glow => 7,
            Self::Trail => 8,
            Self::Noise => 9,
            Self::Shape => 10,
            Self::Phase => 12,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Age => "age",
            Self::Dist => "dist",
            Self::Angle => "angle",
            Self::OrigDist => "orig_dist",
            Self::OrigAng => "orig_angle",
            Self::Width => "width",
            Self::Glow => "glow",
            Self::Trail => "trail",
            Self::Noise => "noise",
            Self::Shape => "shape",
            Self::Phase => "phase",
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Param {
    Const(f32),
    Link { signal: Signal, min: f32, max: f32 },
}

fn parse_f32(s: &str, min: f32, max: f32) -> Result<f32, String> {
    let v: f32 = s.parse().map_err(|_| format!("invalid number {s:?}"))?;
    if !v.is_finite() || v < min || v > max {
        return Err(format!("value {v} out of range [{min}, {max}]"));
    }
    Ok(v)
}

fn param(s: &str, min: f32, max: f32) -> Result<Param, String> {
    if let Some((sig, rest)) = s.split_once(':') {
        let (lo_s, hi_s) = rest.split_once(':').ok_or_else(|| format!("expected signal:min:max, got {s:?}"))?;
        let signal = Signal::from_name(sig)?;
        let lo = parse_f32(lo_s, min, max)?;
        let hi = parse_f32(hi_s, min, max)?;
        if hi < lo {
            return Err(format!("signal range max {hi} < min {lo}"));
        }
        Ok(Param::Link { signal, min: lo, max: hi })
    } else {
        Ok(Param::Const(parse_f32(s, min, max)?))
    }
}

fn parse_pass(s: &str) -> Result<u32, String> {
    match s {
        "back" => Ok(0),
        "front" => Ok(1),
        _ => Err(format!("expected back|front, got {s:?}")),
    }
}

#[derive(Clone, Copy, Debug)]
enum Card {
    Warp(Param, Param),
    Rotate(Param),
    ResetUv,
    Noise(Param),
    Disk(Param),
    Ring(Param, Param),
    Hex(Param),
    Mask(Param),
    Unmask,
    Fill(u32, Param, Param),
    Glow(u32, Param, Param),
    Offset(Param, Param),
    Scale(Param, Param),
    Repeat(u32),
    Spin(Param),
    Scroll(Param, Param),
    Beam(Param),
    Edge(Param),
}

fn need(words: &[&str], n: usize) -> Result<(), String> {
    if words.len() != n {
        return Err("unknown card or wrong operand count".into());
    }
    Ok(())
}

fn parse_card(words: &[&str]) -> Result<Card, String> {
    Ok(match words[0] {
        "warp" => {
            need(words, 3)?;
            Card::Warp(param(words[1], 0.0, 12.0)?, param(words[2], 0.0, 2.0)?)
        }
        "rotate" => {
            need(words, 2)?;
            Card::Rotate(param(words[1], -12.5664, 12.5664)?)
        }
        "reset_uv" => {
            need(words, 1)?;
            Card::ResetUv
        }
        "noise" => {
            need(words, 2)?;
            Card::Noise(param(words[1], 0.1, 24.0)?)
        }
        "disk" => {
            need(words, 2)?;
            Card::Disk(param(words[1], 0.01, 4.0)?)
        }
        "ring" => {
            need(words, 3)?;
            Card::Ring(param(words[1], 0.01, 4.0)?, param(words[2], 0.004, 1.0)?)
        }
        "hex" => {
            need(words, 2)?;
            Card::Hex(param(words[1], 0.01, 4.0)?)
        }
        "mask" => {
            need(words, 2)?;
            Card::Mask(param(words[1], 0.0, 0.5)?)
        }
        "unmask" => {
            need(words, 1)?;
            Card::Unmask
        }
        "fill" => {
            need(words, 4)?;
            Card::Fill(parse_pass(words[1])?, param(words[2], 0.0, 4.0)?, param(words[3], 0.0, 1.0)?)
        }
        "glow" => {
            need(words, 4)?;
            Card::Glow(parse_pass(words[1])?, param(words[2], 0.0, 4.0)?, param(words[3], 0.0, 4.0)?)
        }
        "offset" => {
            need(words, 3)?;
            Card::Offset(param(words[1], -4.0, 4.0)?, param(words[2], -4.0, 4.0)?)
        }
        "scale" => {
            need(words, 3)?;
            Card::Scale(param(words[1], 0.02, 8.0)?, param(words[2], 0.02, 8.0)?)
        }
        "repeat" => {
            need(words, 2)?;
            let n: u32 = words[1].parse().map_err(|_| format!("invalid repeat count {:?}", words[1]))?;
            if !(2..=16).contains(&n) {
                return Err(format!("repeat count {n} out of range [2, 16]"));
            }
            Card::Repeat(n)
        }
        "spin" => {
            need(words, 2)?;
            Card::Spin(param(words[1], -2.0, 2.0)?)
        }
        "scroll" => {
            need(words, 3)?;
            Card::Scroll(param(words[1], -4.0, 4.0)?, param(words[2], -4.0, 4.0)?)
        }
        "beam" => {
            need(words, 2)?;
            Card::Beam(param(words[1], 0.01, 4.0)?)
        }
        "edge" => {
            need(words, 2)?;
            Card::Edge(param(words[1], 0.004, 0.5)?)
        }
        _ => return Err("unknown card or wrong operand count".into()),
    })
}

struct Compiler {
    ops: Vec<FxOp>,
    cost: u32,
    signals: BTreeSet<&'static str>,
    has_shape: bool,
    has_output: bool,
}

impl Compiler {
    fn new() -> Self {
        Self { ops: Vec::new(), cost: 0, signals: BTreeSet::new(), has_shape: false, has_output: false }
    }

    fn emit(&mut self, inst: FxOp, cost: u32) -> Result<(), String> {
        if self.ops.len() >= MAX_OPS {
            return Err(format!("program exceeds {MAX_OPS} ops"));
        }
        let next_cost = self.cost.saturating_add(cost);
        if next_cost > MAX_COST {
            return Err(format!("program exceeds {MAX_COST} cost"));
        }
        self.ops.push(inst);
        self.cost = next_cost;
        Ok(())
    }

    /// Lowers a parameter into `(reg_index_or_0, const_f32)` matching `cards.wgsl`.
    /// Remap instructions target scratch registers `r[13]` and `r[14]`.
    fn lower(&mut self, p: Param, scratch: u32) -> Result<(u32, f32), String> {
        match p {
            Param::Const(v) => Ok((0, v)),
            Param::Link { signal, min, max } => {
                self.signals.insert(signal.name());
                self.emit(FxOp { code: 1, dst: scratch, a: signal.reg(), b: 0, x: min, y: max, front: 0, pad: 0 }, 1)?;
                Ok((scratch, 0.0))
            }
        }
    }
}

fn compile(cards: &[Card]) -> Result<Program, String> {
    let mut c = Compiler::new();
    for &card in cards {
        match card {
            Card::Warp(freq, amp) => {
                let ((a, x), (b, y)) = (c.lower(freq, 13)?, c.lower(amp, 14)?);
                c.emit(FxOp { code: 2, dst: 0, a, b, x, y, front: 0, pad: 0 }, 3)?;
            }
            Card::Rotate(ang) => {
                let (a, x) = c.lower(ang, 13)?;
                c.emit(FxOp { code: 3, dst: 0, a, b: 0, x, y: 0.0, front: 0, pad: 0 }, 1)?;
            }
            Card::ResetUv => c.emit(FxOp::op(4), 1)?,
            Card::Noise(scale) => {
                let (a, x) = c.lower(scale, 13)?;
                c.emit(FxOp { code: 5, dst: 0, a, b: 0, x, y: 0.0, front: 0, pad: 0 }, 2)?;
            }
            Card::Disk(r) => {
                let (a, x) = c.lower(r, 13)?;
                c.emit(FxOp { code: 6, dst: 0, a, b: 0, x, y: 0.0, front: 0, pad: 0 }, 2)?;
                c.has_shape = true;
            }
            Card::Ring(r, w) => {
                let ((a, x), (b, y)) = (c.lower(r, 13)?, c.lower(w, 14)?);
                c.emit(FxOp { code: 7, dst: 0, a, b, x, y, front: 0, pad: 0 }, 2)?;
                c.has_shape = true;
            }
            Card::Hex(r) => {
                let (a, x) = c.lower(r, 13)?;
                c.emit(FxOp { code: 8, dst: 0, a, b: 0, x, y: 0.0, front: 0, pad: 0 }, 2)?;
                c.has_shape = true;
            }
            Card::Mask(soft) => {
                if !c.has_shape {
                    return Err("mask requires a shape card first".into());
                }
                let (a, x) = c.lower(soft, 13)?;
                c.emit(FxOp { code: 9, dst: 0, a, b: 0, x, y: 0.0, front: 0, pad: 0 }, 1)?;
            }
            Card::Unmask => c.emit(FxOp::op(10), 1)?,
            Card::Fill(front, pal, alpha) => {
                if !c.has_shape {
                    return Err("fill requires a shape card first".into());
                }
                let ((a, x), (b, y)) = (c.lower(pal, 13)?, c.lower(alpha, 14)?);
                c.emit(FxOp { code: 11, dst: 0, a, b, x, y, front, pad: 0 }, 2)?;
                c.has_output = true;
            }
            Card::Glow(front, pal, amount) => {
                if !c.has_shape {
                    return Err("glow requires a shape card first".into());
                }
                let ((a, x), (b, y)) = (c.lower(pal, 13)?, c.lower(amount, 14)?);
                c.emit(FxOp { code: 12, dst: 0, a, b, x, y, front, pad: 0 }, 2)?;
                c.has_output = true;
            }
            Card::Offset(ox, oy) => {
                let ((a, x), (b, y)) = (c.lower(ox, 13)?, c.lower(oy, 14)?);
                c.emit(FxOp { code: 13, dst: 0, a, b, x, y, front: 0, pad: 0 }, 1)?;
            }
            Card::Scale(sx, sy) => {
                let ((a, x), (b, y)) = (c.lower(sx, 13)?, c.lower(sy, 14)?);
                c.emit(FxOp { code: 14, dst: 0, a, b, x, y, front: 0, pad: 0 }, 1)?;
            }
            Card::Repeat(n) => {
                c.emit(FxOp { code: 15, dst: 0, a: 0, b: 0, x: n as f32, y: 0.0, front: 0, pad: 0 }, 2)?;
            }
            Card::Spin(speed) => {
                let (a, x) = c.lower(speed, 13)?;
                c.emit(FxOp { code: 16, dst: 0, a, b: 0, x, y: 0.0, front: 0, pad: 0 }, 1)?;
            }
            Card::Scroll(sx, sy) => {
                let ((a, x), (b, y)) = (c.lower(sx, 13)?, c.lower(sy, 14)?);
                c.emit(FxOp { code: 17, dst: 0, a, b, x, y, front: 0, pad: 0 }, 1)?;
            }
            Card::Beam(r) => {
                let (a, x) = c.lower(r, 13)?;
                c.emit(FxOp { code: 18, dst: 0, a, b: 0, x, y: 0.0, front: 0, pad: 0 }, 2)?;
                c.has_shape = true;
            }
            Card::Edge(w) => {
                if !c.has_shape {
                    return Err("edge requires a shape card first".into());
                }
                let (a, x) = c.lower(w, 13)?;
                c.emit(FxOp { code: 19, dst: 0, a, b: 0, x, y: 0.0, front: 0, pad: 0 }, 1)?;
            }
        }
    }
    if !c.has_output {
        return Err("program has no fill or glow output".into());
    }
    Ok(Program { ops: c.ops, cost: c.cost, signals: c.signals.into_iter().collect() })
}

/// Parses and compiles `.fx` v1 source text into a validated VM [`Program`].
pub fn from_text(src: &str) -> Result<Program, String> {
    if src.len() > MAX_BYTES {
        return Err(format!("source exceeds {MAX_BYTES} bytes"));
    }
    let mut lines = src.lines().enumerate().filter_map(|(i, raw)| {
        let trimmed = raw.trim();
        (!trimmed.is_empty() && !trimmed.starts_with('#')).then_some((i + 1, trimmed))
    });
    let Some((line_no, header)) = lines.next() else {
        return Err("empty program".into());
    };
    if header != "fx 1" {
        return Err(format!("line {line_no}: expected 'fx 1' header, got {header:?}"));
    }
    let mut cards = Vec::new();
    for (line_no, line) in lines {
        let words: Vec<&str> = line.split_whitespace().collect();
        cards.push(parse_card(&words).map_err(|e| format!("line {line_no}: {e}"))?);
    }
    compile(&cards)
}

#[derive(Clone)]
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

#[derive(Default)]
struct LiveSlot {
    saved: Option<SavedProgram>,
    draft: Option<Program>,
}

impl LiveSlot {
    fn active(&self) -> Option<&Program> {
        self.draft.as_ref().or_else(|| self.saved.as_ref().map(|s| &s.program))
    }

    fn saved_seed(&self) -> Option<String> {
        self.saved.as_ref().map(|s| encode_text(&s.source))
    }

    fn preview(&mut self, slot: usize, source: &str) -> Result<ProgramInfo, String> {
        let program = from_text(source)?;
        let info = program.info(slot);
        self.draft = Some(program);
        Ok(info)
    }

    fn end_preview(&mut self) -> bool {
        self.draft.take().is_some()
    }
}

static LIVE: RwLock<Option<[LiveSlot; PRESETS.len()]>> = RwLock::new(None);
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn preset_filename(index: usize) -> &'static str {
    match index {
        0 => "reflector.fx",
        1 => "prism.fx",
        2 => "plasma.fx",
        3 => "flame.fx",
        4 => "vortex.fx",
        _ => "reflector.fx",
    }
}

fn load_slot(index: usize) -> Result<SavedProgram, String> {
    let (_, _, _, built_in) = PRESETS[index];
    if let Some(home) = std::env::var_os("MELEE_CLOSET_HOME") {
        let file = std::path::Path::new(&home).join(preset_filename(index));
        match melee_core::inlimits::read_capped(&file, MAX_BYTES) {
            Ok(bytes) => {
                let text = String::from_utf8(bytes).map_err(|_| "invalid UTF-8".to_string())?;
                return SavedProgram::new(text);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    SavedProgram::new(built_in.to_owned())
}

fn load_all() -> [LiveSlot; PRESETS.len()] {
    core::array::from_fn(|i| LiveSlot { saved: load_slot(i).ok(), draft: None })
}

fn ensure_loaded() {
    if LIVE.read().unwrap_or_else(|e| e.into_inner()).is_none() {
        let mut guard = LIVE.write().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = Some(load_all());
            GENERATION.fetch_add(1, Ordering::Relaxed);
        }
    }
}

pub fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

pub fn reload() -> (usize, Vec<String>) {
    ensure_loaded();
    let mut guard = LIVE.write().unwrap_or_else(|e| e.into_inner());
    let table = guard.get_or_insert_with(load_all);
    let mut ok = 0usize;
    let mut errs = Vec::new();
    for (i, slot) in table.iter_mut().enumerate() {
        match load_slot(i) {
            Ok(saved) => {
                slot.saved = Some(saved);
                slot.draft = None;
                ok += 1;
            }
            Err(e) => errs.push(format!("{}: {e}", preset_filename(i))),
        }
    }
    if ok > 0 {
        GENERATION.fetch_add(1, Ordering::Relaxed);
    }
    (ok, errs)
}

pub fn preview(slot: usize, source: &str) -> Result<ProgramInfo, String> {
    if slot >= PRESETS.len() {
        return Err(format!("invalid preset slot {slot}"));
    }
    ensure_loaded();
    let mut guard = LIVE.write().unwrap_or_else(|e| e.into_inner());
    let table = guard.get_or_insert_with(load_all);
    let info = table[slot].preview(slot, source)?;
    GENERATION.fetch_add(1, Ordering::Relaxed);
    Ok(info)
}

pub fn end_preview(slot: usize) {
    let mut guard = LIVE.write().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = guard.as_mut().and_then(|table| table.get_mut(slot)) {
        if entry.end_preview() {
            GENERATION.fetch_add(1, Ordering::Relaxed);
        }
    }
}

pub fn saved_seed(index: usize) -> Option<String> {
    PRESETS.get(index)?;
    ensure_loaded();
    LIVE.read().unwrap_or_else(|e| e.into_inner()).as_ref()?[index].saved_seed()
}

pub fn is_valid() -> bool {
    ensure_loaded();
    LIVE.read().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|t| t.iter().all(|s| s.saved.is_some()))
}

pub fn is_card(drawing: Drawing, style: u8) -> bool {
    PRESETS.iter().any(|&(_, d, s, _)| d == drawing && s == style)
}

pub fn program(drawing: Drawing, style: u8) -> Option<ProgramInfo> {
    let n = PRESETS.iter().position(|&(_, d, s, _)| d == drawing && s == style)?;
    ensure_loaded();
    LIVE.read().unwrap_or_else(|e| e.into_inner()).as_ref()?[n].active().map(|p| p.info(n))
}

fn encode_text(src: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(4 + src.len() * 2);
    out.push_str("FX1:");
    for b in src.as_bytes() {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub fn encode_seed(src: &str) -> Result<String, String> {
    from_text(src)?;
    Ok(encode_text(src))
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

pub fn decode_seed(seed: &str) -> Result<String, String> {
    let text = decode_text(seed)?;
    from_text(&text)?;
    Ok(text)
}

pub(super) fn seed_program(seed: &str) -> Result<Program, String> {
    from_text(&decode_text(seed)?)
}

/// Packs all active programs into the exact `fx_ops` storage buffer expected by the verbatim `cards.wgsl`:
/// entries `0..PRESETS.len()` are header records `{ code: start, dst: count, .. }`, followed by all ops.
pub fn pack_all_ops() -> Vec<FxOp> {
    ensure_loaded();
    let guard = LIVE.read().unwrap_or_else(|e| e.into_inner());
    let mut out = vec![FxOp::op(0); PRESETS.len()];
    if let Some(table) = guard.as_ref() {
        for (i, slot) in table.iter().enumerate() {
            if let Some(p) = slot.active() {
                let start = out.len() as u32;
                let count = p.ops.len() as u32;
                out[i] = FxOp { code: start, dst: count, a: 0, b: 0, x: 0.0, y: 0.0, front: 0, pad: 0 };
                out.extend_from_slice(&p.ops);
            }
        }
    }
    out
}
