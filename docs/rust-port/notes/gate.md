# The merge checks (tools/rust-port/gate.sh)

`bash tools/rust-port/gate.sh` runs every check a merge into rust-port needs and prints `GATE OK` or `GATE FAILED`. The
goal is **3 minutes at most** (owner, Dec 26 2026). The old gate ran the same checks one after another in 20 to 60 minutes.

- It builds the game and its tests once, then runs all checks side by side (`gate.py`; the table at its top is the list,
  one reason per check).
- On the owner's PC (4 build jobs, Dec 27 2026): **71 s** after a small change. 237 s when every package is compiled again (a
  change in `melee_core`) while other builds run. `_build/gate` keeps the last five compiles of each package, so going from
  branch to branch compiles only what is new.
- How many run at a time follows the free memory; two compiles run together only when both fit. `GATE_GAMES=2`: at most two
  game checks at a time, of one or two games each. Every check has its own directory and UDP ports.
- Where several checkouts share a PC and its games take turns: `GATE_TURN` is a command that prints a line once ours may run, and
  ends their turn when its input closes. Only the game checks wait for it, and that wait is not counted.
- While you work: `--only 'build,lint-*,golden-*,synctest'`, the source rules, the recorded matches and a rollback run on
  the new exe. All of it before a merge.
- `--only 'np-*,slippi-*'`, `--skip build`, `--list`. A failed check's log and outputs stay in `build/gate/<step>/`.

## What makes it fast

| | before | now |
|---|---|---|
| exe under test | a clean release build | the `fast` profile, incremental, in a checkout that stays warm (`_build/gate`, gdws `merge`) |
| unit tests | the engine compiled a second time, with unwinding | the exe's own crates (`-Zpanic-abort-tests`, .cargo/config.toml); each program runs as soon as it is linked |
| test files | 36 programs, each linked with the engine (77 s) | one program per package, `tests/all.rs` (12 s) |
| arithmetic lint | its own toolchain, clippy, then eight MIR dumps (about 7 minutes) | the MIR one `cargo check` of the shipped feature set writes |
| game checks | one at a time, matches in real time | all at once, matches at four times the speed |

`fast` and release give byte-identical output (notes/buildspeed.md). A release is checked itself: `release.py ship` unpacks the
package and runs the game checks and the rollback speed guard on it (`gate.sh --exe FILE`). An exe beside its PDB is not
what players have: every package up to 0.1.8 lacked `melee.snapmask`, and only this run showed it.

`MELEE_SPEED=4` (dbgenv, 1 to 8) runs the game clock, the simulated lag and the time sync of a match that many times as fast, the
same on both sides: the same frames, inputs and rollback depths in a quarter of the time. `--exe` checks in real time.

Builds may go through the workspace's compiler wrapper (`_build/quickbuild`, its README). `build-check` then has
`QUICKBUILD=exact`: it still compiles only what has changed, but from the sources as they are and not from the wrapper's copies,
which can hide that a file lacks an import.

## Rules for a new check

- It finds something no other check can. Say what in its line of the table.
- A new test file needs its `mod` line in the package's `tests/all.rs`: the gate names one that has none.
- It takes at most a minute alone, split into parts that run side by side if need be, and uses only `$OUT` and its eight
  ports from `$PORT`.
- A check that must run alone, or needs a quiet machine, belongs in `perf/`, not here.
- When the gate goes over 3 minutes it names its slowest steps. Cut there first.
