# The Nucleus menu page

A NUCLEUS row on the main menu opens a list of the mods on SSBM Nucleus, drawn with the game's own menu parts and font.
It browses them, installs them, turns them on and off and removes them.

## The switch

A player's game has our rows (`menu_rows::PLAYER`, set by the host before the menus). Every other run has the disc's menus and does no
work for ours: headless, agent and test runs, playback, spectating, clips. `MELEE_NUCLEUS_PAGE=1` or `=0` decides for any run.

| Variable | Use |
|---|---|
| `MELEE_NUCLEUS_PAGE` | `1`: our rows on the menus, and the pages behind them; `0`: the disc's |
| `MELEE_NUCLEUS_API`, `MELEE_NUCLEUS_DIR` | the site and the catalogue folder. Tests use a 127.0.0.1 address (`tools/rust-port/nucleus/fixture.py` is a made-up site) and a fresh folder, never the real site |
| `MELEE_NUCLEUS_PERF=1` | pump and frame times in the log, every 600 frames |
| `MELEE_TEST_TYPE=<tick>:<text>` | types into the open search on that tick, a line end is Enter; not in real-net builds |

## How it fits together

- `melee_modes/src/tu/mnnucleus.rs`: the list, and the menu's own panel behind every page of ours (`ours`: light, title).
- `melee_modes/src/tu/menu_list.rs`: the list's table: rows with a title and a tag, the highlight, the scroll arrows.
- `melee_modes/src/tu/mnrows.rs`: a page of rows on the rules page's plates, four or seven at a time, or nine in that table.
  A `Screen` says what its rows read and do: `mnnucleus_options.rs` for Sort and filter (Y), `mnreplays.rs` for the saved
  matches, which a worker in `melee/src/replays.rs` reads.
- `mnnucleus_search.rs` and `name_keyboard.rs`: Search (Z), the retail name-entry keyboard.
- `melee_modes/src/tu/menu_rows.rs`: the table of our rows on the game's own menus (Nucleus, LAB, Game Settings, Replays), and what a row asks the
  host to start (`Host`, answered by `browser.rs`). A row that cannot start now is dim and says why. Its words are painted
  into the plate's own label picture, in the letters of the disc's text font (`labels`).
- A real keyboard types into the search: `retail_flow.rs` hands it `PadSystem::ui_keys` while neither the settings overlay
  nor a mod's capture has the keyboard. Keys bound to a pad move nothing meanwhile (`PadSystem::hold_keyboard`). The
  Slippi connect code is entered with the pad only: a player whose keyboard is their pad would lose A there.
  `--record` keeps pads only, so a typed search is not in a recording.
- `melee_modes/src/tu/nucleus_page.rs`: what the page asks for and what it is given. Plain data, no game or host types.
- `melee_modes/src/tu/menu_parts.rs`: what every menu screen of ours draws with, and the list's cursor.
- `melee/src/nucleus_page_host.rs`: answers the page from the engine (`melee/src/nucleus/`).
- Network, disk and picture decoding run on the engine's threads. The game thread only uses `try_lock`; if the engine
  is busy the page keeps what it has and asks again next frame.
- `melee/src/nucleus/picture.rs`: PNG, JPEG, WebP and GIF, told by their bytes, at most 4096 a side and 9 million pixels.
  Decoders panic on some broken pictures and a release build aborts on a panic, so each picture has its own thread, and
  a panic hook parks that thread instead.
- `melee/src/nucleus/installed.rs`: what is in the mods folder, and each mod's state. `Engine::act` takes the page's A and X.
- The page never calls `HSD_Rand`, so replays keep their hashes.
- Every close logs `<nucleus page|nucleus options|nucleus mode|keyboard|replays|settings page>: closed, gobjs 0, texts 0`. Any other number is a leak.
- Look joints up with `lb_80011E24` directly, not through the slice helper: that one allocates on every call.
- The panel at the right of a menu ("Next Screen") is one animation with every picture in it. A row of ours names the frame of one of the
  disc's (`Extra::panel`).

