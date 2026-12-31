use std::collections::HashSet;

use super::{
    LiveSlot, MAX_BYTES, PRESETS, SavedProgram, decode_seed, encode_seed, from_text,
    generate_preset, seed_program,
};
use crate::own_fx::Drawing;

macro_rules! check {
    ($condition:expr, $($message:tt)*) => {
        if !$condition {
            return Err(format!($($message)*));
        }
    };
}

pub(in crate::own_fx) fn check_workshop() -> Result<(), String> {
    check_generated()?;
    check_invalid()?;
    check_preview()?;
    Ok(())
}

fn check_generated() -> Result<(), String> {
    let golden = "fx 1\n# WG1 / reflector.fx\n# Lattice rim\nhex 0.76\nedge width:0.018:0.05\n\
                  fill front 1.3 0.92\nglow back 0.67 glow:0.25:0.95\n# Inset and moving corner ticks\n\
                  spin -0.05\nhex 0.41\nedge 0.035\nfill back 0.67 age:0.94:0.62\nreset_uv\n\
                  spin -0.05\nrepeat 6\noffset 0.76 0\nscale 0.24 0.11\ndisk 0.46\nfill front 1.6 0.93\n";
    check!(generate_preset(0, "  WG1:lattice  ")? == golden, "WG1 reference seed changed");
    for (slot, (name, family, _, built_in)) in PRESETS.iter().enumerate() {
        let mut unique = HashSet::new();
        let mut layouts = HashSet::new();
        let seeds = (0..256).map(|n| format!("roll-{n}")).chain(["焰 Spiral".into(), "é".repeat(64)]);
        for seed in seeds {
            let src = generate_preset(slot, &seed)?;
            check!(src == generate_preset(slot, &seed)?, "{name}/{seed}: not deterministic");
            check!(src != *built_in, "{name}/{seed}: returned the built-in");
            let program = from_text(&src)?;
            // Leave room for edits on top of the generator's composition.
            check!(program.len() <= 32 && program.cost <= 60, "{name}/{seed}: exceeded generation budget");
            let signals = program.used_signals();
            check!(signals.len() >= 3 && signals.contains(&"glow"), "{name}/{seed}: too few signal links");
            for front in [0, 1] {
                let has_fill = program.ops.iter().any(|op| op[0] == 11 && op[6] == front);
                check!(
                    has_fill == (front == 0 || *family == Drawing::Shine),
                    "{name}/{seed}: fill on wrong render pass"
                );
            }
            let share = encode_seed(&src)?;
            check!(decode_seed(&share)? == src, "{name}/{seed}: FX1 lost source bytes");
            check!(seed_program(&share)?.ops == program.ops, "{name}/{seed}: FX1 changed bytecode");
            layouts.insert(program.ops.iter().map(|op| op[0]).collect::<Vec<_>>());
            unique.insert(src);
        }
        check!(layouts.len() >= 3 && unique.len() >= 240, "{name}: seed diversity regressed");
    }
    Ok(())
}

fn check_invalid() -> Result<(), String> {
    for seed in ["", "  ", "WG1:", "WG2:roll", "FX1:abcd", "a\nb", "a\0b", &"a".repeat(129)] {
        check!(generate_preset(0, seed).is_err(), "accepted invalid generation seed {seed:?}");
    }
    for slot in [PRESETS.len(), usize::MAX] {
        check!(generate_preset(slot, "roll").is_err(), "accepted invalid slot {slot}");
    }
    let source = "fx 1\r\n# Bézier 🌀\r\ndisk 0.5\r\nfill back 1 1\r\n";
    let share = encode_seed(source)?;
    let upper = format!(" FX1:{}\n", share[4..].to_ascii_uppercase());
    check!(decode_seed(&upper)? == source, "FX1 lost UTF-8 or line endings");
    let at_cap = format!("{source}#{}", "a".repeat(MAX_BYTES - source.len() - 1));
    check!(decode_seed(&encode_seed(&at_cap)?)? == at_cap, "FX1 rejected exact size limit");
    let oversized = format!("{at_cap}a");
    check!(encode_seed(&oversized).is_err(), "FX1 encode accepted oversized source");
    for malformed in [
        "FX2:00".to_owned(),
        "FX1:0".to_owned(),
        "FX1:ff".to_owned(),
        "FX1:66782032".to_owned(),
        share.replacen("0a", "+a", 1),
        format!("FX1:{}", "00".repeat(MAX_BYTES + 1)),
    ] {
        check!(decode_seed(&malformed).is_err(), "FX1 accepted malformed input");
        check!(seed_program(&malformed).is_err(), "FX1 accepted malformed program");
    }
    Ok(())
}

fn check_preview() -> Result<(), String> {
    // A local slot keeps fx-check independent of user files and the renderer's live table.
    let saved = SavedProgram::new(PRESETS[0].3.to_owned())?;
    let mut slot = LiveSlot { saved: Some(saved), draft: None };
    let original = slot.active().unwrap().ops.clone();
    let export = slot.saved_seed();

    for seed in ["first draft", "second draft"] {
        let source = generate_preset(0, seed)?;
        let info = slot.preview(0, &source)?;
        let draft = from_text(&source)?;
        check!(info.index == 0 && info.len == draft.len() && info.cost == draft.cost, "incorrect preview metadata");
        check!(slot.active().unwrap().ops == draft.ops, "preview was inactive");
        check!(slot.saved_seed() == export, "preview leaked into FX1 export");
        check!(slot.preview(0, "fx 1\nfill back 0 1").is_err(), "accepted invalid preview");
        check!(slot.active().unwrap().ops == draft.ops, "invalid edit replaced last good preview");
    }

    check!(slot.end_preview() && !slot.end_preview(), "ending preview was not idempotent");
    check!(slot.active().unwrap().ops == original, "original program was not restored");
    check!(decode_seed(export.as_deref().unwrap())? == PRESETS[0].3, "saved export lost exact source");

    let mut rejected = LiveSlot::default();
    rejected.preview(0, PRESETS[0].3)?;
    check!(rejected.saved_seed().is_none(), "preview exported over rejected program");
    check!(rejected.end_preview() && rejected.active().is_none(), "preview changed original fallback");
    Ok(())
}

#[test]
fn workshop() -> Result<(), String> {
    check_workshop()
}
