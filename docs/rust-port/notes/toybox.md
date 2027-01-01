# Toy Box and the character select's wardrobe

Two places dress a fighter from the same outfit pieces, and both save the same way.

- **Saved skin**: `wardrobe::Shelf::make` with port 0. A mod `skins-mix-<key>` with a portrait taken from the fighter on a
  `mnfigure::Stand`, a stock icon when the head piece has one, and a zip for Slippi. The select lists it by name
  ("Falco mix 1").
- **Character select** (A on a portrait): SKINS / WARDROBE / STAGES. A port's unsaved mix is "Wardrobe mix", in
  `<mods>/.looks/parts.json`.
- **Toy Box** (`wardrobe/room.rs`): pieces from `<data>/toybox/pieces/<Pl>/<line>.dat`; what each fighter wears and the
  move effects are written to `falco-mixes.txt` as they change. Start > Save as skin makes the skin and installs the worn
  pieces, so the select's wardrobe page has them too. The effects are handed to `own_fx::toy_box` at boot and on every
  change.

## The room

The design is `docs/superpowers/specs/2027-01-01-toybox-ui-design.md`. The fighter and the one camera stay; one piece of
furniture stands beside them (`room.rs` `FURNITURE`, `SHELVES`; L and R change it).

| file | what |
|---|---|
| `room.rs` | loading, the camera, the hand (`step_cursor`, `go_to`, `moved`), trying on (`try_on`), `equip`, the scene |
| `room/adjust.rs` | a prop on the body: slide, turn, resize, mouse; copies, mirrors, what it is attached to |
| `room/modal.rs` | the menus: prop, size and turn, item, fighter, room |
| `room/hud.rs` | the plates over the scene, each painted again only when its words change |
| `room/undo.rs` | 64 whole looks; a visit to Adjust or a run on one menu row is one step |
| `room/cupboard.rs`, `bench.rs`, `editor.rs` | the Prop Cupboard, the effects bench, the card editor |

- **Any fighter fits** (`room::measured`): the size on the dais comes from the standing body's box, not from a table.
- **Sliding** (`props/snap.rs`): `Skin` is the costume's triangles in joint space without the parts hidden at rest,
  `Posed` is the body as it stands. A ray from the camera finds the contact; `carry` moves the prop with no more turn
  than the surface's, and `adjust::place` hangs it on the contact's socket at the size it had.
- **Size is relative to the prop's first socket** (`FighterProfile::fit`): the same crown is up to eight times its head
  scale on a small hand, so limits (`adjust::grow`, `PropInstance::clamp_online`) are on the product, never on the scale.
- **Online** another player's prop stays within `FighterProfile::reach` of its socket; `every_body_can_be_touched` checks
  that no part of any body is farther away.

Pictures without a window: `MELEE_SCENE=mode=toybox` with `MELEE_PAD_SCRIPT`, `MELEE_WINDOW_HIDDEN=1`, `MELEE_FRAME_DUMP`
and `MELEE_FRAME_DUMP_MENUS=1`.

## Props in Slippi

`room/props_bake.rs` writes the props into the costume, as parts behind all others: the game numbers the parts from joint to
joint and its tables hide them by number, so a part in front shifts them (Game & Watch got his hammer, Falco lost his props).
Each mesh follows its bone by weight. A model's own picture is a part of its own, and all plain colours together are one more
with a picture of them, because the game has no light on vertex colours. A costume has room for 124 parts: Bowser has 9 left,
Game & Watch 8, and a Melee item takes up to five. The vertices are shared 16-bit numbers as in the game's own models: with
floats for every corner Mario's three props weighed 192 KB, and the game's file cache (`lbMemory_80014FC8`) once ran out of
room in the third match of a row.

Seen in the netplay Slippi Dolphin with an m-ex ISO from Nucleus' `mexcli` (2027-01-01): Falco, Roy, Kirby, Mario, Bowser and
Game & Watch standing, taunting, running, jumping, crouching and in a jab. Our own engine and the tests showed none of these
faults, so look there after a change. Our zip has no stock icon; the Nucleus app adds one, bare `mexcli` does not.

Not tested: effects and props online between two computers.
