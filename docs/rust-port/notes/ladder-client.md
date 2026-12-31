# Ladder client (port/ladderclient, 2026-12-06)

Goal: the player signs in once, presses Queue in the game, is paired, the game connects to the opponent over Slippi
Direct by itself, the set is played, and the games reach the ladder site. Stock Slippi players keep the site flow
they have today (docs/ladder.md in the site repo). Our client adds automation on top of Slippi's protocols; it is
never a separate ecosystem.

## 0. The `melee_ladder` crate (port/melee-ladder-crate, Dec 11)

The engine-free ladder code is its own crate, `rust/melee_ladder`, shared with the melee.rs plugin for Melee Unlocked
(github.com/GurekamDhillon/melee-rs-mu, by git): `api` (was `ladder_api.rs`), `auth` (was `ladder_auth.rs`),
`procedure` (was `ladder_proc.rs`), `stage` (was `ladder_stage.rs`, the ladder's stage rule), `queue` and `upload` (the queue states, the upload job, its spool, the retry
rules and the signed headers, from `ladder_client.rs`), `live` (the engine-free half of `ladder_live.rs`: who pushes, `GameLog`'s ingest messages, the push URL, the
`connect_request` / `connect_reply` messages, the refusals; the frame taps and the WebSocket sender stay in
`ladder_live.rs`, since `melee_net::slippi_mm::Ws` is not engine-free), and a small blocking `client` for a worker thread. Its helpers
`json`, `inlimits`, `https` and `home` are copies of `melee_net::slippi_mm::Json`, `melee_core::inlimits`,
`melee_net::https` and `data_home`'s folder (no engine crate may be a dependency); `ladder_api::tests::
melee_ladder_copies_agree` fails when a copy drifts from its original. The game keeps the old module paths as
re-exports (`ladder_api.rs`, `ladder_auth.rs`, `ladder_proc.rs`, `ladder_stage.rs`) plus what is engine-side: the link paths, the
settings.cfg lookup (`ladder_auth::configured`), the select's procedure cell and notes, and the whole ladder thread,
view, faults, set tally and UI in `ladder_client.rs`. Feature `real-net` (rustls + ring + webpki roots, as
melee_net's) is TLS; the game's `real-net` turns it on. For other callers (Dec 12): `api::user_agent(suffix)` / `call_raw_as` / `upload_as` / `auth::refresh_as` /
`Pending::finish_as` tag the User-Agent (`melee-ladder/1 (<suffix>)`; the game's stays `melee-ladder/1`, the melee://
GET's `melee-links/1`); `Client::set_user_agent_suffix`, `Client::pick` (a ladder set's stage pick) and
`Client::set_spool_dir` (a spool apart from the game's). The Client's calls (`api::call_status_as`) read a 4xx whose body is not JSON (a proxy's HTML page) as
that status with no body; the game's `call` / `call_raw` keep it an error, as before. The crate's manifest does not inherit workspace fields, so a
stable cargo can build it as a git dependency.

## 1. Sign-in from the client

**Chosen: OAuth 2.0 authorization code + PKCE (S256) with a loopback redirect** (RFC 8252 section 7.3), against the
site's Zitadel, as a Zitadel *native* app (no client secret).

- The game opens the system browser once on `<issuer>/oauth/v2/authorize` with `redirect_uri
  http://127.0.0.1:<port>/callback`, a random `state` and a PKCE challenge. A one-shot listener on 127.0.0.1 (never
  another address) takes the redirect, checks `state`, answers a bare page, and closes. The code is exchanged at
  `<issuer>/oauth/v2/token` with the verifier.
- Port: 47311 first (the one to register in Zitadel), an OS-chosen port if it is taken (Zitadel accepts any loopback
  port for a native app in dev mode; else the fixed one is the only one that works).
- Scopes: `openid profile offline_access` plus the project audience scope
  `urn:zitadel:iam:org:project:id:<project_id>:aud`. `offline_access` gives a refresh token, so the browser opens
  once; later the game refreshes on its own.
