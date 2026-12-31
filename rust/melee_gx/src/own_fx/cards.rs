//! Typed `.fx` v1 card-program parser, compiler, validator, preview/live store, and `FX1:` codec.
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

/// Lowered VM instruction (7 packed `u32` words matching the GPU interpreter layout).
pub type Instruction = [u32; 7];

/// Compiled, validated card program ready for upload to the GPU storage buffer.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub ops: Vec<Instruction>,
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Signal {
    Age,
    Glow,
    Trail,
    Width,
    Power,
}

impl Signal {
    fn from_name(name: &str) -> Result<Self, String> {
        match name {
            "age" => Ok(Self::Age),
            "glow" => Ok(Self::Glow),
            "trail" => Ok(Self::Trail),
            "width" => Ok(Self::Width),
            "power" => Ok(Self::Power),
            _ => Err(format!("unknown signal {name:?}")),
        }
    }

    fn id(self) -> u32 {
        match self {
            Self::Age => 1,
            Self::Glow => 2,
            Self::Trail => 3,
            Self::Width => 4,
            Self::Power => 5,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Age => "age",
            Self::Glow => "glow",
            Self::Trail => "trail",
            Self::Width => "width",
            Self::Power => "power",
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
        let (lo_s, hi_s) = rest.split_once(':').ok_or_else(|| format!("expected sig:min:max, got {s:?}"))?;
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
    ResetUv,
    Scale(Param, Param),
    Offset(Param, Param),
    Rotate(Param),
    Spin(Param),
    Repeat(u32),
    Warp(Param, Param),
    Scroll(Param, Param),
    Disk(Param),
    Hex(Param),
    Ring(Param, Param),
    Beam(Param),
    Edge(Param),
    Fill(u32, Param, Param),
    Glow(u32, Param, Param),
}

fn need(words: &[&str], n: usize) -> Result<(), String> {
    if words.len() != n {
        return Err(format!("{} expects {} argument(s), got {}", words[0], n - 1, words.len() - 1));
    }
    Ok(())
}

fn parse_card(words: &[&str]) -> Result<Card, String> {
    Ok(match words[0] {
        "reset_uv" => {
            need(words, 1)?;
            Card::ResetUv
        }
        "scale" => {
            need(words, 3)?;
            Card::Scale(param(words[1], 0.02, 8.0)?, param(words[2], 0.02, 8.0)?)
        }
        "offset" => {
            need(words, 3)?;
            Card::Offset(param(words[1], -4.0, 4.0)?, param(words[2], -4.0, 4.0)?)
        }
        "rotate" => {
            need(words, 2)?;
            Card::Rotate(param(words[1], -12.5664, 12.5664)?)
        }
        "spin" => {
            need(words, 2)?;
            Card::Spin(param(words[1], -2.0, 2.0)?)
        }
        "repeat" => {
            need(words, 2)?;
            let n: u32 = words[1].parse().map_err(|_| format!("invalid repeat count {:?}", words[1]))?;
            if !(2..=16).contains(&n) {
                return Err(format!("repeat count {n} out of range [2, 16]"));
            }
            Card::Repeat(n)
        }
        "warp" => {
            need(words, 3)?;
            Card::Warp(param(words[1], 0.0, 12.0)?, param(words[2], 0.0, 2.0)?)
        }
        "scroll" => {
            need(words, 3)?;
            Card::Scroll(param(words[1], -4.0, 4.0)?, param(words[2], -4.0, 4.0)?)
        }
        "disk" => {
            need(words, 2)?;
            Card::Disk(param(words[1], 0.01, 4.0)?)
        }
        "hex" => {
            need(words, 2)?;
            Card::Hex(param(words[1], 0.01, 4.0)?)
        }
        "ring" => {
            need(words, 3)?;
            Card::Ring(param(words[1], 0.01, 4.0)?, param(words[2], 0.004, 1.0)?)
        }
        "beam" => {
            need(words, 2)?;
            Card::Beam(param(words[1], 0.01, 4.0)?)
        }
        "edge" => {
            need(words, 2)?;
            Card::Edge(param(words[1], 0.004, 0.5)?)
        }
        "fill" => {
            need(words, 4)?;
            Card::Fill(parse_pass(words[1])?, param(words[2], 0.0, 4.0)?, param(words[3], 0.0, 1.0)?)
        }
        "glow" => {
            need(words, 4)?;
            Card::Glow(parse_pass(words[1])?, param(words[2], 0.0, 4.0)?, param(words[3], 0.0, 4.0)?)
        }
        op => return Err(format!("unknown card {op:?}")),
    })
}

struct Compiler {
    ops: Vec<Instruction>,
    cost: u32,
    signals: BTreeSet<&'static str>,
    has_shape: bool,
    has_output: bool,
}

impl Compiler {
    fn new() -> Self {
        Self { ops: Vec::new(), cost: 0, signals: BTreeSet::new(), has_shape: false, has_output: false }
    }

    fn emit(&mut self, inst: Instruction, cost: u32) -> Result<(), String> {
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

    /// Lowers a parameter into a raw `u32` slot; linked signals emit a remap op first.
    fn lower(&mut self, p: Param) -> Result<u32, String> {
        match p {
            Param::Const(v) => Ok(v.to_bits()),
            Param::Link { signal, min, max } => {
                self.signals.insert(signal.name());
                let reg = self.ops.len() as u32;
                self.emit([20, signal.id(), min.to_bits(), max.to_bits(), reg, 0, 0], 1)?;
                Ok(0x8000_0000 | reg)
            }
        }
    }
}

fn compile(cards: &[Card]) -> Result<Program, String> {
    let mut c = Compiler::new();
    for &card in cards {
        match card {
            Card::ResetUv => c.emit([1, 0, 0, 0, 0, 0, 0], 1)?,
            Card::Scale(x, y) => {
                let (a, b) = (c.lower(x)?, c.lower(y)?);
                c.emit([2, a, b, 0, 0, 0, 0], 1)?;
            }
            Card::Offset(x, y) => {
                let (a, b) = (c.lower(x)?, c.lower(y)?);
                c.emit([3, a, b, 0, 0, 0, 0], 1)?;
            }
            Card::Rotate(a) => {
                let v = c.lower(a)?;
                c.emit([4, v, 0, 0, 0, 0, 0], 1)?;
            }
            Card::Spin(s) => {
                let v = c.lower(s)?;
                c.emit([5, v, 0, 0, 0, 0, 0], 1)?;
            }
            Card::Repeat(n) => c.emit([6, n, 0, 0, 0, 0, 0], 2)?,
            Card::Warp(freq, amp) => {
                let (a, b) = (c.lower(freq)?, c.lower(amp)?);
                c.emit([7, a, b, 0, 0, 0, 0], 3)?;
            }
            Card::Scroll(x, y) => {
                let (a, b) = (c.lower(x)?, c.lower(y)?);
                c.emit([8, a, b, 0, 0, 0, 0], 1)?;
            }
            Card::Disk(r) => {
                let v = c.lower(r)?;
                c.emit([9, v, 0, 0, 0, 0, 0], 2)?;
                c.has_shape = true;
            }
            Card::Hex(r) => {
                let v = c.lower(r)?;
                c.emit([10, v, 0, 0, 0, 0, 0], 2)?;
                c.has_shape = true;
            }
            Card::Ring(r, w) => {
                let (a, b) = (c.lower(r)?, c.lower(w)?);
                c.emit([13, a, b, 0, 0, 0, 0], 2)?;
                c.has_shape = true;
            }
            Card::Beam(w) => {
                let v = c.lower(w)?;
                c.emit([14, v, 0, 0, 0, 0, 0], 2)?;
                c.has_shape = true;
            }
            Card::Edge(w) => {
                if !c.has_shape {
                    return Err("edge requires a shape card first".into());
                }
                let v = c.lower(w)?;
                c.emit([15, v, 0, 0, 0, 0, 0], 1)?;
            }
            Card::Fill(pass, intensity, alpha) => {
                if !c.has_shape {
                    return Err("fill requires a shape card first".into());
                }
                let (a, b) = (c.lower(intensity)?, c.lower(alpha)?);
                c.emit([11, a, b, 0, 0, 0, pass], 2)?;
                c.has_output = true;
            }
            Card::Glow(pass, base, gain) => {
                if !c.has_shape {
                    return Err("glow requires a shape card first".into());
                }
                let (a, b) = (c.lower(base)?, c.lower(gain)?);
                c.emit([12, a, b, 0, 0, 0, pass], 2)?;
                c.has_output = true;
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

/// Reloads all `.fx` slots from `MELEE_CLOSET_HOME` (or built-ins), keeping last valid on error.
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

/// Validates and activates an unsaved in-memory preview draft without altering `FX1` exports.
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

/// Ends a local draft, revealing the exact last valid saved program again.
pub fn end_preview(slot: usize) {
    let mut guard = LIVE.write().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = guard.as_mut().and_then(|table| table.get_mut(slot)) {
        if entry.end_preview() {
            GENERATION.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Exports the exact last valid saved source as `FX1:<hex>`, never transient previews.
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

/// Encodes validated `.fx` program text into a versioned `FX1:<hex>` share seed.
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

/// Decodes and validates a versioned `FX1:<hex>` share seed back to `.fx` text.
pub fn decode_seed(seed: &str) -> Result<String, String> {
    let text = decode_text(seed)?;
    from_text(&text)?;
    Ok(text)
}

pub(super) fn seed_program(seed: &str) -> Result<Program, String> {
    from_text(&decode_text(seed)?)
}

/// Flattens all live/previewed programs into a single GPU storage buffer plus `(start_op, len_ops)` ranges.
pub fn pack_all_ops() -> (Vec<u32>, [(u32, u32); PRESETS.len()]) {
    ensure_loaded();
    let guard = LIVE.read().unwrap_or_else(|e| e.into_inner());
    let mut flat = Vec::new();
    let mut ranges = [(0u32, 0u32); PRESETS.len()];
    if let Some(table) = guard.as_ref() {
        for (i, slot) in table.iter().enumerate() {
            if let Some(p) = slot.active() {
                let start = (flat.len() / 7) as u32;
                for op in &p.ops {
                    flat.extend_from_slice(op);
                }
                ranges[i] = (start, p.ops.len() as u32);
            }
        }
    }
    if flat.is_empty() {
        flat.resize(7, 0);
    }
    (flat, ranges)
}
