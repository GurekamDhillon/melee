use std::vec::Vec;
use crate::setflow::paint::{measure, Canvas, Font, TextStyle};
use egui_winit::clipboard::Clipboard;
use melee_gx::own_fx::cards::{self, ProgramInfo, MAX_COST, MAX_OPS, PRESETS};
use melee_types::*;
use std::path::PathBuf;

// Defaults and slider limits follow the operands accepted by the card compiler.
struct Operand {
    label: &'static str,
    min: f32,
    max: f32,
    initial: f32,
}

const fn operand(label: &'static str, min: f32, max: f32, initial: f32) -> Operand {
    Operand { label, min, max, initial }
}

struct Spec {
    op: &'static str,
    operands: &'static [Operand],
    layered: bool,
}

const fn spec(op: &'static str, operands: &'static [Operand], layered: bool) -> Spec {
    Spec { op, operands, layered }
}

const RADIUS: Operand = operand("Radius", 0.01, 1.5, 0.65);
const WIDTH: Operand = operand("Width", 0.001, 0.5, 0.05);
const FREQUENCY: Operand = operand("Frequency", 0.1, 32., 4.);
const TONE: Operand = operand("Tone", -1., 2., 1.);
const SPECS: &[Spec] = &[
    spec("disk", &[RADIUS], false),
    spec("ring", &[RADIUS, WIDTH], false),
    spec("hex", &[RADIUS], false),
    spec("beam", &[RADIUS], false),
    spec("fill", &[TONE, operand("Opacity", 0., 1., 1.)], true),
    spec("glow", &[TONE, operand("Strength", 0., 3., 0.6)], true),
    spec("edge", &[WIDTH], false),
    spec("mask", &[operand("Amount", 0., 1., 1.)], false),
    spec("clear_mask", &[], false),
    spec("noise", &[FREQUENCY], false),
    spec("warp", &[FREQUENCY, operand("Strength", -0.4, 0.4, 0.08)], false),
    spec("rotate", &[operand("Radians", -32., 32., 0.25)], false),
    spec("spin", &[operand("Speed", -1., 1., 0.1)], false),
    spec("offset", &[operand("X", -1.5, 1.5, 0.2), operand("Y", -1.5, 1.5, 0.)], false),
    spec("scale", &[operand("X", 0.1, 8., 0.8), operand("Y", 0.1, 8., 0.8)], false),
    spec("repeat", &[operand("Sectors", 1., 16., 6.)], false),
    spec("scroll", &[operand("X", -1., 1., 0.1), operand("Y", -1., 1., 0.)], false),
    spec("reset_uv", &[], false),
];
const SIGNALS: &[&str] = &[
    "fixed", "age", "cycle", "radius", "angle", "base_radius", "base_angle", "width", "glow", "trail", "noise", "distance", "mask",
];
const DISABLED: &str = "# disabled: ";
const ACTIONS: &[&str] = &["Save .fx", "Recall saved .fx", "Roll a new effect", "Paste seed from clipboard", "Copy FX1 code to clipboard"];
const VISIBLE_CARDS: usize = 7;

struct Param {
    signal: usize,
    lo: f32,
    hi: f32,
}

struct Card {
    spec: &'static Spec,
    on: bool,
    front: bool,
    params: Vec<Param>,
}

impl Card {
    fn new(spec: &'static Spec) -> Self {
        Self { spec, on: true, front: true, params: spec.operands.iter().map(|o| Param { signal: 0, lo: o.initial, hi: o.initial }).collect() }
    }

    fn read(line: &str) -> Option<Self> {
        let mut words = line.split_whitespace();
        let name = words.next()?;
        let spec = SPECS.iter().find(|s| s.op == name)?;
        let mut card = Self::new(spec);
        if spec.layered {
            card.front = match words.next()? {
                "front" => true,
                "back" => false,
                _ => return None,
            };
        }
        for (param, o) in card.params.iter_mut().zip(spec.operands) {
            let number = |s: &str| s.parse::<f32>().ok().filter(|v| (o.min..=o.max).contains(v));
            let word = words.next()?;
            if let Some((signal, range)) = word.split_once(':') {
                let (lo, hi) = range.split_once(':')?;
                param.signal = SIGNALS.iter().skip(1).position(|&s| s == signal)? + 1;
                param.lo = number(lo)?;
                param.hi = number(hi)?;
            } else {
                param.lo = number(word)?;
                param.hi = param.lo;
            }
        }
        words.next().is_none().then_some(card)
    }