## Installing

A installs; on a mod that waits or loads it cancels; on an installed one it turns it off or on. X twice removes.

- A mod goes on with all it needs, and off with all that needs it. What replaces the same files as one that goes on goes
  off, unless it needs that one; of several turned on together that replace the same files, only the first goes on
  (`installed::turn`, one edit of `enabled.txt`). The mod's row names the others.
- A mod of the kind `mode`, `gamemode` or `game_mode` adds a mode (`Mod::mode`; to the mount it is a misc mod). A on it
  opens a page of two rows (`CHOICE`), on the second: Start turns it on and restarts the game with the same options, "Use
  this mod" turns it on or off for the next launch.
- The page says "Installed" only for what the running game has: a folder it mounted when it started, a skin the registry
  took (`skins_host::verdicts`), or a mod that needs no launch (below). Everything else is "Next launch", "Turning off" or "Not loaded".
- Files are written into `.staging-*` and renamed into place under `mods/.write-lock`, an OS file lock that covers every
  thread and every running game. A second installer of the same files finds them there and writes nothing.
- X only lists the mod in `mods/.removed/pending.txt`. The next start moves the folder into `mods/.removed/` before
  anything is mounted, and only if no other game has the folder open (`mods/.in-use`, held shared while a game runs). It
  waits up to two seconds for one that is still closing, else until the start after. Nothing is deleted.
- Every start that mounts mods calls `installed::start` first: `play`, `spectate`, `clip` and `spectate-follow` in main.rs, a
  melee:// link that no running copy took in links.rs, the core v1 host in corev1.rs. A new one must do the same.
- An install never replaces a folder the running game mounted: `Env::gate`, asked before writing and before the rename.
- `enabled.txt` is the player's: its comments stay, and one that cannot be read is an error, not "every mod is on".
- Nothing starts or changes while online; a running install goes back in line.
- A post that failed, or went in only in part, is downloaded again on the next try.
- A post with several versions of the same file gets a folder for each: `nucleus-<post>-stage-grnba`, `-stage-grnba-2`, ... Each has the
  author's word for it in its name (from the file's or its folder's name, without what all of them say, else a number). Stage looks are all on and take turns; of two
  versions that replace the same mounted or single file only the first goes on. The page's row is for all of them together.

## Without a restart

Nucleus's loose mods for stages, songs, effect banks and menus are never mounted (`live_mods::kind`). Hand-made mods, zips
and mods with a file the game keeps from its boot on (`.ssm`, `EfCoData`, `EfMnData`, `IfAll`) are.

- `melee_engine/src/swaps.rs`: which installed file answers for a disc file. Each has an entry number of its own, so the
  preload cache takes it as a new file. **A row may change only before the cache registers the file, not between that and
  the opening.** Stages and banks change in `StageSkin_ApplyForLoad`, phase 1, just before the cache registers them; menu
  files whenever no match is on. `swaps::new_match` makes the cache register again after a rematch on the same stage.
- `melee/src/stage_looks.rs`: the shuffle, and the worker that reads, checks and hashes. A look is drawn the first time
  someone asks and kept until a match uses it; a match is counted when a stage is chosen (`mnStageSel_Scene_OnExit`), at
  `scenario::install`, or when a mode loads another stage. A demo of the title counts nothing.
- Online, in replays, when recording or spectating, and with a host's own network: only stage files that pass
  `stage_check`, no effect banks. Menu files not in replays, recordings or hosted runs, nor with `--np-css`. Stadium's other shapes (`GrPs1` to `GrPs4`)
  stay the disc's online until a changed one has been proven.
  A file whose ground hangs on a joint where the disc's does not (moving platforms added to Battlefield) is refused too: the match
  would keep the disc's platforms and draw the file's. Offline it loads whole.
