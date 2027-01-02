# Our mods

What we make that Slippi cannot run, and anything else of ours that should reach every player, comes from melee.rs by
itself. Design and formats: `docs/superpowers/specs/2027-01-01-our-mods-design.md`.

**Game** (`rust/melee/src/updater/mods.rs`). The updater's worker reads `https://melee.rs/download/mods/stable/list.json`
at launch and every 6 hours, never in a match, with the switch and the exceptions of the updates ("Check for updates";
no tests, agents or YouGame copies). The list is signed with the update key.
- A new mod goes straight into `mods/<id>/`. One of stage forms alone (`.forms/`, `live_mods::Kind::Form`) is on the stage
  select at once and never mounts, so it does not keep a player from playing others. One that mounts works from the next
  launch.
- An update fetches the files that changed, waits in `mods/.updates/<id>` and is put in place at the next launch, before
  the mods mount.
- Off stays off, removed stays away. `mods/.ours.json` has the ids that were ever put in: without it, all come back.
- A mod that is taken off the list is removed as on the Mods page (into `.removed`, at the next launch).

**Publishing** (`tools/rust-port/release/mods.py`, needs the owner's OK each time): a mod is a folder with `mod.json`, whose
`listing` is for the page, and `pics/`. `publish` puts it on the test list, `promote` on the stable one. A game with
`MELEE_UPDATE_CHANNEL=test` reads the test list. Files that change need a higher version.

**A line of skins** is one mod: `skin_line.py LINE OUT` makes it from the maker's folder (`line.json`, a DAT for each fighter,
portraits, pictures). Each costume in its `mod.json` names its own fighter (`target`), which games before 0.1.17 refuse. Its
`source` has `skins_host::OURS` for a post: who has the mod sees the skin on an opponent, everybody else sees the retail
colour, and no game asks Nucleus or the site about it. All its skins have to pass the skeleton check, or the mod counts as
one that changes the game and keeps its player from others (`is_cosmetic_mod`). 30 lines (780 skins, 2027-01-02): 14 s
of checks, which the updater's thread does as each line goes in (`skins_host::check_ahead`); a start hashes only files whose
size or time changed (`skin_checks.rs`): 0.1 s, 2 s read cold from a hard disk.

**Trying it here**: `publish <folder> --to DIR --key K`, `python -m http.server --bind 127.0.0.1` over DIR, and a build without
`real-net` with `MELEE_UPDATE_TEST=1`, `MELEE_UPDATE_TEST_PUBKEY` (64 hex), `MELEE_OUR_MODS_URL=http://127.0.0.1:8000/mods`,
`MELEE_UPDATE_CHANNEL=test` and a mods folder of its own.
