# melee:// links (standard v1)

A `melee://` link opens something in the game: a replay at a moment, a ladder set, a recap, a player to spectate. The
owner confirmed the scheme `melee://`. Code: the `melee_links` crate (parser, validator, single-instance IPC, OS
registration), `rust/melee/src/links.rs` (CLI, replay search, download, listener) and
`rust/melee/src/link_host.rs` (the in-game half: queue, confirmation, actions).

## The standard

```text
melee://v1/<verb>[/<path>][?<params>]
```

- Verb and parameter names are lowercase. Values are percent-encoded UTF-8, decoded once (`%2541` is `%41`, never `A`).
- The whole link is at most 2048 bytes; each value or path segment at most 256 bytes after decoding.
- Raw characters are the RFC 3986 URI set only (no space, control, non-ASCII, `"`, `<`, `\`, ...); a `#` fragment is
  refused (a connect code writes its `#` as `-`). The scheme is case-insensitive (`MELEE://`), the version is exactly `v1`.
- Decoded values must be valid UTF-8 (no overlong forms, surrogates or truncated sequences) with no control
  character (`%00` included). Path segments may not be empty, `.` or `..`; one trailing `/` is allowed (browsers add it).
- An unknown version or verb is "unsupported link": no action. Unknown parameters are ignored; a known parameter given
  twice is refused. Vendor extensions go under `x-<vendor>/` (this build knows none: unsupported).
- Every link parses into a typed enum (`melee_links::Link`) whose fields are validated and capped; anything that fails
  validation is unsupported. Only that typed value is acted on.

### Ids

| id | form | notes |
|---|---|---|
| connect code | `code=ABCD-123` | tag 1-4 letters/digits starting with a letter (taken uppercase), `-`, 1-4 digits. Never a uid; `%23` is refused |
| replay | `sha256=<64 hex>` | SHA-256 of the `.slp` bytes (an `.slpz` is hashed as the `.slp` it holds) |
| Slippi game | `session=<match id>&game=<n>[&tb=<n>]` | Slippi's match id (`[A-Za-z0-9._:-]`, 1-128, no `..`), game 1-9999, tiebreak 0-9999 (default 0); Game Start 3.14.0+ |
| set | `startgg:<id>`, `parry:<id>`, `challonge:<id>`, `mrs:<id>` | id `[A-Za-z0-9_-]`, 1-64 |
| recap | `<share_id>` | `[A-Za-z0-9_-]`, 1-64 |
| time | `start=<frame>&end=<frame>` or `t=1m23s` | Slippi frame numbers (0 = the first frame after GO), at most 24 h; `t=` is seconds (`t=83`) or `[Nh][Nm][Ns]` in that order, x60; `start` and `t` together are refused; `end` must be after `start` |

### Verbs

| link | class | what it does now |
|---|---|---|
| `replay?sha256=H[&start&end]` | View | finds the file in the replay folders, plays it seeked to `start` and paused at `end` (`--replay-seek mS --replay-end E`) |
| `replay?session=&game=&tb=[...]` | View | the same, found by the Slippi match id |
| `replay?url=https://...[&sha256=H][...]` | Download | melee.rs (and subdomains, default port) is trusted; any other host asks first. Fetches over HTTPS (no redirects, 32 MB cap, must be a Slippi replay), a hash mismatch aborts and saves nothing; saved as `<replay folder>/links/<sha256>.slp`, then played. Needs a `real-net` build (TLS); without it nothing is resolved or contacted |
| `ladder/set/mrs:<id>` | Network | confirmation, then `GET https://melee.rs/ladder/api/sets/<id>` and the set's screen (see "Ladder screens"; the endpoint name is a guess) |
| `recap/<share_id>` | View | `GET https://melee.rs/ladder/api/recaps/<share_id>` and the recap's screen (see "Ladder screens") |
| `spectate?code=ABCD-123` | Network | **still a stub**: confirmation, then `TODO spectate ...` and "not available in this build yet". Spectating (`melee spectate TARGET`, slippi_spectate.rs) needs an address; there is no connect code -> address lookup (Slippi's or the ladder's) in the game to call |

The download URL is `https://host[:port]/path` only: no user info, no query, no fragment (a signed URL is a secret), a
DNS name with a dot (no IP literal, no `localhost`), no `.`/`..` path segment. The fetch refuses a name that resolves
to a loopback, private or link-local address.

## Safety

- View links act immediately. Network and Download links show an in-game confirmation naming who and what
  ("Spectate ABCD#123 online", "Download a replay from example.com (sha256 ...)"). A / Enter = yes, B / Escape = no,
  no answer in 30 s = no. While it is open the game gets neutral pads; a button held when it opened answers nothing.
  It is a minimal modal of its own (a box and lines on the MODAL layer, as the online wait screen): the game had no
  generic confirmation dialog.
- No file paths in links, ever (a replay is named by its hash and found in the player's own folders); no secrets.
- Values never reach a shell, CLI flags or Dolphin args. The replay relaunch passes the file the search found and the
  typed frame numbers only.
- At most one link per second (the running copy's listener; extra links get `busy`). At most 4 queued.
- Links are refused while an online session, a replay, a spectate or a synctest runs.

## CLI

```text
melee --link "<uri>"                         exactly one argument (what the OS hands over)
melee replay --sha256 H [--start N] [--end N] [--t 1m23s] [-- play options]
melee replay --session ID --game N [--tb N]  |  melee replay --url https://... [--sha256 H]
melee ladder --set mrs:ID  |  melee recap --share ID  |  melee spectate --code ABCD-123
melee --register-links  |  melee --unregister-links
```

A link is only a wrapper over the named flags: both build the same `Link` through the same validators
(`melee_links::from_flags`; an unknown flag is an error there). `melee spectate TARGET` (an address) is unchanged.
Without play options a link starts the game as a double-click does (dblclick.rs), or `play` alone when
`GW_ISO_VANILLA` is set.

Replay folders: `slp_dir` (`MELEE_SLP_DIR` / settings.cfg, default `Replays`) plus `link_replay_dirs`
(`MELEE_LINK_REPLAY_DIRS` / settings.cfg, `;`-separated); 4 levels deep, `.slp` / `.slpz`, newest first, at most
200,000 files; symlinked folders are not followed. A `sha256=` search goes through the hash index below; a
`session=` search still reads the files.

## Ladder screens

There was no ladder client in the game (no `/ladder/api` code on any branch), so `rust/melee/src/ladder_api.rs` is the
smallest one, built from the replay download's pieces: `melee_net::https::connect` (TLS, public addresses only; a
`real-net` build, else "needs a build with the `real-net` feature" and nothing is contacted), one HTTP/1.0 GET
(`Accept: application/json`, no redirects, status 200 only, 404 = "Not found on melee.rs."), at most 256 KB, nesting
at the shared `melee_core::inlimits::JSON_MAX_DEPTH` (hardening; `slippi_mm::Json` checks it, so `[[[[...` cannot
overflow the stack), 15 s timeouts. The fetch runs on a background thread (the link job, as the replay search); the
status line says "Loading ... from melee.rs...".

The screen is link_host.rs's own (the confirmation's box on the MODAL layer, no new UI system): the title (`title` or
`name`, else "Recap <id>" / "Ladder set mrs:<id>"), then the document's other fields in order (`Key: value`; a list of
objects as one line per item; at most 14 lines of 70 characters, control characters removed), and "B / Esc: close".
The API schema is not pinned here, so the screen shows what the JSON holds rather than a designed layout: a real
ladder match screen (players, games, report buttons) is still to do once the API is fixed. The set endpoint
`/ladder/api/sets/<id>` is this client's assumption (the recap endpoint is the one given); the desktop should
confirm it against the ladder server.

