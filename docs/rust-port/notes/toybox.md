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

Not there: the room does not try a piece on while it is only highlighted; effects online are untested.
