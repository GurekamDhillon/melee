# Capturing the client from boot to the online "searching" screen

`boot_to_online.txt` is a pad script for `MELEE_PAD_SCRIPT` that walks boot, the memory-card prompt, title, main menu,
1-P Mode, Online Play, the Slippi online page, Unranked and the online CSS ("Searching for opponent"), about 1500 frames.

    MELEE_FRAME_DUMP=<dir> MELEE_FRAME_DUMP_MENUS=1 MELEE_SLIPPI_MENUS=on \
    MELEE_CARD_PATH=<empty dir> MELEE_PAD_SCRIPT=tools/rust-port/capture/boot_to_online.txt \
    melee play --iso <disc> --max-frames 1600

Frames are `<dir>/m000001.png`, `m000002.png`, ... one per present (60 per second, a few more than ticks run). Match
frames keep their old names `<5 digits>.png` (game frame number). `MELEE_FRAME_DUMP_EVERY=n` keeps every nth present and
`MELEE_FRAME_DUMP_RANGE=a-b` limits present numbers (see `rust/melee/src/frame_dump.rs`). Menu frames are 4:3: 1280x960
at the default render scale 2 (`MELEE_RENDER_SCALE=3` gives 1920x1440; pillarbox to 16:9 when encoding). An empty
`MELEE_CARD_PATH` shows the memory-card prompt; with a save on the card the prompt is skipped and the script still works.

## Scene ids (for `until <id> [buttons_hex [on period]]`), in boot order
| id | screen |
|----|--------|
| 42 | memcard (memory-card prompt: "Create Game Data?" Yes is the default, then "Game Data has been created") |
| 28 | opening movie |
| 0 | title (Press Start) |
| 39 | loading scene between title and menu (no name) |
| 1 | menu: main menu, 1-P Mode, VS Mode and the Slippi "Online Play" page are all inside it |
| 8 | css: character select, also the online CSS (Unranked Mode, "Searching for opponent") |
| 2 | vs match |

`until` ends when the scene is current, pressing `buttons` for `on` of every `period` frames while it waits.

## Buttons (hex, OR them together)
A 0100, B 0200, X 0400, Y 0800, START 1000, Z 0010, R 0020, L 0040, D-left 0001, D-right 0002, D-down 0004, D-up 0008.
Line: `<frames> <buttons_hex> [stickX stickY ...]`. "Press A for 4 frames": `4 0100 0 0`.

## Menu path (Slippi layer on)
Main menu: 1-P Mode (A) -> rows Regular Match, Event Match, **Online Play** (Down, Down, A), Stadium, Training ->
online page, cursor on **Unranked** (Ranked/Ladder row only when a ladder is configured; Direct is the next row down) ->
A -> online CSS.

## Sign-in
MELEE_SLIPPI_MENUS=on reaches the "Searching for opponent" CSS without a sign-in (the real run did, offline, loopback
only). It shows "Unranked Mode / Select your character / Searching for opponent / Press Z to cancel" and logs
"Unranked needs a matchmaking server"; the connection panel stays at 1 and A on a character is ignored ("not connected
yet") until a matchmaking server is reachable. The Ladder (Ranked) row needs a ladder sign-in and is not in this script.