- What the site gets: `Authorization: Bearer <JWT>`. The access token when the app issues JWT access tokens (the
  recommended app setting), else the ID token. The site checks either the same way: signature against the issuer's
  JWKS, `iss`, `aud` containing the native app's client id, `exp`, `sub`. Same `sub` as the web sign-in, so the same
  account, Discord binding and connect-code link.
- Stored in the user's config dir (`%APPDATA%\melee-rs\ladder-account.json`, `$XDG_CONFIG_HOME/melee-rs/...`,
  `~/Library/Application Support/melee-rs/...`; `MELEE_LADDER_ACCOUNT` moves it for tests), mode 0600 on Unix,
  written atomically. Tokens are never logged, never on screen, never in an error string. Sign out deletes the file.
- The site accepts the bearer token on the ladder API only (`/ladder/api/me`, `link`, `queue`): a separate extractor
  (`LadderUser`: the cookie session, else a bearer token), so a bearer token never reaches `/account/` or `/admin/`.
  No CSRF check for bearer requests (no ambient credential), and no proxy-header trust (the token proves itself).

Rejected:
- *Device code flow*: the player would read a code off the game screen and type it into a browser: more steps, and
  it needs the device grant turned on in Zitadel. Kept as the fallback if loopback is blocked on some machine.
- *Custom URI scheme redirect* (`melee://`): our link handler is opt-in and a scheme can be claimed by another app;
  loopback needs no registration on the player's machine.
- *Embedded web view*: RFC 8252 forbids it for native apps (the app could read the password).
- *Reusing oauth2-proxy's cookie*: a browser cookie, not something a native client may hold.
- *Our own API keys pasted from the site*: a manual step, and one more secret to manage.

## 2. Queue in the game

- A **Ladder page in Game Settings** (Options, or F1, or hold D-pad Down + Start). Rows: `Sign in` / `Sign out`,
  `Queue` / `Leave queue`, and a status row whose value shows `Searching`, `Matched`, the opponent's name and code,
  the set's score, `Cooldown`. The overlay is the in-game menu every scene already has; the Slippi online submenu's
  rows come from Slippi's menu files and are not ours to add to.
- A **status strip** on menu scenes (never in a match) while queued or matched: `Searching 0:42`,
  `<opponent> <code> 1-0`.
- **Auto-connect.** On `matched`, in the menus, with the online menus on: the game picks Direct with the opponent's
  code, exactly as if the player had typed it on the code screen (`slippi_online::set_direct_code` + `repick`), and
  opens the online select. Start with a fighter chosen searches, as in Slippi; there is no code to type. The opponent
  is either stock Slippi (they type our code, which the site shows them) or our client (it auto-picks too). The set's
  next games come back on the same link (the existing Direct rematch path).