- `.looks/stages.json`: what each stage has shown, and whether the disc's look is ticked. `.looks/stage-checks.json`: the
  check's answers, for one `STAGE_RULE` and one disc. Which looks are ticked is in `enabled.txt`, read again when another program writes it.
- `installed::slippi_block`: no Slippi search while a mounted mod could change the match. An `IfAll` passes only with the
  disc's countdown, whose animation the match waits for.
- `tools/rust-port/stages/looks_proof.py`: real looks against the disc's file, frame by frame. Run it after a change to the
  check or to how stages load; it needs an exe with the `pad-bot` feature and a folder of looks.

**What still waits for a launch, and why:** `.ssm` sounds (their banks have rooms of fixed size), `EfCoData`, `EfMnData` and
`IfAll` (they stay in a heap that outlives the scenes, and other code keeps pointers into them), and every mod that has one.

## The lists on the select screens

A on a portrait of the character select opens the list, with the pages Skins, Effects and Stages on L and R. Y on the stage
select opens the page of the stage under the cursor. `looks.rs` decides (pure, unit tested), `mnlooks.rs` draws,
`mncharsel_looks.rs` and `mnstagesel_looks.rs` are the two screens' sides. The stage select loads the character select's file for
the plate, at the first Y.

- **Stages:** one setting for the machine. A tick is the mod's line in `enabled.txt`; the disc's look is in `.looks/stages.json`.
- **Effects:** a look per part of a fighter, port and fighter, in `.looks/parts.json` (`"1 Fx 0": "nucleus-7-looks/Fx-0-70.dat"`).
  The port is the door, which is the player's place in the match, whichever controller it has. `part_choice.rs` gives the choices to
  `part_looks::set` between matches: every port's offline; online the first port's, in the port the player has there, and no
  other; nobody's in replays, hosted runs and when spectating. A look is read by the worker, which compares its bones with the
  disc's again. One that is not read yet is the disc's.
- An effects file is one mod for every player, and only offline: its particles draw from the match's random numbers.
- Off where both machines run the same select (`--np-css`).
- `stage_check::STAGE_RULE` numbers the check. Raise it with every change of the rule: `.looks/stage-checks.json` then starts afresh.
- The proof that a part's look changes nothing was made with made-up looks for every part (`MELEE_PART_TEST`), which are gone:
  `rust/melee_engine/src/part_looks/made.rs` in 28f33496d.

## Forms of a stage

L and R on the stage select go through Normal, Battlefield, Omega, Smashville and Town and City (`mnstagesel_forms.rs`,
files and net in `stage_forms.rs`). On a page each stage that has such a form here keeps its place, with a picture of the
form; the others are hidden, Random draws from the page, and the next select opens on the page of the last pick. A page
without a stage is skipped. The page's name and the L and R caps are one picture, `strip` in `menu_badge.rs`. None of it with an m-ex select, the strike board, `--np-css`, in replays, recordings or hosted runs.

- A form is a `GrNBa` file (pages 1, 3, 4) or a `GrNLa` file (page 2) with a label at the very end of its data, where
  nothing points: the picture (RGB565 as GX reads it), then `"MRSF" u8 1, u8 page, u8 stage, u8 0, u16 width, u16 height,
  [8] id, u32 0`. The id is the start of the SHA-256 of the file with the id as zeros. Everywhere else the file is an
  ordinary skin for Battlefield or Final Destination.
- They are found in `<mods>/.forms/*.dat` and among the installed stage looks.
- Battlefield and Omega forms are looks: the match is the disc's, and a peer without the file sees its own stage.
- The platforms of the other two move, so both players must have the same file. Message 0xDD (`FormsMsg`, bit 9 of the
  hello) has the sender's ids and, with the lock-in, the pick. The select offers only what both have, and `agreed` loads
  it on both sides or on neither. Only in the one-window online loop.