Tests: `MELEE_LADDER_API_LOOPBACK=<port>` sends the request as plain HTTP to 127.0.0.1:<port> (never another host);
the unit tests use loopback mock servers only.

## Replay hash index

`rust/melee/src/replay_index.rs`: an incremental SHA-256 cache for `replay?sha256=` (and `melee replay --sha256`).

- File: `<exe dir>/melee_data/links/replay_index.tsv` (`MELEE_REPLAY_INDEX` overrides): a header
  `melee-replay-index v1`, then `<sha256>\t<size>\t<mtime ns>\t<path>` per replay.
- An entry counts only while the file's (path, size, mtime) match. A search first answers from every matching entry;
  only new or changed files are read and hashed (newest first, until the match). Entries of files no longer in the
  folders are pruned. The index is written back (temp file + rename) when anything changed.
- Untrusted input: read with a 64 MB cap (larger: ignored and rebuilt), lines capped at 4096 bytes (a longer one is
  skipped), at most 200,000 entries; a bad line is dropped (that file is hashed again), a missing header or an empty
  file rebuilds it. A broken or unwritable index is never an error, only a cold search. Paths with a tab or newline,
  or not UTF-8, are not stored.

## Single instance

If a copy is running (`melee play`, the retail flow, not headless), a second copy forwards the link and exits:

