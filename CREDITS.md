# Aurora

Parts of the engine are a Rust port of [Aurora](https://github.com/encounter/aurora), copyright (c) 2022 Luke Street,
under the MIT license ([rust/melee_gx/LICENSE-AURORA](rust/melee_gx/LICENSE-AURORA)):

- the GX graphics layer (`rust/melee_gx`): the API, the command processor, TEV shaders and texture decoding;
- controller reading (`rust/melee_platform/src/aurora.rs`);
- the memory card folder (`rust/melee_data/src/card.rs`).

# Gameplay prior art

Project M / Project+ Turbo mode informed the native interrupt-window match rule:
credit the Project M Development Team and the Project+ team. The source consulted
in the project research was [ProjectMCodes Turbo.asm](https://github.com/Fracture17/ProjectMCodes/blob/master/GCTRM/Source/ProjectM/SpecialModes/Turbo.asm),
whose header credits Magus, Dantarion, standardtoaster and DukeItOut.

UnclePunch's **Melee Turbo Mode Replaces Single Button Mode**, for 20XX, is prior
art for a timed hit-confirm interrupt window. Its implementation was not available
for inspection in the research; the reported 40-frame and hitlag behavior is not
claimed as verified or reproduced here.

These are acknowledgements of ideas. No Project M, Project+, or UnclePunch code
was copied. The port's native rule implementation is original. The in-game
Credits screen also acknowledges both sources.

# UI emoji font

[Noto Emoji](https://github.com/googlefonts/noto-emoji), copyright 2013 Google LLC,
supplies the monochrome chat emoji fallback under the
SIL Open Font License 1.1. The subset, source version and reproduction command are
in `rust/melee_gx/assets/fonts/NotoEmoji-README.md`; the license is beside the font
in `NotoEmoji-OFL.txt`.

# Performance prior art

[melee-hd](https://github.com/itsarahtonin/melee-hd) by `itsarahtonin` (GPL-3.0-or-later)
heavily informed the simulation performance optimizations in the Rust port, including:

- **Cold NaN paths** (`rust/melee_core/src/fp.rs`), inspired by `melee-hd/crates/gekko-fp`
  moving NaN edge-case handling out-of-line (`#[cold]`) to keep the hot floating-point path
  tight.
- **Per-thread direct-mapped memoization tables** for `sinf`, `cosf` (`rust/melee_runtime/src/tu/gekko_fp.rs`)
  and `HSD_MtxSRT` (`rust/melee_runtime/src/tu/mtx.rs`), inspired by `melee-hd`'s `melee-sim`
  memo tables documented in `melee-hd/docs/performance.md`.

These are acknowledgements of optimization techniques and design insights. No `melee-hd`
source code was copied; all implementations in this repository are original.