- A `.slp` names the form in `stageForm` of its metadata. That comes with the end of the match, so someone who watches
  live sees Battlefield; and Slippi's own playback does not know the key.

## Old skins

Skins of the older system, in `Cosmetics/skins/<slot>/`, are no longer put over a colour. At a launch each one becomes a skin of its own
(`mods/skins-local-<sha16>`), once, and the one that was chosen for a colour stays that colour's pick: X and Y stop on it instead
(`cosmetics_convert.rs`). Nothing in `Cosmetics/` and no setting is changed or deleted.

- `mods/.skins/converted.json` has one line per file: the skin it became, or why it could not. Such a file is listed with its
  reason under the fighter's skins. A skin the player removes is not made again.
- Undo: `melee cosmetics unconvert` moves the made skins to `mods/.removed/`. Older versions of the game still use `Cosmetics/` as before.
- Only the wearer sees such a skin: online the other player gets the colour. It is no longer on everyone who has that colour.
- Not converted: with `--mods DIR`, with `mods=0`, and in runs that are not a player's.

## Where the player's choices are

| File in the mods folder | What |
|---|---|
| `enabled.txt` | which mods are on, stage looks included |
| `.looks/stages.json`, `.looks/parts.json` | the disc's stages that are ticked and the shuffle; the look of each fighter's parts, by port |
| `.skins/converted.json` | old skins and their picks |
| `.removed/` | what was removed. Move a folder back to have it again |

**Only a player's game changes the mods folder.** A headless, agent or test run, `clip`, `spectate-follow` and the tools read the player's
and write nothing in it, unless they were given one (`--mods`, `MELEE_MODS_DIR`): `data_home::settle_mods`, asked by every
writer through `may_write`. In such a run the page's engine does not start. `page_check.sh hidden` checks it.

## The check

```
EXE=<melee.exe> CARD=<folder with USA/Card A> OUT=<folder outside the repo> bash tools/rust-port/nucleus/page_check.sh [check...|visit NAME]
```

`GW_ISO_VANILLA` must be set. It starts its own made-up site on 127.0.0.1 and stops it by PID. It prints
`NUCLEUS PAGE OK` and exits 0 only if all of these hold:

- 50 rounds of scroll, category, Sort and filter, Search and leave: every close leaves nothing;
- live arena after round 50 within 64 KB of round 10;
- during a first sync of 3000 mods, in real time: pump p99 under 1000 us, no frame with 16 ms or more of work, frame
  interval p99 within 16.7 ms plus the plain menu's own jitter in the same run plus 0.5 ms (`SLACK_MS`);
- a match after a visit loads and runs 600 frames;
- no `HSD_Rand` in the page's files.

The other checks are for the lists; the script's head says what each one does and which folders it needs. `looks_check.py` has the
ones for looks in running games.

`visit NAME` is for one screen at a time and only runs when asked for: it plays `NAME_pad.txt` and looks for that file's
`# want:` lines in the log.

Use a release build for `frames`, on a PC that is not busy. Screenshots cost about 190 ms each, so take none while timing.
The frames check compares p99, so it does not catch one long frame.

## Known: single long frames on a busy PC

`melee_engine::arena::alloc` takes a spinlock, and the below-normal `arena-prefault` thread takes the same one. When every
core is busy that thread can lose its turn while holding the lock, and the game thread spins until it gets it back. The
sampler shows the spin; that this thread is the holder is read from the code, not caught in a stack. The plain main menu
does it too. A fix belongs in the arena: do not take the lock when there is nothing to do.

## What step 2 still owes

- shader pipelines: the first visit on a new PC builds 4, which can leave the table and card out for a moment. Releases
  warm up by a first-run pass (`warm_pass.rs`) that visits no menus, so it needs a visit to this page.
  `tools/rust-port/perf/pipe_seed.sh` visits it, but what it makes is a local, untracked cache.
