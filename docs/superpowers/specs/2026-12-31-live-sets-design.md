# Live sets: who is online, what every set is doing, and a picture of each

Draft for the owner's OK, 2026-12-31. Two repos: the game (this one) and the site (`autobracket`).

## Why

People will watch tournament sets closely. The stream director must know every set's players and state, and get its
live game without a person helping. Anyone who hosts our setup must get the same. Most players are on Slippi, so they
get everything; our own game's edge is that it needs no setup.

**Goals**
- Every tournament set can be shown live when either player uses our game or broadcasts from Slippi.
- One list tells the director who plays, the score, the state, and where the picture comes from.
- The site shows how many players are online.
- It works on another person's server.

**Not in this work:** the helper app for Slippi players (next project), chat, viewer accounts, putting anything on Twitch.

**It has failed if:** a set waits or is lost because of the stream; a fight gets lag; a player's address, connect code or
account id reaches viewers; Slippi players get a worse tournament.

## Decided by the owner

- Players cannot opt out of streaming for tournament sets. Ladder sets keep the rules they have.
- Slippi players are served fully; no feature is held back to move them to our game.

## Approaches

| | How | Trade-off |
|---|---|---|
| **A. Through the site (chosen)** | Both kinds of game go into the live channel the site already has | Site carries the traffic (1 to 3 MB a game); reuses tested code |
| B. Director connects to a player's PC | Slippi's own port on the player's machine | Router setup for players, shows their address, no Slippi Launcher players |
| C. Only Slippi broadcasts | Our game would broadcast to Slippi too | Depends on Slippi's service, needs its login, no use to hosts without an account there |

## How it works today

- Our game streams a ladder set's game to `/ladder/api/sets/{set}/games/{n}/live`. A tournament set is refused twice:
  `melee_ladder::live::decide` and the site's `live_push.rs` (`bracket_set`).
- Only the player whose connect code sorts first sends (`pushes`), even if they are on Slippi and cannot.
- A Slippi broadcast of a tournament set is already followed (`relay.rs`), under the ladder's numbering. The bracket
  page looks under the event's own numbering, so its Watch link does not light up.
- The site keeps a game's start and its last 10 seconds. A game must be played from its first frame, so our viewer
  cannot join late.
- The game asks for its queue every 20 s while idle, and not at all in an online fight.
- `director.json` names one set.

## Design

### 1. Tournament sets are live
- The game and the site accept a tournament set's games. The checks stay: signed in, plays this set, set in play.
- **Both** of our games offer to send. The first is taken; the other is told `fed_elsewhere`, keeps its recording of the
  game, and asks again every 10 s. `pushes` goes.
- **Takeover:** when a source has been silent for 10 s in a game that has not ended, another source may take the same
  game. It sends it from the start and replaces what the site held. Viewers get the game again from its first frame.
- The site keeps the **whole current game** in memory (existing cap: 64 MB) and gives it to a viewer who asks with
  `?from=start`. The web page keeps asking for the last 10 s.
- One lookup joins the two numberings: `/v1/live`, `/v1/live/{event}/{set}` and its stats answer for a tournament set
  under its event's own numbers. The bracket page's Watch link then works for both kinds of game.

### 2. Heartbeat and online count
- The game sends `POST /ladder/api/presence` every 20 s, in fights too, with
  `{"at": "menu|queue|select|stage|game|between", "set": 12, "game": 3}`. The body is optional, so older games and the
  web pages keep working. It goes from the existing ladder thread: the game thread never waits. In a fight the answer is
  ignored, so nothing on screen can change.
- No heartbeat for 60 s means gone. It is a display state only: forfeits keep their own rules (`shows.rs`).
- `GET /v1/online` answers `{"online": n}`: signed-in accounts seen in the last 60 s from our game, a queue or set page,
  or a Slippi broadcast, each counted once. Kept in memory, never stored, no names.
- Signed-out players are not counted, so the game sends nothing new about people who have no account.

### 3. The director's list
`GET /overlay/channel/{key}/sets.json[?event=5]`, for the holder of the private channel key only:

```
{"sets": [{"event": 0, "set": 41, "tournament": {"id": 5, "name": "Thursday Weekly #1", "round": "Winners final", "set": 7},
  "players": [{"name": "A", "wins": 1, "at": "stage"}, {"name": "B", "wins": 1, "at": "stage"}],
  "best_of": 3, "game": 3, "state": "picking", "picture": "game|slippi|none", "quiet_secs": 0}]}
```

- `state` is worked out in one place from what the site already knows (the stage picks, the live game, stored results)
  plus the heartbeats: `waiting` (a player is not there), `picking`, `ready`, `playing`, `between`, `dropped`, `review`.
- No connect codes, account ids or addresses.
- `feed.py` reads this list in place of `/v1/live`. The director gives the final rounds more weight, prefers a set with
  a picture, and shows real names, the round and the score.
- **Joining late:** `spectate-follow` asks for the whole game and runs the missed part undrawn, as `melee clip` now does,
  then plays on at normal speed. Estimate for 3 minutes missed: about 15 s. The director cuts to a window only once it has caught up.

### 4. Missing pictures
- When a tournament set is open and neither player has a source, their set page shows how to start a Slippi broadcast,
  with the Spectator ID and a Copy button (the queue page has this box already).
- The organiser's page marks sets with no picture.
- The set is never held up for it. The director shows the other sets.
- Signup says it, once. Proposed wording, for the owner to approve: **"Your sets can be shown live on stream."** The same
  line goes in the privacy page.

### 5. Other people's servers
- The game gets a setting for the server's address. The server itself tells the game its sign-in details
  (`GET /ladder/api/client.json`: issuer, client id, project id), so the address is all a player types.
- Only `https`, only a host name the player typed. Changing it signs the player out; a token is only ever sent to the
  server it came from.
- The director already takes a server address.

## Order

1. Tournament sets live, whole-game viewing, Watch link (both repos).
2. Heartbeat, states and the online count (both repos).
3. The director's list and joining late (site, game, stream box).
4. The set page's prompt, organiser's mark, signup line (site).
5. Server address setting (both repos).

Each step works alone and is tested before the next.

## Tests

- The shared message fixture stays the contract; it gains a takeover and a whole-game viewer.
- Site: refusals, standby, takeover, both numberings, every state, the count, nothing private in any public answer.
- Game: heartbeat in a fight without changing any frame (the gate's recorded matches and rollback runs), late join gives
  the same picture as watching from the start.
- Whole chain on this PC and the stream box, with a local site and no Twitch: two of our games; ours against a Slippi
  broadcast stand-in; a source cut off mid-game; the site restarted mid-game; three sets at once.

## Before it can go live

- **Site:** the GitHub copy lacks the last privacy update. The laptop's copy is needed before anything is put online.
- **Game:** players get this with a new release, and releases wait for the missing update signing key.
- For Thursday Weekly #1 (Jan 7) the site part alone is enough to show sets where a player broadcasts from Slippi.

## Calls made without asking (say if one is wrong)

- Only signed-in players are counted online.
- The number is hidden while it is under 5, so a quiet hour does not look empty (a server setting).
- A set with no picture still goes ahead.
- Watching on the site stays open to everyone and has no added delay; the stream runs about 16 s behind.
