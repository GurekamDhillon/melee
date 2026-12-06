# slpconform fixtures

No replay is committed here: replays name players and come from the disc. Fixtures are recorded locally and kept in
`E:\Projects\Melee Workspace\_build\replays\xclient\<writer>\` (never committed), then checked with
`melee slpconform --iso <disc> <files>`. Checks are by numbers only (rules, frame counts); nobody views their frames.

| writer | how | headless |
|---|---|---|
| our build | `ours_ours.sh OUTDIR 3` records both players' `.slp` and the host's broadcast | yes |
| Melee Unlocked (Source Port) | `ours_hero.sh` with `--record-native --replay-dir` on his side | yes in his flags; not runnable by agents yet (gdws runs only the lane's exe) |
| Slippi Dolphin | the owner records 3 short games (below) | no |
| existing 3.x test tier | `_build/replays/recorded-2026-11-28/` (Dolphin oracle recordings, tier 1) | read in place, no copies |

## Slippi Dolphin: 3 short games (owner)

Slippi Dolphin cannot be driven headlessly, so these three are recorded by hand once per Slippi release:

1. In the Slippi Launcher, Settings > Replays: note the replay folder. Make sure "Save replays" is on.
2. Open Slippi Dolphin with vanilla Melee 1.02 and start **VS. Mode** (offline) with two controllers, or one player
   and one CPU at level 1 (both recorded the same way; two humans is best).
3. Record three games, each under a minute, each ended a different way:
   - **game 1, Battlefield:** play until one player loses all stocks (set stocks to 1 to keep it short): GAME!;
   - **game 2, Final Destination:** set the timer to 1 minute and let it run out: TIME!;
   - **game 3, Yoshi's Story:** quit with L+R+A+Start: no contest.
4. Copy the three new `.slp` files to `E:\Projects\Melee Workspace\_build\replays\xclient\dolphin\` as
   `dolphin-game.slp`, `dolphin-time.slp`, `dolphin-lras.slp`, and tell the agent the Slippi Dolphin version
   (Help > About).
5. Optional, for the broadcast rule: tell the agent before game 1. While you play it, the agent runs
   `melee slp-spectate --connect 127.0.0.1:51441 --capture dolphin.jsonl --out dolphin-live.slp`, which reads the
   spectator feed Slippi Dolphin serves on that port by default. Nothing else changes for you.

The agent then runs `melee slpconform --iso <disc> --stream dolphin.jsonl dolphin-*.slp` and records the results.
Offline games are not network games, so the connect-code rule reports N/A for them; an online Direct game between the
owner's two Slippi accounts is not needed (real network and login stay out of these tests).