    fn write(&self, out: &mut String) {
        use std::fmt::Write;
        if !self.on {
            out.push_str(DISABLED);
        }
        out.push_str(self.spec.op);
        if self.spec.layered {
            out.push_str(if self.front { " front" } else { " back" });
        }
        for p in &self.params {
            if p.signal == 0 {
                let _ = write!(out, " {}", p.lo);
            } else {
                let _ = write!(out, " {}:{}:{}", SIGNALS[p.signal], p.lo, p.hi);
            }
        }
        out.push('\n');
    }

    fn fields(&self) -> Vec<Field> {
        let mut fields = Vec::new();
        if self.spec.layered {
            fields.push(Field::Layer);
        }
        for (i, p) in self.params.iter().enumerate() {
            fields.extend([Field::Signal(i), Field::Value(i, false)]);
            if p.signal != 0 {
                fields.push(Field::Value(i, true));
            }
        }
        fields
    }
}

#[derive(Clone, Copy)]
enum Field {
    Layer,
    Signal(usize),
    Value(usize, bool),
}

enum Page {
    Stack,
    Add(usize),
    Edit(usize),
    Actions(usize),
    Discard,
}

pub(super) struct Editor {
    slot: usize,
    stack: Vec<Card>,
    cursor: usize,
    page: Page,
    dirty: bool,
    live: Option<ProgramInfo>,
    invalid: Option<String>,
    status: Option<String>,
    clipboard: Option<Clipboard>,
}

impl Drop for Editor {
    fn drop(&mut self) {
        cards::end_preview(self.slot);
    }
}

fn parse(source: &str) -> Result<Vec<Card>, String> {
    let mut stack = Vec::new();
    let mut header = false;
    for (i, raw) in source.lines().enumerate() {
        let raw = raw.trim();
        let disabled = raw.strip_prefix(DISABLED).filter(|_| header);
        let line = disabled.unwrap_or(raw).split('#').next().unwrap().trim();
        if line.is_empty() {
            continue;
        }
        if !header && line == "fx 1" {
            header = true;
            continue;
        }
        if !header {
            return Err("Expected fx 1".into());
        }
        if stack.len() == MAX_OPS {
            return Err(format!("Stack holds at most {MAX_OPS} cards"));
        }
        let mut card = Card::read(line).ok_or_else(|| format!("Line {} has an invalid card", i + 1))?;
        card.on = disabled.is_none();
        stack.push(card);
    }
    if !header {
        return Err("Expected fx 1".into());
    }
    Ok(stack)
}

fn path(slot: usize) -> Option<PathBuf> {
    std::env::var_os("MELEE_CLOSET_HOME").map(|home| PathBuf::from(home).join(PRESETS[slot].0))
}

