# Toy Box: the furniture comes to the fighter

Approved by the owner 2027-01-01, from a playable mockup ("keep the fighter put", "love it, write up the design and
build it"). The mockup decides any behaviour this page leaves out.

## Why

The Toy Box grew from five outfit shelves to outfits, special moves, props, Melee items, shapes and sets. The screens
did not grow with it:

- At the Prop Cupboard the fighter is half off the screen, so the player dresses someone they cannot see.
- L/R steps through up to 13 lists. Getting from hats to props is nine presses.
- The same button means different things in the room, in the prop editor and in each of its modes. Mirror, motion and
  hide are only found by trying modes. Redo has no button at all.
- Highlighting an item shows nothing on the fighter until it is put on.
- "Clear props" cannot be undone and does not ask.

A player should be able to dress a fighter without learning a tool: look at the fighter, point at a thing, press A.

## Approaches

1. **Tidy in place.** Keep the three stations and the travelling camera, fix the prompts, group the 13 lists. Cheapest,
   but the fighter still leaves the screen and the editor keeps its modes.
2. **The furniture comes to the fighter (chosen).** The fighter and the camera stay. The Toy Box, the move bench and
   the Prop Cupboard take turns standing beside them. One set of buttons everywhere. Keeps the whole toy-room look,
   because shelves stay real objects.
3. **A flat 2D editor.** Lists and sliders over a dimmed room. Easiest to make complete; throws away what makes this
   the Toy Box.

## Goals

- The fighter is always whole and on screen.
- One button, one meaning, in every screen.
- Everything a player can do to an item is written out by name behind one button (X).
- Anything can be undone (Z), everywhere, including taking everything off.
- It still looks like Melee and like a toy box.

Not goals: new props, new save formats, changing what goes over the network, a sharing workshop.
It fails if the player has to remember which mode they are in.

## The room

The fighter stands on the trophy stand at the left. At the right, one of three pieces of furniture:

| furniture | shelves (physical tabs) | items |
|---|---|---|
| **Outfits**: the Toy Box, lid open, steps with pedestals | HEAD BACK BODY LEGS SHOES, on the lid | outfit pieces |
| **Moves**: the same steps, with the bench standing behind them | the fighter's four specials, on the bench crown | effect styles |
| **Props**: the Prop Cupboard | PROPS MELEE SHAPES SETS (MINE when there are imported models), plaques on the cupboard | props and saved sets |

Around them on the screen: the furniture bar top right (`L OUTFITS | MOVES | PROPS R`), **Wearing** top left (everything
the fighter has on, one line each, scrolls), the item's name tag under the furniture, and one line of button prompts at
the bottom. Messages are a short toast and go away by themselves.

The fighter **tries on whatever is highlighted**. Nothing is saved until A. The item already worn shows as it is.

## Buttons

| button | always means |
|---|---|
| stick | move the hand; left from the first column goes to Wearing, right comes back |
| A | put on / take off. A prop goes on and straight to Adjust; a set is added whole |
| B | back; from a shelf, the room menu |
| X | everything else this item can do, by name |
| Y | choose a fighter |
| Z | undo |
| L / R | the other furniture |
| D-pad left / right | the other shelves of this furniture |
| START | room menu |
| C-stick | turn the fighter, closer and further |

On **Wearing**: A on a prop adjusts it; A on an outfit or move goes to it on its shelf; X its options; B back.

Options open at the right, so the fighter stays in view. Left/right changes a value in place, A runs an action.

- **Prop:** Adjust, Colour, Motion, Attach to, Duplicate, Mirror to the other side, Exact numbers (left/right, up/down,
  forward/back, turn, tilt, lean, size), Hide/Show, Take off.
- **Prop on a shelf:** Put on without adjusting, Save what I am wearing as a set, Paste a share code.
- **Set on a shelf:** Add to what I am wearing, Wear only this set, Copy share code, Delete (own sets only).
- **Move:** Tune the effect, Edit cards, Play the move, Back to normal Melee.
- **Outfit:** Wear the whole outfit, Take off everything.
- **Room:** Save as skin (works in Slippi), Copy share code, Redo, Get more outfits, Take off all props, Reload my files,
  Leave the Toy Box.

## Adjust

A prop that has just been put on, or picked in Wearing, is adjusted on the body. The camera comes closer and the
furniture is out of the way. There are no modes:

- stick: slide it over the body; it follows the surface and changes attachment by itself
- hold R + stick: turn it
- hold L + stick up/down: resize it
- A: keep. B: put it back how it was (a prop that was just added comes off again). X: options. Z: undo
- mouse: drag to place, wheel to resize

A small card shows what it is on, its size and its turn. One visit to Adjust is one undo step.

## Constraints

- No file made from the disc goes into the repository. The sockets (where a head, a hand, a tail is on each fighter)
  are measured from the player's own disc when first needed.
- Saves (`falco-mixes.txt`, `props.txt`, sets) keep their formats.
- Prompts use only letters the game font has.

## Build order

1. Sockets measured from the disc; the recorded table goes.
2. The room's state: furniture and shelf instead of 13 lists; room-wide undo and redo.
3. The still camera, the three pieces of furniture in one place, the ambient items around them.
4. HUD: furniture bar, Wearing, name tag, prompts, toasts.
5. One `controls()` with the table above; trying on; option menus.
6. Adjust without modes; the old editor modes, gizmo page and prompts go.
7. Pictures of every screen on a large, a small and a flat fighter; the gate; `docs/rust-port/notes/toybox.md`.

## Calls made while writing this (not asked)

- The item that is highlighted and already worn is taken off with A, so "try on" shows it worn.
- L/R wraps around; the hand remembers its place on every shelf.
- Undo holds 64 steps for the fighter on the stand and starts empty when another fighter is chosen.
