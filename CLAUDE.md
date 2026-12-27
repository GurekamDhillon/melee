# melee (rust-port): notes for agents

A native Rust engine for *Super Smash Bros. Melee* (NTSC 1.02), ported from the `doldecomp/melee` decompilation.
**Start at `docs/rust-port/STATUS.md`**: decisions and hard rules, crate map, commands, topic index. This file only says
where things are.

> **The C / PPC-retarget build is legacy and deprecated (owner, 2026-11-27).** Do not update, fix, maintain or rebuild
> it, and do not merge doldecomp upstream changes into it. You may read it and run existing binaries as a reference. All
> work goes into the Rust rewrite. The correctness reference is the retail `main.dol`, not the C build. Since
> 2026-12-26 its source is in the attic (below).

## Layout

| dir | what |
|---|---|
| `rust/` | the Cargo workspace: engine, game logic, wasm mods (`rust/mods/`). Crate map in STATUS.md |
| `docs/rust-port/` | status, one note per topic (`notes/`), goldens (hash CSVs only) |
| `docs/specs/` | the MIT specs: mod ABI, hooks, NHV1 state hash, Geno |
| `tools/rust-port/` | the gate, goldens, lints, generators and audits |
| `tools/mex-import/` | the m-ex mod importer, a member of the `rust/` workspace |
| `config/GALE01/` | symbol and split tables of the retail DOL; the referee and the importer read them |
| `pc/` | what is still used from the old port: the LAB mods and their tools (`pc/geno/`), the Envoy art (`pc/scripts/examples/envoy_*`), the README's logos |

The build system of the old port, releases and research live in the **workspace repo**
(`GurekamDhillon/gd-melee-workspace`), which expects this checkout at `<workspace>/melee`; its `CLAUDE.md` and
`docs/NEXT-SESSION.md` are the project-level notes.

## The attic

The retired C tree and the generated C-vs-Rust oracle tests are in git at `4bc093f0d` but not in the branch
(`docs/rust-port/notes/attic.md`). A path like `src/melee/...` in a comment or a note means the tree at that commit.

```sh
git grep -n <pattern> 4bc093f0d -- src pc          # search the C
git show 4bc093f0d:src/melee/ft/fighter.c          # read a file
python tools/rust-port/attic.py restore c          # put the tree back, git-ignored (`rg` needs --no-ignore)
bash tools/rust-port/oracle_tests.sh -p <crate>    # the oracle tests; restores them first
```

`git show 4bc093f0d:CLAUDE.md` is this file as it was, with the C build's rules (the shim boundary, the retargeter,
building and checking).

## Conventions

- **Lean and tight** (owner, 2026-12-26). Look for an existing helper first. Write only for the user you have. What a
  change replaces leaves in the same branch. Generated output, recorded data and one-off scripts stay out of git. When
  it works, read your diff once more and cut, then report the lines added and removed. The full rules and the list of
  shared helpers: `docs/LEAN-CODE.md` in the workspace repo.
- Match the surrounding code: comments explain *why* and cite the decomp function or the m-ex asm they mirror
  (`ftCo_LandingAir_EnterWithLag`, `ftCo_800986B0`...). Numbers from the game come from its tables (PlCo, attributes),
  never typed in.
- Never commit disc-derived data, and never print the disc path.
- Commit messages: what changed and the cause, with the function names; a "not built or run" line when that is the case.