- Linux: a Unix socket `$XDG_RUNTIME_DIR/melee-links.sock`, mode 0600 (no `XDG_RUNTIME_DIR`: no forwarding). A stale
  socket is replaced (only when it is a socket). A copy that finds another listening retries every 2 s.
- Windows: a named pipe `\\.\pipe\melee-links-<user>`, one instance (`FILE_FLAG_FIRST_PIPE_INSTANCE`), remote clients
  rejected. Overlapped I/O (`FILE_FLAG_OVERLAPPED`, one manual-reset event): each connection gets 2 s in all to send
  its line and take the answer; a wait that runs out cancels the read (`CancelIoEx`, then waits for the cancellation),
  disconnects that client and serves the next, so a silent client cannot hold the pipe. Written, not yet built or run
  (no Windows target on the laptop): the desktop tests it.
- `MELEE_LINK_IPC` overrides the endpoint (tests).
- One line each way: the link, then `ok <verb>` or the refusal. The running copy parses the link again.

## Registration (opt-in only)

- Linux: `melee --register-links` writes `$XDG_DATA_HOME/applications/melee-links.desktop` (`Exec="<exe>" --link %u`,
  `MimeType=x-scheme-handler/melee;`, `NoDisplay=true`) and runs `xdg-mime default melee-links.desktop
  x-scheme-handler/melee` (else writes the mimeapps.list line itself). `--unregister-links` removes both (the default
  only when it names this file). Tested with `XDG_DATA_HOME` / `XDG_CONFIG_HOME` in a temp folder.
- Windows: `HKCU\Software\Classes\melee` (`URL Protocol`, `DefaultIcon`, `shell\open\command` = `"<exe>" --link "%1"`);
  unregister deletes the key. Written, not yet built or run.
- Settings: "Handle melee:// links" (ON / OFF) on the GAME page of the settings overlay (and the launcher's settings
  window). Its state is the registration itself (Linux: the .desktop file and the mimeapps.list default; Windows: the
  HKCU key), never a settings.cfg key. Changing it runs the same code as `--register-links` / `--unregister-links`
  (`links::set_registered`); a failure puts the row back and shows the error as its note.

## Tests

- `cargo test -p melee_links`: every verb and rejection, the caps, codes, `t=`, percent-decoding edge cases, the flags,
  the rate limit, registration in a temp home, the socket (mode, stale socket, over-long request), two processes (the
  test binary re-runs itself as the second copy), and a bounded fuzz run (`MELEE_LINKS_FUZZ_ITERS`, default 100,000;
  `MELEE_LINKS_FUZZ_SEED`): no panic, and every accepted link keeps its invariants and round-trips through `to_uri`.
- `cargo test -p melee links ladder_api replay_index settings_overlay`: the ladder fetch and screen lines against a
  loopback mock (path, 404, redirect, not JSON, too big, too deep, capped lines), the hash index (incremental,
  changed / new / deleted files, corrupt and hostile index files, the caps), the settings row. The index bench:
  `MELEE_INDEX_BENCH_DIR=<folder> cargo test -p melee --release bench -- --ignored --nocapture`.
- `cargo test -p melee links`: the download against a loopback HTTP server (hash match, mismatch aborts, redirect,
  short body, not a replay), the replay search, the relaunch arguments, the listener's accept.
- In the game: `tools/rust-port/links/ipc_check.sh` (a headless running copy, links forwarded to it, the log).