fn read_saved(slot: usize) -> Result<String, String> {
    if let Some(file) = path(slot) {
        match melee_core::inlimits::read_capped(&file, 8192) {
            Ok(bytes) => return String::from_utf8(bytes).map_err(|_| "Invalid .fx text".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(PRESETS[slot].3.into())
}

fn jog(i: usize, direction: i32, length: usize) -> usize {
    (i as i32 + direction).rem_euclid(length as i32) as usize
}

impl Editor {
    pub fn open(slot: usize) -> Self {
        let (_, family, style, builtin) = PRESETS[slot];
        let saved = read_saved(slot).and_then(|source| {
            let stack = parse(&source)?;
            let info = cards::preview(slot, &source)?;
            Ok((stack, info))
        });
        let (stack, live, status) = match saved {
            Ok((stack, info)) => (stack, Some(info), None),
            Err(e) => {
                let stack = cards::saved_seed(slot)
                    .and_then(|seed| cards::decode_seed(&seed).ok())
                    .and_then(|source| parse(&source).ok())
                    .unwrap_or_else(|| parse(builtin).expect("built-in card format"));
                (stack, cards::program(family, style), Some(format!("Saved .fx: {e}")))
            }
        };
        Self {
            slot, stack, cursor: 0, page: Page::Stack, dirty: false, live: cards::program(family, style),
            invalid: None, status, clipboard: None,
        }
    }

    fn source(&self) -> String {
        let mut out = String::from("fx 1\n");
        for card in &self.stack {
            card.write(&mut out);
        }
        out
    }

    fn changed(&mut self) {
        self.dirty = true;
        self.status = None;
        self.invalid = match cards::preview(self.slot, &self.source()) {
            Ok(info) => {
                self.live = Some(info);
                None
            }
            Err(e) => Some(e),
        };
    }

    fn load(&mut self, source: &str, dirty: bool) -> Result<(), String> {
        let next = parse(source)?;
        self.live = Some(cards::preview(self.slot, source)?);
        self.stack = next;
        self.cursor = 0;
        self.dirty = dirty;
        self.invalid = None;
        Ok(())
    }

    fn save(&mut self) -> Result<(), String> {
        let source = self.source();
        cards::encode_seed(&source)?;
        let file = path(self.slot).ok_or("Set MELEE_CLOSET_HOME to save")?;
        crate::nucleus::queue::write_atomic(&file, source.as_bytes()).map_err(|e| e.to_string())?;
        let (_, errors) = cards::reload();
        if let Some(e) = errors.into_iter().find(|e| e.starts_with(PRESETS[self.slot].0)) {
            return Err(e);
        }
        cards::end_preview(self.slot);
        self.dirty = false;
        self.invalid = None;
        Ok(())
    }

    fn clipboard(&mut self) -> &mut Clipboard {
        self.clipboard.get_or_insert_with(|| Clipboard::new(None))
    }

    fn action(&mut self, i: usize) -> Result<String, String> {
        match i {
            0 => {
                self.save()?;
                Ok(format!("Saved {}", PRESETS[self.slot].0))
            }
            1 => {
                self.load(&read_saved(self.slot)?, false)?;
                Ok("Recalled saved effect".into())
            }
            2 => {
                let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
                let seed = format!("{:x}", time.as_nanos());
                self.load(&cards::generate_preset(self.slot, &seed)?, true)?;
                Ok(format!("Rolled WG1:{seed}"))
            }
            3 => {
                let seed = self.clipboard().get().ok_or("Clipboard unavailable")?;
                let seed = seed.trim();
                if seed.is_empty() {
                    return Err("Clipboard is empty".into());
                }
                let source = if seed.starts_with("FX1:") { cards::decode_seed(seed)? } else { cards::generate_preset(self.slot, seed)? };
                self.load(&source, true)?;
                Ok("Imported seed".into())
            }
            _ => {
                let code = cards::encode_seed(&self.source())?;
                let clipboard = self.clipboard();
                clipboard.set_text(code.clone());
                if clipboard.get().as_deref() != Some(code.as_str()) {
                    return Err("Clipboard write failed".into());
                }
                Ok("Copied FX1 code".into())
            }
        }
    }

    /// True when the player backs out to the Workshop.
    pub fn controls(&mut self, press: i32, dx: i32, dy: i32) -> bool {
        let hit = |key| press & key != 0;
        if hit(HSD_PAD_B) {
            self.page = match self.page {
                Page::Stack if self.dirty => Page::Discard,
                Page::Stack => return true,
                _ => Page::Stack,
            };
            return false;
        }
        if hit(HSD_PAD_START) {
            self.page = if matches!(self.page, Page::Actions(_)) { Page::Stack } else { Page::Actions(0) };
            return false;
        }
        match self.page {
            Page::Discard => return hit(HSD_PAD_A),
            Page::Stack => {
                let len = self.stack.len();
                if hit(HSD_PAD_Y) {
                    if len == MAX_OPS {
                        self.status = Some(format!("Error: stack holds {MAX_OPS} cards"));
                    } else {
                        self.page = Page::Add(0);
                    }
                } else if len != 0 {
                    if dy != 0 {
                        self.cursor = jog(self.cursor, dy, len);
                    } else if hit(HSD_PAD_A) {
                        self.page = Page::Edit(0);
                    } else if hit(HSD_PAD_X) {
                        self.stack[self.cursor].on ^= true;
                        self.changed();
                    } else if hit(HSD_PAD_Z) {
                        self.stack.remove(self.cursor);
                        self.cursor = self.cursor.min(self.stack.len().saturating_sub(1));
                        self.changed();
                    } else if hit(HSD_PAD_L | HSD_PAD_R) {
                        let next = (self.cursor + hit(HSD_PAD_R) as usize).saturating_sub(hit(HSD_PAD_L) as usize).min(len - 1);
                        if next != self.cursor {
                            self.stack.swap(next, self.cursor);
                            self.cursor = next;
                            self.changed();
                        }
                    }
                }
            }
            Page::Add(i) => {
                if hit(HSD_PAD_A) {
                    self.cursor = (self.cursor + 1).min(self.stack.len());
                    self.stack.insert(self.cursor, Card::new(&SPECS[i]));
                    self.page = Page::Stack;
                    self.changed();
                } else if dy != 0 {
                    self.page = Page::Add(jog(i, dy, SPECS.len()));
                }
            }
            Page::Edit(i) => {
                let card = &mut self.stack[self.cursor];
                let fields = card.fields();
                if !fields.is_empty() {
                    if dy != 0 {
                        self.page = Page::Edit(jog(i, dy, fields.len()));
                    } else if dx != 0 {
                        match fields[i] {
                            Field::Layer => card.front ^= true,
                            Field::Signal(p) => {
                                let param = &mut card.params[p];
                                param.signal = jog(param.signal, dx, SIGNALS.len());
                                if param.signal != 0 && param.hi == param.lo {
                                    let o = &card.spec.operands[p];
                                    param.hi = (param.lo + (o.max - o.min) * 0.1).min(o.max);
                                }
                            }
                            Field::Value(p, high) => {
                                let o = &card.spec.operands[p];
                                let param = &mut card.params[p];
                                let value = if high { &mut param.hi } else { &mut param.lo };
                                let step = if card.spec.op == "repeat" { 1. } else { (o.max - o.min) / 50. };
                                *value = (*value + dx as f32 * step).clamp(o.min, o.max);
                            }
                        }
                        self.changed();
                    }
                }
            }
            Page::Actions(i) => {
                if hit(HSD_PAD_A) {
                    match self.action(i) {
                        Ok(msg) => {
                            self.status = Some(msg);
                            self.page = Page::Stack;
                        }
                        Err(e) => self.status = Some(format!("Error: {e}")),
                    }
                } else if dy != 0 {
                    self.page = Page::Actions(jog(i, dy, ACTIONS.len()));
                }
            }
        }
        false
    }

    pub fn paint(&self, c: &mut Canvas, font: &mut Font, label: &str) {
        let cyan = 0x70f0dfff;
        let gold = 0xffd369ff;
        let cream = 0xf4f0dcff;
        let muted = 0xa0b1c8ff;
        let txt = |c: &mut Canvas, font: &mut Font, text: &str, x, y, width: f32, size, color| {
            let mut style = TextStyle { bold: 1.15, ..TextStyle::plain(size, color) };
            style.size *= (width / measure(font, text, &style)).min(1.);
            c.text(font, text, x, y, &style);
        };
        c.round_box(24., 23., 464., 465., 16., 0x0b2028ff, 0x465874ff, 3.);
        txt(c, font, label, 42., 34., 422., 34., gold);
        let cost = self.live.as_ref().map_or_else(|| "No active card program".into(), |info| {
            let mode = if self.invalid.is_some() { "LAST VALID" } else { "LIVE" };
            format!("{mode}   {} / {MAX_OPS} OPS   {} / {MAX_COST} COST", info.len, info.cost)
        });
        txt(c, font, &cost, 42., 74., 318., 20., cyan);
        txt(c, font, if self.dirty { "UNSAVED" } else { "" }, 373., 74., 92., 20., gold);
        let msg = self.status.as_deref().or(self.invalid.as_deref()).unwrap_or("");
        let warning = self.invalid.is_some() || msg.starts_with("Error:") || msg.starts_with("Saved .fx:");
        txt(c, font, msg, 42., 98., 422., 23., if warning { 0xffa080ff } else { cyan });

        let line = |c: &mut Canvas, font: &mut Font, i: usize, name: &str, active: bool, off: bool, meter: Option<f32>| {
            let y = 130. + i as f32 * 41.;
            c.round_box(36., y, 440., 36., 6., if active { 0x1e4658ff } else { 0x132c34ff }, if active { cyan } else { 0x294450ff }, 1.5);
            if let Some(value) = meter {
                c.rect(47., y + 30., 418., 3., 0x294450ff);
                c.rect(47., y + 30., 418. * value, 3., cyan);
            }
            txt(c, font, name, 47., y + 3., 416., 26., if active { gold } else if off { muted } else { cream });
        };
        let window = |i: usize, len: usize| i.saturating_sub(3).min(len.saturating_sub(VISIBLE_CARDS));
        let (help, help2) = match self.page {
            Page::Stack => {
                if self.stack.is_empty() {
                    line(c, font, 0, "Empty stack", false, true, None);
                }
                let start = window(self.cursor, self.stack.len());
                for (i, card) in self.stack.iter().enumerate().skip(start).take(VISIBLE_CARDS) {
                    let links = card.params.iter().filter(|p| p.signal != 0).map(|p| SIGNALS[p.signal]).collect::<Vec<_>>().join(" + ");
                    let off = if card.on { "" } else { "  OFF" };
                    let detail = if links.is_empty() { off.into() } else { format!("{off}  /  {links}") };
                    let title = format!("{:02}   {}{detail}", i + 1, card.spec.op.replace('_', " "));
                    line(c, font, i - start, &title, i == self.cursor, !card.on, None);
                }
                ("A Edit   Y Add   X Toggle   Z Remove", "L/R Move Card   Start Actions   B Back")
            }
            Page::Add(selected) => {
                let start = window(selected, SPECS.len());
                for (i, spec) in SPECS.iter().enumerate().skip(start).take(VISIBLE_CARDS) {
                    line(c, font, i - start, &spec.op.replace('_', " "), i == selected, false, None);
                }
                ("Add a card after the selection", "Up/Down Select   A Add   B Back")
            }
            Page::Edit(selected) => {
                let card = &self.stack[self.cursor];
                let fields = card.fields();
                if fields.is_empty() {
                    line(c, font, 0, "No adjustable parameters", false, true, None);
                }
                for (i, field) in fields.into_iter().enumerate() {
                    let (name, meter) = match field {
                        Field::Layer => (format!("Layer   < {} >", if card.front { "Front" } else { "Back" }), None),
                        Field::Signal(p) => (format!("{} signal   < {} >", card.spec.operands[p].label, SIGNALS[card.params[p].signal]), None),
                        Field::Value(p, high) => {
                            let param = &card.params[p];
                            let o = &card.spec.operands[p];
                            let value = if high { param.hi } else { param.lo };
                            let end = if param.signal == 0 { "" } else if high { " max" } else { " min" };
                            (format!("{}{end}   < {value:.3} >", o.label), Some((value - o.min) / (o.max - o.min)))
                        }
                    };
                    line(c, font, i, &name, i == selected, false, meter);
                }
                (card.spec.op, "Up/Down Field   Left/Right Adjust   B Back")
            }
            Page::Actions(selected) => {
                for (i, name) in ACTIONS.iter().enumerate() {
                    line(c, font, i, name, selected == i, false, None);
                }
                let hint = if selected == 3 { "FX1 share code or WG1 seed text" } else { "Save applies to this style" };
                (hint, "Up/Down Select   A Confirm   B Back")
            }
            Page::Discard => {
                line(c, font, 0, "Discard unsaved changes?", true, false, None);
                ("A Discard   B Keep Editing", "Start Actions")
            }
        };
        txt(c, font, help, 42., 427., 422., 23., cream);
        txt(c, font, help2, 42., 454., 422., 23., cyan);
    }
}
