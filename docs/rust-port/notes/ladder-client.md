# Ladder client (port/ladderclient, 2026-12-06)

Goal: the player signs in once, presses Queue in the game, is paired, the game connects to the opponent over Slippi
Direct by itself, the set is played, and the games reach the ladder site. Stock Slippi players keep the site flow
they have today (docs/ladder.md in the site repo). Our client adds automation on top of Slippi's protocols; it is
never a separate ecosystem.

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

- A **LADDER page in the settings overlay** (F1, or hold D-pad Down + Start). Rows: `Sign in` / `Sign out`,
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

**Proposed fallback (not built; needs the owner's OK): direct report.** After each game our client already writes the
`.slp`. It would `POST /ladder/api/games` (bearer token, the finished file, at most a few MB) for the set it is in;
the site runs the same `ingest` as the watcher's `game-end-event`, as a copy from stream `client:<account>`, so the
cross-check, ruleset checks and ratings are unchanged and there is still one ingest code path. Presence for the
no-show rule comes from the queue/status polls. Open point for the owner: a game uploaded by a player is as trusted as
a broadcast (both are the player's machine's word), but the connect-code proof today is the Slippi uid in a
*broadcast*; an uploaded game could only be accepted for a code already proven, or prove it by the Game Start uid
alone.

## 4. Never on the fight thread

- One background thread (`ladder_client`) owns all network: sign-in, refresh, status polls (every 3 s while queued
  or matched, none while idle or signed out), join and leave. The game thread only sends it commands over a channel
  and reads a snapshot with `try_lock` (a busy lock skips the frame's update, it never waits).
- During a match the thread does nothing but keep its last state (no polls), so nothing competes with the fight.
- The browser is opened by a spawned process; the loopback listener runs on the worker thread with a 5 minute limit.

## On-screen strings (for owner approval)

Labels: `LADDER` (page), `Sign in`, `Sign out`, `Queue`, `Leave queue`, `Status`, `Account`.
Values: `Signed out`, `Signing in`, `Idle`, `Searching`, `Matched`, `Cooldown`, `Ruleset`, `Offline`, `Error`,
the opponent's name and code, numbers (`0:42`, `1-0`).
