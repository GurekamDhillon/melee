# The Nucleus menu page

A NUCLEUS row on the main menu opens a list of the mods on SSBM Nucleus, drawn with the game's own menu parts and font.
This step only browses. It installs nothing.

## The switch

Off by default. `MELEE_NUCLEUS_PAGE=1` turns it on. Off, the main menu is the retail one: five rows, no host work.

| Variable | Use |
|---|---|
| `MELEE_NUCLEUS_PAGE=1` | the row and the page |
| `MELEE_NUCLEUS_API`, `MELEE_NUCLEUS_DIR` | the site and the catalogue folder. Tests use a 127.0.0.1 address (`tools/rust-port/nucleus/fixture.py` is a made-up site) and a fresh folder, never the real site |
| `MELEE_NUCLEUS_PERF=1` | pump and frame times in the log, every 600 frames |

## How it fits together

- `melee_modes/src/tu/mnnucleus.rs`: the list. `mnnucleus_options.rs`: Sort and filter (Y). `mnnucleus_search.rs` and
  `name_keyboard.rs`: Search (Z), the retail name-entry keyboard. `menu_rows.rs`: the main menu's row.
- `melee_modes/src/tu/nucleus_page.rs`: what the page asks for and what it is given. Plain data, no game or host types.
- `melee/src/nucleus_page_host.rs`: answers the page from the engine (`melee/src/nucleus/`).
- Network, disk and picture decoding run on the engine's threads. The game thread only uses `try_lock`; if the engine
  is busy the page keeps what it has and asks again next frame.
- The page never calls `HSD_Rand`, so replays keep their hashes.
- Every close logs `nucleus <page|options|search>: closed, gobjs 0, texts 0`. Any other number is a leak.
- Look joints up with `lb_80011E24` directly, not through the slice helper: that one allocates on every call.
- The main menu's preview hides its own parts from its animation. Hiding it for the NUCLEUS row must remember which
  joints it hid (`preview_hide`, `preview_show`); clearing the flag everywhere draws every picture at once.

## The check

```
EXE=<melee.exe> CARD=<folder with USA/Card A> OUT=<folder outside the repo> bash tools/rust-port/nucleus/page_check.sh [rounds|frames|match|norand]
```

`GW_ISO_VANILLA` must be set. It starts its own made-up site on 127.0.0.1 and stops it by PID. It prints
`NUCLEUS PAGE OK` and exits 0 only if all of these hold:

- 50 rounds of scroll, category, Sort and filter, Search and leave: every close leaves nothing;
- live arena after round 50 within 64 KB of round 10;
- during a first sync of 3000 mods, in real time: pump p99 under 1000 us, no frame with 16 ms or more of work, frame
  interval p99 within 16.7 ms plus the plain menu's own jitter in the same run plus 0.5 ms (`SLACK_MS`);
- a match after a visit loads and runs 600 frames;
- no `HSD_Rand` in the page's files.

Use a release build for `frames`, on a PC that is not busy. Screenshots cost about 190 ms each, so take none while timing.
The frames check compares p99, so it does not catch one long frame.

## Known: single long frames on a busy PC

`melee_engine::arena::alloc` takes a spinlock, and the below-normal `arena-prefault` thread takes the same one. When every
core is busy that thread can lose its turn while holding the lock, and the game thread spins until it gets it back. The
sampler shows the spin; that this thread is the holder is read from the code, not caught in a stack. The plain main menu
does it too. A fix belongs in the arena: do not take the lock when there is nothing to do.

## What step 2 still owes

- installing a mod, and the Installed list;
- WebP and JPEG pictures;
- typing a search on a real keyboard;
- shader pipelines: the first visit on a new PC builds 4, which can leave the table and card out for a moment. Releases
  warm up by a first-run pass (`warm_pass.rs`) that visits no menus, so it needs a visit to this page.
  `tools/rust-port/perf/pipe_seed.sh` visits it, but what it makes is a local, untracked cache.
