# Our mods: one delivery for everything we make

Owner, 2027-01-01: a scalable way to deliver our own mods, above all those Slippi cannot run; they install and update by themselves; a page at `melee.rs/mods`.

**Goal.** One command publishes a mod. It is then on the site and in every game, with no change to the site and no release of the game.
**Not now.** Uploads by others, paid mods, a way to browse versions.

## Ways considered
1. Zips on a page, put in by hand: every update is work for every player. No.
2. In the game's own archive: each release grows by every mod, and a mod waits for a release. No.
3. **A signed list that the game reads at launch, files by their hash.** Chosen. The updater's key, fetch and timing serve it.

## On the server, under `[download] dir`
| path | what | cache |
|---|---|---|
| `mods/<stable or test>/list.json` | the signed list | 5 minutes |
| `mods/b/<sha256>.bin` | a mod's manifest, or one file of it packed | for good |
| `mods/p/<sha256>.jpg` | a picture, 16:9, with the mark | for good |

They are served at the same paths after `/download/`. Nothing there is ever changed or needs the server's trust; only `list.json` is replaced, last.

**list.json** is the updater's envelope `{"schema":1,"key","payload","sig"}`, Ed25519 over `"melee-rs mods v1\n" + payload`. The payload, a JSON text:

    {"schema":1,"product":"melee-rs-mods","channel":"stable","seq":1767300000,"date":"2027-01-01","mods":[
      {"id":"smashville-stages","name":"Smashville stages","ver":"1.0.0","date":"2027-01-01","kind":"stage","about":"…","min":"0.1.16",
       "auto":true,"both":true,"slippi":"no","link":"","size":9300000,"files":27,"manifest":"<sha256>","pics":["<sha256>",…]}]}

- `date`: of this version. `kind`: stage, skin, music, effect, menu, fighter, mode. `about`: plain text, paragraphs by an empty line.
- `min`: the oldest game that runs it. `auto`: it arrives turned on; else off, and the player turns it on in Mods. One that both players need and that mounts cannot arrive on: two players with different mounted mods do not play each other.
- `both`: both players need it online. `slippi`: no, direct or yes. `link`: for a mod that is on Nucleus, its post; then `manifest` is "" and there is nothing to install here.
- `size`: bytes to download for the whole mod. A mod that left the list leaves the game.

**A manifest:** `{"schema":1,"id","ver","files":[{"p":".forms/Mc_town.dat","n":1966499,"h":"<sha256>","b":"<sha256 of its .bin>","bn":170000}]}`. An update downloads only the files whose `h` changed.

**A packed file:** `"MRMP" 1`, then raw deflate of: `u16` count and that many names of disc files (`u8` length, name), `u32` count and that many steps (`u16` name or 0xFFFF, `u32` offset, `u32` length), then the bytes of the 0xFFFF steps in turn. All big-endian. So what the player's disc has is not in what we send. The result must have the hash `h`.

## In the game
- A mod is an ordinary folder `mods/<id>/` with `mod.json`; `.ours` in it is its manifest. Stage forms are in `.forms/`, which neither mounts nor counts for the players' identities.
- The updater's worker reads the list after its own check, never in a match. New mods go straight in, an update waits in `.updates/<id>` for the next launch.
- What the player turned off stays off, what they removed stays away. Ours never turns a player's mod off: if both replace the same file, ours arrives off.
- A list older than the last one seen is refused. Same switch and same exceptions (tests, agents, YouGame) as updates.

## Publishing
`tools/rust-port/release/mods.py publish <folder>…` packs and puts mods on the test list, `promote <id>` on the stable one, `withdraw <id>` takes one off. Each needs the owner's OK each time.
