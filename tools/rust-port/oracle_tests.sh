#!/usr/bin/env bash
# Run the Rust workspace tests the way the C-oracle compares need them (docs/rust-port/notes/fn-identity.md):
# function merging off, so body-identical C callbacks keep distinct addresses (rustc's MergeFunctions folds them,
# and a state-table / callback hash then names two C functions with one id). -Z needs RUSTC_BOOTSTRAP on stable.
# Its own target dir: the flag changes codegen, and the shipping build/cargo stays as it is.
#   bash tools/rust-port/oracle_tests.sh [cargo test args...]    e.g. -p melee_items --no-fail-fast
set -euo pipefail
repo="$(cd "$(dirname "$0")/../.." && pwd)"
# most of these tests are generated and live in the attic, and one compiles the C as it runs (docs/rust-port/notes/attic.md);
# this puts back what is missing
command -v python >/dev/null 2>&1 || python() { python3 "$@"; }
python "$repo/tools/rust-port/attic.py" restore
cd "$repo/rust"
export RUSTC_BOOTSTRAP=1
export CARGO_UNSTABLE_PANIC_ABORT_TESTS=false   # some of them panic on purpose and go on
export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-Zmerge-functions=disabled"
# MSVC's linker folds identical COMDATs in a release link (/OPT:ICF is its default with /OPT:REF), which merges the
# same twins after rustc: fnsym::require_unmerged fails in every harness on Windows. Keep them apart there too.
# /INCREMENTAL:NO too: an incremental link makes every fn pointer the address of a jump thunk in the incremental link
# table, which has no symbol, so fnsym named the neighbour of the table (fnsym::resolve also follows such a jump).
case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) export RUSTFLAGS="$RUSTFLAGS -Clink-arg=/OPT:NOICF -Clink-arg=/INCREMENTAL:NO" ;; esac
export CARGO_TARGET_DIR="${ORACLE_TARGET_DIR:-$repo/build/cargo-oracle}"
# the disc tests (melee_core/test_support/disc.rs) fail without GW_ISO_VANILLA unless MELEE_SKIP_DISC_TESTS=1
if [ -z "${GW_ISO_VANILLA:-}" ]; then
  if [ -n "${MELEE_SKIP_DISC_TESTS:-}" ]; then echo "oracle_tests: WARNING no disc - the disc tests are SKIPPED, not passed" >&2
  else echo "oracle_tests: no disc - the disc tests will FAIL (set GW_ISO_VANILLA, or MELEE_SKIP_DISC_TESTS=1 to skip them)" >&2; fi
fi
# one test at a time inside each binary: the harnesses keep their state in `static mut`s (the log, the arena, the
# fn registry), and libtest's parallel threads race on it (tu_ftkirby segfaulted that way)
export RUST_TEST_THREADS="${RUST_TEST_THREADS:-1}"
exec cargo test --release "$@"