- **Ruleset.** The site's `matched` answer now carries `ruleset {best_of, stocks, timer_secs, legal_stages}`. Slippi
  Direct plays 4 stocks and 8 minutes; if the site asks for anything else the game does not auto-connect and shows
  `Ruleset`. The loser's stage pick on the online stage select is limited to the ladder's legal stages (intersected
  with Slippi's online set) while a ladder set is on. Best of 3 is counted by the site.

Rejected: a new Slippi online row (needs Slippi's menu files edited); a separate ladder scene (a lot of menu code for
three rows); polling from the menu code (would block a frame).

## 2b. The ladder is Slippi's Ranked row (Dec 6, supersedes the Queue row above)

The owner moved the queue into Slippi's own Online menu. The Ladder page of Game Settings keeps account things only: `Sign in` /
`Sign out` and a `Status` row (no Queue row any more).

Dec 12 (connected moments): a third row, `Save my replays` (toggle, default On, settings.cfg `save_my_replays`), with
the owner-approved line "Saved replays improve rankings and highlights. Names and connect codes are removed first." A
change while signed in sends `POST /ladder/api/me/save-replays {"save_replays":bool}` (`Cmd::SaveReplays`); signed out
nothing is sent and the account keeps its own value.

- **The row.** Slippi's Ranked row is our ladder (`melee_modes/src/tu/slippi_online.rs`). Its plate shows a label of
  ours in place of the one in Slippi's MnMaAll art (`menu_rows.rs`, `labels`): `Ladder`, painted at run time in the
  letters of the disc's text font. Slippi's art is untouched and no art is committed. Builds without the ladder keep
  the greyed, locked Ranked row. Nothing calls Slippi's ranked matchmaking: `take_pick` refuses Ranked, and picking it
  goes to `ladder_ranked.rs` only.
- **Picking it.** Signed out: the browser sign-in, then the queue (`Cmd::SignInJoin`). Signed in: the ladder's select
  (Slippi's CSS in Ranked mode, our panel text). Start with a fighter chosen joins the queue, Z leaves. A ready bracket
  set (or any pending pairing) opens the select straight away.
- **Search and found.** The CSS panel shows `Searching for opponent 0:42` (Slippi's wording), then on a pairing
  menu sound 1, `Found:` with the opponent's name and code in the nametag line, `Connecting to <name>`, and after
  1.5 s the existing auto-connect over Slippi Direct with the set's legal stages.
- **The set.** The local tally (`record_game`, seeded from the site's score) shows the score next to the header
  (`1-0`) on the Direct select between games; when a side has a majority the set ends (`set_goes_on` false): results,
  then the online menu on the Ladder row.
- **Queued while playing.** The queue keeps going in Unranked and Direct; the client polls with `busy=1` while
  linked or in an online fight, and never reads the network during an online fight. The site's ready check (site
  commit 959084e): a new pairing is `pending` with a 3 minute deadline (`[ladder] ready_secs`, default 180); both
  players see `waiting` with `seen` flags; a status poll without `busy` marks the player seen; at the deadline the set
  is deleted and both are re-queued at their old place (the unseen one flagged `away` so the pair is not remade at
  once). The client shows `Waiting on <name> 2:42` on the ladder select and `Matched <name> <code> 2:42` on the strip;
  a dropped pairing shows `Opponent left` and searches again.
- **Practice.** In an offline fight (training, CPU) a pairing shows `Matched <name> <code> 0:09` on the strip; the
  fight is left at the next lost stock or after 10 s, for the main menu (the overlay's own route), then the ladder
  select opens with the found moment.
- **Test hook** (non-real-net only): `MELEE_LADDER_TEST_VIEW` adds `queue=waiting:<name>:<code>:<secs>:me|opp` and
  `after=<secs>:<queue spec>`; `MELEE_LADDER_TEST_SCORE=1-0` seeds the tally.

## 2c. The ladder flow (ladder-flow-proposal, owner Dec 6 night; supersedes "Picking it" and "The set" above)

- **The gate** (`slippi_online.rs` `gate_*`, host `ladder_ranked.rs` `gate_step`). The Ladder row hides the online
  menu's rows and draws a panel in their place (`Ladder`, then `Sign in on your browser` `2:59` `B Cancel`, or
  `Checking account`, then `Signed in as <name>`). `Cmd::Gate` on the ladder thread: signed out, the browser sign-in
  (3:00, `SIGN_IN_WITHIN`), then the account check (`/me`; a missing code is linked from the Slippi login; cooldown,
  a ruleset Direct cannot play, membership); signed in, the check only (10 s cap in the game, N01). Ok: menu sound 1,
  `Signed in as`, the select. A set ready: straight into the found moment. A fault: the online menu rebuilt on the
  Ladder row with Melee's error sound and the fault's reason in the row's description bar (`mnmain.rs` `line_sis`).
  B: A01 and the browser wait ends (`Cmd::CancelSignIn`); A again on that page's Sign in while signing in does the same.
- **Faults** (`ladder_client.rs` `faults!`, A01-T01 as proposed): the code goes to that page's Status (`Idle  A08`) and the
  log, the reason to the screens and the strip. A refusal of Start on the select shows Slippi's error panel with the
  reason; Z clears it.
- **One select for the set.** The select does not queue on entry: Start queues, B leaves the search, Z leaves. The
  header is `Ladder` (or the event's name) through the set; the Direct select's code line is hidden, `Searching for`
  reads `Connecting to <name>`. A ladder set's games are each on a random legal stage, picked by the side that would
  pick the stage at lock-in (`Press START to lock in`); a bracket set keeps its stage select. The set's connect gives
  up after 60 s (C01); while the site still holds the set (matched, not over) the select dials the same code again after
  5 s, then 10, 20 and every 30 s, a search that fails before its 60 s waiting its step too
  (`ladder_ranked::redial_step`; Dec 8 staging: the opponent was not searching yet at boot and the select sat on `Could
  not connect` until a restart). Z on the panel dials at once; nothing dials while Z is held or `Forfeit set?` is up,
  and a re-dial never locks in by itself.
- **Leaving a set.** B never leaves a set's select (Melee's error sound). Hold Z (2 s) asks `Forfeit set?` with
  `A Forfeit  B Back`; A forfeits (`POST /ladder/api/sets/{id}/forfeit`, G05; its HTTP status logged) and the select
  says `Waiting for the site` until the site's word, then the set-over screen (Dec 8: never a forfeit the site does not
  have). The forfeit goes again every 10 s; no word in 60 s: the online menu, no set-over screen.
- **A drop between games** (`play_net` `note_drop`, `ladder_set_over`): the set's select comes back with the reason
  (`Opponent left`, `Connection lost`, `Desync, replaying game`) and `Reconnecting to <name> 1:59`, dialling the same
  code again until linked (`POST .../back` ends the site's wait) or 2:00 (the site's `rejoin.until` when it has one)
  pass. Then the client sends the forfeit claim (`Cmd::Claim`: the set's kept games go up at once, the `left` game
  arming the site's own wait, then `GET /ladder/api/sets/{id}` with its HTTP status logged; again every 15 s), says
  `Waiting for the site` and keeps dialling; the set-over screen (G04) comes only when the site says the set is over
  (its `forfeit: did not come back` by the side that dropped). Two drops still forfeit at once (site). A set whose
  set-over screen came is never connected or dialled again until the site lets its id go (Dec 8).
- **The set-over screen** (S15, on the ladder's select panel rather than over the results background): `Won 2-1` /
  `Lost 1-2`, the site's word (`Counted`, `Pending`, `Under review`, `Not counted`; `GET /ladder/api/sets/{id}` after
  the queued uploads), a note (`Set forfeited`, `You left the set`, `Result saved, sending later`, `Result
  refused`). A or 4 s after the site's word (10 s at most): the online menu on the Ladder row.
- **The last game** (Dec 8, replacing Dec 7's): the link is kept after every game until the SITE says the set is
  over (`set_decided`); a local projection (`projected_over`, the site's score plus the game just played) never ends
  the set or drops its link (Dec 8, set 4: the alt projected 0-2 over a game the site excluded and dropped the link
  the owner was locked in on). The site's answer about a game ends its projection. When the site says over, the
  select leaves for the set-over screen. The set-over screen's G07 path (still pending after 15 s: back to the set's
  select, dialling the same code; not back together in 2:00: the online menu) stays for a link already gone; it now
  comes before any set-over screen (`Waiting for the site`), never after one.
- **Test hook** additions (non-real-net): `MELEE_LADDER_TEST_OVER=1` (the set-over screen at the set's connect), `gate=ok|set|<code>[:<secs>]`, `joinerr=<code>`,
  `verdict=<state>:<me>-<opp>:<1|0>[:forfeit]`, `err=<code>`; `MELEE_LADDER_TEST_REJOIN=1` starts the between-games
  wait at the set's connect; `MELEE_GATE_PLACE=x,y,font,step` moves the gate's text.

## 3. Games reach the site

**Slippi's own path does not work for an automatic client.** A broadcast is a WebSocket to Slippi's broadcast server
signed with the *player's* Slippi (Firebase) ID token (Launcher `broadcast_manager.ts`: `authorization: Bearer
<authToken>` from the Launcher's Firebase sign-in). Our client has no such token: Slippi Dolphin and our game hold only
the netplay login file (uid, play key), which that server does not take. Getting one would mean a Slippi email and
password typed into our game (and Slippi accounts made with Google sign-in cannot do even that), or reading the
Launcher's stored session, which we will not do. So an in-client broadcast would need a second sign-in to Slippi and
would still miss many players.

What works today with no new code: our game serves Slippi Dolphin's spectator feed on 51441, so a player who keeps
the Slippi Launcher broadcasting to the ladder's Spectator ID is ingested as now; and when the opponent is stock Slippi
and broadcasting, the set counts from their stream (the one-sided rule). Two of our clients with no Launcher produce no
stream: their set goes void as a no-show.

**Built (owner's OK, Dec 6): the direct report.** Site side: `ladder/upload.rs` in the site repo; client side:
`ladder_auth.rs` (`InstallKey`), `ladder_client.rs` (`game_over`, `upload`), `slp_export.rs` (`take_ladder_match`),
`play_net.rs` (the call at a Slippi online game's end).

- **Per-install key.** At the first sign-in the client makes an Ed25519 key (ring), keeps the private half in
  `ladder-key.json` beside the account file (0600, atomic, never logged) and registers the public half:
  `POST /ladder/api/keys` (bearer). `GET /ladder/api/keys` lists an account's keys, `DELETE /ladder/api/keys/{id}`
  revokes one; Sign out revokes this install's key and deletes it. No UI for the list yet.
- **Signed upload.** After each game of the set the game connected for, `POST /ladder/api/games` with the `.slp` as
  the body and `X-Ladder-Key / Set / Game / Time / Nonce / Opponent-Uid / Opponent-Code / End / Signature`. The
  signature covers `melee-rs ladder upload v1`, sha256(.slp), set, game number, time, nonce, the opponent's uid and
  code as Slippi's matchmaking gave them (`MELEE_SLIPPI_IDS`), and `End` (`game`, `left`: the opponent
  disconnected, `desync`). The site refuses, each with a `code`: `unsigned`, `unknown_key`, `revoked_key`,
  `bad_signature`, `stale_time` (over `upload_skew_secs`, 300), `nonce_reused`, `not_in_set`, `bad_replay`,
  `wrong_game`, `opponent_mismatch` (the signed opponent is not the replay's), `uid_mismatch` (a replay uid is not
  the proven uid of that code), `too_large`, `bad_end`, `bad_game_no`.
- **Slow routes and the spool** (Dec 8: ~100 KB/s from some homes to the VPS). An upload runs on its own thread, one
  at a time, with a 10 s connect, a 30 s stall and a ceiling of 30 s + size at 16 KB/s (`ladder_api::UPLOAD`); it
  stops for a fight and goes again after it. Each logs its size, time and status. A failed try is kept (memory and
  `ladder-spool`) and comes due again after 10 s, 30 s, 60 s, then every 2 minutes, also after a restart; a job is
  dropped only on a 2xx or a 4xx refusal (logged with its body).
- **Both players must agree.** A game counts at once only with a copy from each side: two uploads (same Game Start
  identity, result, stage, stocks and, when both carry one, the same per-frame trace), an upload and the opponent's
  broadcast, or two broadcasts as before. Copies that disagree put the game and set in the existing disputed path.
- **Lone upload** (the stock-Slippi opponent did not broadcast): the opponent gets `Confirm` / `Dispute` on the set
  page (`POST /ladder/api/sets/{set}/games/{game}/confirm|dispute`); confirm counts it, dispute sends it to the
  organisers, no answer within `lone_upload_secs` (24 h) counts it.
- **Uid proof.** An upload counts only for a code whose proven uid is the replay's uid for the uploader's port. With
  no proven uid the upload is **held** (kept, not counted, not refused) until the uid is vouched for: by the
  opponent's signed upload in the same set (another account and key) naming that uid, or by the opponent's broadcast
  of the same game. When the set ends counted, the vouched uid becomes the code's proven uid; held games of a set
  still on are released then and follow the rules above.
- **Disconnects follow Slippi.** `left`: the player who left loses that game; `desync`: never counted (replay it);
  both sides reporting `left` for one game: a broken link, replayed; two disconnects by one player in a set forfeit
  the set (`forfeit: two disconnects`).
- **Re-simulation.** Disagreements, disputes and `verify_sample_pct` (10 %) of the other uploads go to the site's
  verifier (`AppState::resim`); a divergence, early end or crash marks the game disputed. With the verifier off the
  answer is `skipped` and nothing changes (staging today: `verifier=off`).

What still works with no client upload: a player who keeps the Slippi Launcher broadcasting to the ladder's
Spectator ID is ingested as before, and our game serves Slippi Dolphin's spectator feed on 51441.

## 3b. Bracket sets (site `ladder/bracket.rs`)

- A signed-in player's ready bracket set comes back from `GET /ladder/api/queue` as `matched`, with
  `event {id, name, set, direct}` and the event's ruleset. The client treats it as a ladder pairing: the same
  auto-connect (Slippi Direct with the opponent's code, the stage pick limited to the event's legal stages), the
  same signed uploads to the set id the site gave, the same spool. An event Slippi Direct cannot play (not
  4 stocks / 8:00) shows `Ruleset` and does not connect.
- The status line leads with the event's name: `Weekly 12 Zest ZEST#2 1-0`. The queue row is `Connect`.
- The site refuses the ladder queue while a bracket set is in play (`in_set`, or `in_bracket` when a code is
  missing); both read `In set`.
- Signed in and idle, the thread polls every 20 s so a bracket set that becomes ready shows without a Queue press.
- Check-in stays on the website.

## 3b'. An agent pilots one side of a real bracket set (owner, Dec 7)

An agent run (`MELEE_PAD_SCRIPT`, `MELEE_WINDOW_HIDDEN=1`) never uses the real Slippi login
(`YOUGAME_SLIPPI_USER_JSON`). The one exception, for a bracket test on the staging site in which the agent pilots the
owner's alt account against the owner:

    MELEE_AGENT_SLIPPI_DIRECT=<OWNER#123>      # the one opponent code (the owner's main account)
    YOUGAME_SLIPPI_USER_JSON=<alt's user.json>  # the alt's Slippi login
    MELEE_LADDER_ISSUER / MELEE_LADDER_ACCOUNT  # the staging site and the alt's ladder-account.json
    (no MELEE_SLIPPI_MM_URL)

It is in force only in a `real-net` build, with a valid connect code and no `MELEE_SLIPPI_MM_URL`
(`agent_direct.rs`). Then the grant is used for Slippi Direct to that code and nothing else: Unranked, Ranked, Teams,
Party and a Direct to any other code are refused (logged `online menu: agent real Slippi: ... refused`, back to the
menu). The startup log says `melee: agent real Slippi: Direct to <CODE> only` (or why the variable is ignored); each
allowed connect logs `browser: agent real Slippi: connecting Direct to <CODE>`. The check is at the online menu's pick
(browser.rs `slippi_online_pick`), which the set's auto-connect reaches (ladder_ranked.rs `set_direct_code` +
`repick(MODE_DIRECT)`), and again at every search of the online select (slippi_css_host `run_one`: Start again, a
relaunched process's inherited search) and at the launcher's `--lobby-direct` (launcher_compat; never with
`MELEE_LAUNCHER_TEST`). The variable set at all marks the run as an agent run, so the match and menu
processes the game relaunches (which drop the pad script) stay held to it. The `slippi-netplay` /
`play --slippi-mm-real` CLI (owner-run real-net test scripts) is not gated.

The other side's web moves (character, strikes, bans) for an agent-driven side:
`tools/rust-port/slippi/bracket_web_moves.py --site https://bracket.gsd.sh 0 <set> <alt ladder-account.json> <fighter>
- 0` (`-`: the owner moves his own side; the bearer is the file's `access_token`, never printed).

## 3c. Bracket procedure (port/strikes, Dec 7; scratch/bracket-strikes-plan.md G1-G10)

A bracket set's stage striking, bans, picks and fighter declarations, as the site runs them (site repo
`docs/set-procedure.md`, JSON frozen Dec 7). The site decides every step, the coin and every timeout; the game shows
the step and sends the player's move.

- **Who shows it** (`ladder_ranked::proc_front`): the queue's `matched` carries `procedure {preset, version}` for a
  bracket set that has one. *Guided* (in the game) only when the site's `front` is `game` (both clients sent
  `X-Procedure-Steps: character,strike,ban,pick`) and the Direct peer's hello (0xDE) announced `FEAT_STRIKES |
  FEAT_DECLARE`; *fallback* (the set page) otherwise: a stock Slippi peer (no hello 1 s after the link is up), or a step
  this build cannot draw. Until the hello and the first state are in, nothing locks in (*pending*).
- **The client** (`ladder_proc.rs`, `ladder_client.rs`): a `ladder-proc` thread long-polls
  `GET /ladder/api/sets/{id}/procedure?rev=N&wait=10` while the set is matched and no online fight runs; at
  `ready` / `playing` it checks every 3 s without waiting, so no poll is open when the match starts; an answer that
  lands in a fight is dropped. Moves and Keep go on the command thread; a 409 replaces the state (P01 in the log).
  Every request is presence for the site, so a player's two missed turns are cleared by its own client's next poll.
- **The select** (`tu/slippi_proc.rs`, `PROC` host cell): Start declares the door's fighter on this player's character
  step (game 1 blind, both; later games the winner, then the loser, who sees the winner's fighter); Start off its turn
  is refused. A strike / ban / pick step sends both players to the stage select. At `ready` the select locks in by
  itself with the declared fighter and colour (a timed-out game-1 declaration: the fighter at the door), Slippi's
  chooser with the site's chosen stage, the other side with none. The select of a game just played waits for the
  site's next state (it never locks in on the last game's `ready`). Keyed on the GAME NUMBER, never the revision (Dec
  8, set 4: the site bumped game 1's `ready` to rev 11 before it counted game 1, and both sides locked that in as game
  2): after a game with a winner, every state of that game number is *pending* until the site's game number moves on;
  a game with no winner (desync, drop) is replayed on the same number and locks in again. A link that drops on the
  set's select (the opponent disconnected) starts the between-games wait and dials again (G01); Z clears the error
  panel and the lock-in with it, and hold Z still asks `Forfeit set?`.
- **The strike screen** (`mnstagesel.rs`, only when the stage select opened for the procedure): A on an open stage at
  this player's step asks the site; anything else (Random included) is refused; B does nothing; stages out of the
  pool, struck or banned are hidden; a strip shows the game, the score, whose turn with the clock, the coin, and each
  closed stage with who closed it. It goes back to the select with no pick when the stage steps are over.
- **Fallback**: the select shows `Continue on melee.rs` and the set's link, and waits for `ready`; then Slippi's chooser
  locks in with the site's stage by itself. The other side holds its lock-in until the chooser's selections came; a
  stage other than the set's asks first (B8: `<name> picked <stage>.` / `Set stage: <stage>` / `A Play it anyway`),
  and A sends a Keep for that game once the site offers it.
- **Notes** (2 s): `Time's up: random strike/ban/pick`, `Changed by organiser`, `Paused by organiser`; and
  `Waiting for <name> m:ss` while the set waits for the other player.
- **Not built: G9**, the non-chooser's live mirror of the chooser's hover (`FEAT_HOVER_MIRROR` stays unannounced). The
  site's marks after each move are what the other player sees.
- **Tests**: unit tests in `ladder_proc.rs`, `slippi_proc.rs`, `ladder_ranked.rs` (front, cues); end to end
  `tools/rust-port/slippi/menu_bracket_procedure.sh` (guided, one missed turn, two missed turns, fallback) against the
  site repo's `ladder_game_demo` (its `/demo-game/token` signs in the second client). Test pads follow the procedure
  with `untilp <cue mask>` and `seekopen` lines (`melee_platform/src/script.rs`). `MELEE_NP_TEST_FEATURES=0` makes one
  side a build without the bracket flow; `MELEE_SLIPPI_TEST_STOCKS` is accepted as the event's stocks in test builds.

## 3d. Bracket strikes test fixes (Dec 7, port/testfixes)

- **A reused set id connects.** The ladder thread offers each set once (`Worker.offered`). A set that leaves `matched`
  (to idle, queued, cooldown or another set; `set_left_matched`) is now forgotten, so the same id matched again later
  is a new set and is offered (Dec 7: after a site reset set 3 came back against PeaceAlt; the old set 3's mark kept
  the client from ever starting its Direct connect). The same id with another opponent code is a new set too; a
  `waiting` for the same set is not an end. The site's verdict that a set is over (`GET /sets/{id}` state not
  active/pending, `state_is_over`) also forgets it, for a reused id seen with no gap. A set being played here
  (`IN_SET`) is never offered again until the site said it is over (a one-poll gap mid-set makes no second connect),
  and an ended set's untaken connect is withdrawn. A set offered anew also clears the left-set strip mark for its id.
  Unit test `a_reused_set_id_is_offered_again`.
- **Game 2's fighter.** A set's later games open the select with the door on this player's fighter and colour of the
  game before (slippi-online.md 19.9); declaring it is still a Start, nothing locks in by itself.
- **Alt-Tab never opens the overlay.** A pad that just (re)connected (every port reads "no controller" while the GC
  adapter is suspended in the background) gives the settings overlay no presses for 30 ticks
  (`settings_overlay::RECONNECT_SETTLE`): the first reports after "resumed (window focused) - reclaiming" opened it as a
  D-pad Down + Start. Unit test `a_reconnected_pad_never_opens_the_overlay`.

## 4. Never on the fight thread

- One background thread (`ladder_client`) owns all network: sign-in, refresh, status polls (every 3 s while queued,
  5 s while matched, 20 s while signed in and idle, none while signed out), join and leave. The game thread only sends it commands over a channel

  and reads a snapshot with `try_lock` (a busy lock skips the frame's update, it never waits).
- During a match the thread does nothing but keep its last state (no polls), so nothing competes with the fight.
  Two small threads do send then: `ladder-live` (the game's bytes, `ladder_live.rs`) and `ladder-beat` (one short POST
  every 20 s and at a change of state: the site's count of players online and the stream's list; its answer is unused).
- The browser is opened by a spawned process; the loopback listener runs on the worker thread with a 3 minute limit.

## On-screen strings (for owner approval)

Approved (Dec 6): labels `LADDER` (page), `Sign in`, `Sign out`, `Queue`, `Leave queue`, `Status`, `Account`;
values `Signed out`, `Signing in`, `Idle`, `Searching`, `Matched`, `Cooldown`, `Ruleset`, `Offline`, `Error`, the
opponent's name and code, numbers (`0:42`, `1-0`).

New with 2b, waiting for approval: the row label `Ladder` (mixed case like the other rows; `LADDER` was approved),
`Waiting on <name>`, `Found:`, `Opponent left`, the strip's `Matched <name> <code> m:ss`, the site queue page's
`Waiting`. Reused from Slippi: `Ranked Mode`, `Searching for opponent`, `Connecting to`, `Press Z to cancel`.

Waiting for approval: the queue row's `Connect` (matched), the refusal values `Members only`, `No code`, `In set`,
`Code in use`; the sign-in browser page's `Signed in` / `Sign-in failed`; the site's set page `Confirm`, `Dispute`,
`Held`.

New with 2c, waiting for approval: see the ladflow report (gate, faults, set-over, forfeit, reconnect strings) and
the sign-in page's `Return to the game`.
