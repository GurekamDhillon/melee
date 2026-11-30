#!/usr/bin/env bash
# Linux: strip a melee build and give the stripped copy its MELEE_SNAP_CHECK / rollback-load host mask.
#   tools/rust-port/strip_snapmask.sh <unstripped melee> [<stripped out>]   (default out: <exe>-stripped)
# The unstripped exe writes <out>.snapmask (`--write-snapmask <out>`: its .symtab's game spans, keyed by the GNU build-id
# the stripped copy keeps), so the stripped exe runs MELEE_SNAP_CHECK and its rollback loads exactly as the unstripped one
# (melee_engine/src/snapmask.rs). Without a sidecar a stripped exe has no mask and its loads rewind std's statics.
set -euo pipefail
src=${1:?usage: strip_snapmask.sh <unstripped melee> [<stripped out>]}
out=${2:-$src-stripped}
[ "$(realpath "$src")" != "$(realpath -m "$out")" ] || { echo "strip_snapmask: out must differ from the source (the source keeps the symbols)" >&2; exit 2; }
strip --strip-all -o "$out" "$src"
"$src" --write-snapmask "$out"
# the sidecar's name, as Rust's Path::with_extension("snapmask") makes it (the last extension replaced)
b=$(basename "$out"); if [[ $b == ?*.* ]]; then side=${out%.*}.snapmask; else side=$out.snapmask; fi
ls -l "$src" "$out" "$side"
