#!/bin/bash
# The rollback GX mode (melee gx-mode, play_net::rollback_gx_mode): this exe (its host mask known) decodes on the thread; a
# copy without its mask (Linux: stripped, no .snapmask; Windows: no .pdb / .snapmask beside it) keeps the decode in the
# tick, and so does render interpolation, even with the mask and MELEE_GX_SYNC=0.
#   bash tools/rust-port/gx_mode_check.sh EXE OUTDIR
exe=$1; bare="$2/$(basename "$1")"; mkdir -p "$2"; cp "$exe" "$bare"; unset MELEE_GX_SYNC
[ "$(uname -s)" != Linux ] || strip --strip-all "$bare" 2>/dev/null
mode() { "$1" gx-mode 2>&1 | grep '^gx-mode:'; }
got="$(mode "$exe") | without its mask: $(mode "$bare") | with interpolation: $(MELEE_INTERP=1 MELEE_GX_SYNC=0 mode "$exe")"
rm -f "$bare"; echo "$got"
[[ $got == "gx-mode: thread"*" | without its mask: gx-mode: tick (host mask: none) | with interpolation: gx-mode: tick"* ]]
