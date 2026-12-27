# The merge checks (tools/rust-port/gate.sh)

`bash tools/rust-port/gate.sh` runs every check a merge into rust-port needs and prints `GATE OK` or `GATE FAILED`. The
goal is **3 minutes at most** (owner, Dec 26 2026). The old gate ran the same checks one after another in 20 to 60 minutes.

- It builds the game and its tests once, then runs all checks side by side (`gate.py`; the table at its top is the list,
  one reason per check).
- On the owner's PC (4 build jobs, 12 to 13 GB free, Dec 26 2026): **161 s** after a small change in `melee_modes`, 200 s
  after a larger rebuild.
- How many run at a time follows the free memory; two compiles run together only when both fit. Every check has its own
  directory and UDP ports.
- While you work: `--only 'build,lint-*,golden-*,synctest'`, the source rules, the recorded matches and a rollback run on
  the new exe. All of it before a merge.
- `--only 'np-*,slippi-*'`, `--skip build`, `--list`. A failed check's log and outputs stay in `build/gate/<step>/`.

## What makes it fast

| | before | now |
|---|---|---|
| exe under test | a clean release build | the `fast` profile, incremental, in a checkout that stays warm (`_build/gate`, gdws `merge`) |
| unit tests | the engine compiled a second time, with unwinding | the exe's own crates (`-Zpanic-abort-tests`, .cargo/config.toml) |
| arithmetic lint | its own toolchain, clippy, then eight MIR dumps (about 7 minutes) | the MIR one `cargo check` of the shipped feature set writes |
| game checks | one at a time | all at once |

`fast` and release give byte-identical output (notes/buildspeed.md). A release is checked itself: `release.py ship` unpacks the
package and runs the game checks and the rollback speed guard on it (`gate.sh --exe FILE`). An exe beside its PDB is not
what players have: every package up to 0.1.8 lacked `melee.snapmask`, and only this run showed it.

## Rules for a new check

- It finds something no other check can. Say what in its line of the table.
- It takes at most a minute alone, split into parts that run side by side if need be, and uses only `$OUT` and its eight
  ports from `$PORT`.
- A check that must run alone, or needs a quiet machine, belongs in `perf/`, not here.
- When the gate goes over 3 minutes it names its slowest steps. Cut there first.
