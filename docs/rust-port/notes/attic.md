# The attic: what left the branch, and how to get it back

2026-12-26. Two things made up 63.6% of the repo's code and none of the game. They are no longer in the branch:

| part | files | lines of code | what |
|---|---|---|---|
| `c` | 4,920 | 1,159,958 | the retired C build: `src/`, `libs/`, `extern/`, `cmake/`, most of `pc/`, the decomp's tools and nix files |
| `oracles` | 1,174 | 1,509,940 | 1,040 generated files that compare the port with that C, 107 hand-written tests that do not compile without them, 27 helpers only they use |

Nothing was deleted from git. Both parts are whole at commit `4bc093f0d` (tag `attic-2026-12-26`), an ancestor of this
branch, and come back exactly as a checkout writes them. No game source, no recorded test data and no live tool went with them.

## Getting them back

```sh
python tools/rust-port/attic.py status             # what is here, missing or changed
python tools/rust-port/attic.py restore c          # or: oracles; or nothing for both. About 5 seconds
python tools/rust-port/attic.py clean c            # take them away again
```

`bash tools/rust-port/oracle_tests.sh ...` works as before: it restores both parts first.

Restored files are git-ignored, so they never show up in `git status` or in a commit. Search tools that honour
`.gitignore` skip them too: use `rg --no-ignore`. The script never overwrites or removes a file you changed, and it
refuses to work through a folder that is a symlink or a junction.

**Reading the C needs no restore:**

```sh
git grep -n ftCo_Landing_Enter 4bc093f0d -- src
git show 4bc093f0d:src/melee/ft/fighter.c
```

Paths like `src/melee/...` and `pc/platform/...` in older notes mean the tree at that commit.

## Changing something that is archived

- **An oracle test you want to maintain:** restore, edit, then `git add -f` the file and everything it names (`mod`,
  `#[path]`, `include!`). A file git tracks is no longer in the attic. Leave a dependency behind and
  `cargo test -p <crate>` stops compiling for everyone else.
- **A regenerated oracle** lands on an ignored path, so `git status` stays silent about it. `attic.py status` lists it as
  changed; `git add -f` commits it.
- **A new file:** just add it. The list holds exact files, and only folders that were archived whole (`src/`, `libs/`,
  `extern/`, `cmake/`, `pc/platform/`...). A new file inside one of those folders is ignored like the rest: `git add -f`.
- **A merge from an older branch** that touched an archived file stops with "deleted by us". `git rm <file>` leaves it in
  the attic (the edit stays in that branch's history); `git add -f <file>` brings the edited file back.
- **The C:** STATUS.md has the rule. It is read, never changed.

The list itself is the marked section at the end of `.gitignore` (c) and of `rust/.gitignore` (oracles).

## What stayed, and why

- **`config/`**: the live referee, the mod importer and the DOL tools read `symbols.txt` and `splits.txt`.
- **From `pc/`**: the LAB mods and their tools, the Envoy art and its generators (compiled into the game), the README's
  logos, one test fixture, the licences, `gdlp_export.py`, `png2gx.py`.
- **Three files of the old UI**: `pc/tests/atlas_ui_stub.lua`, `pc/platform/gw_ui_screen.h` and `gw_ui_val.h`. The LAB check
  (`pc/geno/tools/lab_stage_d_check.lua`) runs on the stub, and the stub reads its limits from the two headers.
- **36 generated tests of melee_runtime** and what they use. `melee_runtime/Cargo.toml` names them one by one, and cargo
  refuses the whole workspace when such a file is missing. Taking the entries out instead would be worse: after a
  restore cargo would find the files by itself, with the wrong harness, and run nothing.
- **The THP decoder's unit test** (`melee_runtime`, `src/tu/THPDec.rs`). It compiles the C as it runs, so a plain
  `cargo test -p melee_runtime` fails there and names the restore command. The gate does not run it.
- **The recorded data** (`rust/*/tests/data/`, 9.1 million lines, 495 MB). It is data, not code. Much of it serves only
  archived tests, so it is the next candidate if the checkout should shrink further.

## What was checked

Against the untouched tree at `4bc093f0d`, on Windows, 2026-12-26:

| check | result |
|---|---|
| the release exe, built in the same folder before and after | the same 40,439,808 bytes, except 70: the git hash and the linker's stamps |
| a restore | all 13,954 files are back, and only the 47 this change edits differ |
| all 1,059 test programs, restored | the same results. 263 of them already failed before |
| the 679 test programs left in the branch, not restored | the same, except the THP test, which needs the C (above) |
| the 14 wasm mods, the LAB check, the release scripts' tests | the same output |

## The workspace repo

Tools there that read the C from the game checkout (`GW_MELEE`, else `<workspace>/melee`), such as `tools/port`,
`tools/mex_port`, `tools/geno`, `tools/model_parts`, `tools/roguelite` and `ports/ir`, stop with an error on a
checkout of this branch. Run `attic.py restore c` in it, or point `GW_MELEE` at a `pc-port` checkout, the branch most of
them were written for.

## Traps

- **To git a restored file is disposable.** Switching to a commit from before 2026-12-26 overwrites it without a word, your
  edits included, and switching back removes it. `git clean -X` and `git worktree remove` delete it too, and `git status`
  never mentions it. `git add -f` what you edited first, or switch with `git checkout --no-overwrite-ignore`, which stops
  instead.
- **Regenerating is not restoring.** Of 176 regenerated items oracles, 107 came out identical, 50 differ and 19
  generators fail: some files were edited by hand afterwards. Get them from git.
- **A generator that finds no C can still write its output.** Without the tree, `gen_extattr.py` wrote an empty table
  over a live one, `rust/melee_chara/gen/port_r2.py` emptied a character module and exited 0, `gen_round5.py` to
  `gen_round8.py` overwrote live `itfwd*.rs` files before crashing, and `melee_world/cref/gen_forward_r4_ref.sh` and
  `gen_trivial_r3_ref.sh` did the same to `gr/forward.rs` and `gr/trivial.rs`. These and the other scripts that search the
  C now call `attic.need("c")`, which stops and names the restore command. Do the same in a new one.
- **Two scans of the C became files**, so that nothing live needs it: `tools/mex-import/src/returns.tsv` (return types for
  the mod importer; without them it built fine and mistyped guest pointers) and `tools/rust-port/c_index.tsv` (the logic
  lint; `lint_logic.py --write-c-index` rebuilds it from a restored tree).
