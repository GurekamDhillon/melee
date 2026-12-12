# Skins everywhere (engine) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A player's Nucleus skin has one identity (Nucleus mod and file ids plus SHA-256). The engine installs it as an additive skins_host costume, reports it to the site, records it in the .slp, shows it to an opponent who has it (or can fetch it, if approved), and renders it per player in replays, clips and spectate from a site-provided map. None of this changes the sim or a checksum.

**Architecture:** skins_host rows gain a `source` (Nucleus ids plus SHA-256). A per-port *presentation override* picks an additive row for a port at scene launch (`skins_host::scene_color`). The same override serves four callers: the `--skins` map (renderers), the .slp `skins` key (local replay viewing), the online exchange (`MSG_OUR_SKINS` 0xDF behind hello feature bit 6), and the local player's own pick. A new `skin_store` module owns the Nucleus fetch, the SHA-256-verified cache, writing skins_host mods, and the site's approved list. The skeleton rule from Cosmetics (`cosmetics::check`) decides which rows may leave the local machine.

**Tech Stack:** Rust (the `rust/` workspace: `melee`, `melee_engine`, `melee_net`), the existing WinHTTP client `nucleus::http`, `melee_data::sysfiles::sha256`, `cosmetics_import::Json`.

**Spec:** `E:\Projects\Melee Workspace\scratch\skins-everywhere\design.md` (approved Dec 11, with the owner's amendment on unapproved skins). Research with file:line refs: `scratch\skins-everywhere\research.md`. Cross-codebase interfaces: `scratch\skins-everywhere\plan-overview.md`. The interfaces there are normative: if this plan and the overview disagree, the overview wins. Fix this plan to match it.

## Execution notes

- **Worktree:** `E:\Projects\Melee Workspace\worktrees\skins-engine`, branch `port/skins-everywhere` off `pub/rust-port` @ `e12f8f648`. The local `rust-port` branch is stale (Nov 10); never base on it. Don't push until the coordinator says so. Merge into rust-port the same day a task group is reviewed (memory: merge often).
- **Build and run:** through gdws only. Use `build(lane="skins")` and `run_game(lane="skins", ...)`, never raw `cargo build` or a bare `melee.exe`. Unit tests: `cargo test -p <crate> --lib <filter> -j 8` from `worktrees/skins-engine/rust`, with `CARGO_TARGET_DIR=E:/Projects/Melee Workspace/_build/agents/skins/target`. Run one cargo at a time. Delete the target dir at hand-back (disk hygiene).
- **Agent runs:** `MELEE_PAD_IGNORE_ADAPTER=1`, volume 0, titled window, no OS input (`MELEE_PAD_SCRIPT`). Network tests run on 127.0.0.1 only, through `http_mock.rs` and `MELEE_NUCLEUS_API` / `nucleus::http::set_override`. No test calls the live Nucleus API or the live site.
- **Reference (consulted, not copied):** `github.com/ssbmNucleus/melee-unlocked`, licence **GPL-3.0-or-later** (`LICENSE`, `NOTICE`). It is a fork of Hero88go/melee-unlocked at 1.0.0 (`aaeccff`, Nov 22), 0 commits ahead of Hero's and 704 behind. So "Nucleus's approach" here is Melee Unlocked 1.0.0's. What it does, and what we take:
  - Content-addressed catalog with SHA-256 per asset. Every Nucleus skin id stays its own identity, even when two variants have identical bytes (`docs/cosmetic-imports.md:296-317`). **Taken:** identity = Nucleus mod and file ids plus SHA-256, never SHA-256 alone.
  - The vault's own `dat_hash` can be stale (an MD5 in `metadata.json`). MU recomputes SHA-256 and reports the mismatch (`docs/cosmetic-imports.md:332-333`). **Taken:** we always hash the bytes we hold, and the Nucleus API's `sha256` field is a cross-check only.
  - A skin stays on online and in replays only if its skeleton equals the standard costume's. Otherwise the standard costume is shown (`docs/cosmetic-imports.md:201-214`; `port/runtime/host/cosmetic_mods.cpp:1534-1544`). The verdict is saved with a rule version (`cosmetic_mods.cpp:486-523`, `kOnlineRule`). **Taken:** Task 2's `shareable` verdict, with `SHARE_RULE` versioning.
  - The cosmetic profile is frozen from queueing until cleanup (`freeze_for_online_session`, `docs/cosmetic-imports.md:249-251`). **Taken:** no install or rebuild while a rollback session is live (Task 3).
  - On the CSS, L/R cycles skins within the selected colour; online keeps L/R within that colour (`docs/cosmetic-imports.md:160-170`). **Taken:** an additive row's `like` colour is what goes on the Slippi wire (Task 9).
  - MU has **no Nucleus API client** (it imports vault ZIPs only) and **no peer skin exchange**: "it is not uploaded, distributed to a peer" (`docs/cosmetic-imports.md:386-390`). The fetch (Task 4) and the exchange (Task 9) are ours, built on our existing `nucleus/` client and the `OurHello` channel.

## Global Constraints

- **Presentation only.** No skin, override, fetch or message may change a sim hash, a rollback checksum, the Slippi wire selections, or `.slp` event bytes. Only the `metadata` block may change. Task 3 is the gate for this. If its proof fails, stop and report; build nothing on top.
- **Only skeleton-identical skins leave the machine.** That covers reports, the exchange, the .slp key, overrides and renders. A row whose `*_Share_joint` tree differs from its `like` colour's vanilla file is local-only, as Cosmetics already is (`cosmetics.rs:10-15`).
- **Identity:** `SkinSource { nucleus_mod: i64, nucleus_file: i64, sha256: [u8; 32] }`. The hash is the SHA-256 of the costume DAT bytes as installed. Display form: `sk1-<first 16 hex>`. A downloaded file whose hash differs from the expected one is deleted and never mounted.
- **Nucleus etiquette** (`_research/nucleus-public-api-2026-10-08.md`): User-Agent `nucleus::http::user_agent()`. Download each file at most once per machine through its counted `download_url` (`/mods/{m}/download?file={f}`), then serve it from the cache. GET only. Back off on 429/5xx. Credit the author and link `page_url` wherever a skin is named. Since Oct 8, the API's file record carries `size` and `sha256` (seen on `GET /mods/12816`, Dec 11): use them as a pre-check.
- **No network on the game thread, and no fetch during a match.** The existing rule (`nucleus/mod.rs:5-6`) gains exactly one exception: the exchange may fetch an **approved** skin on a worker thread between connection and match start (Task 9). Nothing is fetched or swapped once the match scene has launched.
- **Unapproved skins are never auto-fetched.** An unapproved skin shows on an opponent's screen only if that opponent already has the same SHA-256 installed.
- **No disc-derived data in git.** Test DATs are synthetic (built in-test by `skins_host`/`cosmetics` test helpers). Real skins live only in the user's mods folder and the cache.
- **Players see no CLI** (memory). `melee skins …` is for the GPU box and agents only. Players get the in-game paths.
- **Copy:** in-game strings use existing patterns only. Any new sentence a player reads needs the owner's OK. Log lines are fine.

## Review Focus

1. **The same skin in both ports** (a ditto with the same Nucleus skin, or a skin and its `like` colour). Both ports must resolve to the same row with no duplicate rows and no stale index. Test in Task 3 (`ditto_same_skin_shares_one_row`).
2. **A cached file that has gone bad on disk** (truncated, edited or swapped). It must be re-hashed on use, deleted, and re-fetched once. It must never be mounted. Test in Task 4 (`cache_hit_with_wrong_bytes_is_refetched_once`).
3. **A peer's 0xDF that arrives late, twice, garbled, or for another port.** The latest valid message before match launch wins. After launch it is ignored until the next match. Garbled or foreign messages are ignored like unknown ids. Test in Task 9 (`late_and_duplicate_skin_messages`).
4. **Nucleus offline, rate-limited, or the file removed (404/410) during first launch or a pre-match fetch.** The game proceeds with the standard costume. First launch retries the next launch. The pre-match fetch gives up at match launch. Test in Task 10 (`first_launch_offline_retries_next_launch`) and Task 9 (`fetch_not_done_by_launch_shows_standard`).
5. **Ice Climbers and Zelda/Sheik partner files.** The identity is the main file. The partner travels as `partner` and must verify too, or the whole skin is treated as absent. Test in Task 1 (`partner_hash_mismatch_refuses_row`).

---

### Task 1: Skin identity on skins_host rows

**Files:**
- Modify: `rust/melee_engine/src/skins_host.rs` (`Costume`, `COS_KEYS` at :515, `read_doc` at :523-700, queries)
- Test: the `mod tests` in the same file (:1005)

**Interfaces:**
- Produces:
  - `pub struct SkinSource { pub nucleus_mod: i64, pub nucleus_file: i64, pub sha256: [u8; 32] }` (derive `Clone, Copy, Debug, PartialEq, Eq, Hash`).
  - `impl SkinSource { pub fn short(&self) -> String /* "sk1-" + 16 hex */; pub fn hex(&self) -> String; pub fn parse_hex(s: &str) -> Option<[u8; 32]> }`.
  - `Costume.source: Option<SkinSource>`, `Costume.partner_sha256: Option<[u8; 32]>`, `Costume.shareable: bool` (default false; set in Task 2).
  - `pub fn Source(fk: i32, idx: i32) -> Option<SkinSource>`.
  - `pub fn FindBySha(fk: i32, sha: &[u8; 32]) -> Option<i32>`: the lowest index whose source hash matches.
- mod.json costume key: `"source": {"nucleus_mod": 12816, "nucleus_file": 7271, "sha256": "<64 hex>", "partner_sha256": "<64 hex>"?}`. It is optional. A row without it is a local skin with no identity.

- [ ] **Step 1: Write failing tests.**
  - `source_key_parses_and_hash_is_checked`: a synthetic skin mod whose `file` bytes hash to H, with `source.sha256 = H` → `Source(fk, idx) == Some(SkinSource{..})`. With `source.sha256` set to H with one nibble flipped → the row is refused, `reg.refused == 1`, and the log names `sha256`.
  - `source_absent_is_a_local_row`: no `source` → the row is mounted and `Source` is `None`.
  - `partner_hash_mismatch_refuses_row`: a partner row whose `pfile` bytes do not hash to `partner_sha256` → refused.
  - `find_by_sha_picks_lowest_index`: two rows with the same hash (two Nucleus ids, identical bytes, per MU's rule) → `FindBySha` returns the first. `Source` of each keeps its own `nucleus_file`.
  - `short_form`: `SkinSource{sha256: [0x08,0xf1,0x96,0x7e,0x63,0xc6,0xce,0x97,..]}.short() == "sk1-08f1967e63c6ce97"`.
- [ ] **Step 2: Run** `cargo test -p melee_engine --lib skins_host`. Expected: compile errors.
- [ ] **Step 3: Implement.** Add `"source"` to `COS_KEYS`, and parse it with `known_keys(["nucleus_mod","nucleus_file","sha256","partner_sha256"])`. Hash with `melee_data::sysfiles::sha256` when the row is read (files ≤ 8 MiB; larger → refuse). The payload is read once at build, off any match.
- [ ] **Step 4: Run** the same filter. Expected: PASS, and the existing skins_host tests are unchanged.
- [ ] **Step 5: Commit** `skins_host: a costume's Nucleus source (ids + sha256), checked on build`.

### Task 2: The skeleton verdict (`shareable`)

**Files:**
- Create: `rust/melee/src/skin_share.rs`
- Modify: `rust/melee/src/main.rs` (`engine_gdmods_overlay` at :1066-1080, after `skins_host::set_mods`), `rust/melee_engine/src/skins_host.rs` (`set_shareable`)
- Test: `skin_share.rs` `mod tests`

**Interfaces:**
- Consumes: `cosmetics::check(vanilla: &[u8], skin: &[u8]) -> Result<usize, String>` (`cosmetics.rs:142`), Task 1's rows.
- Produces:
  - `pub const SHARE_RULE: u32 = 1;`
  - `pub fn verdicts(rows: &[(i32, i32, PathBuf, String /* like-colour slot file, e.g. "PlFxNr.dat" */)], vanilla: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Vec<((i32, i32), Result<usize, String>)>`
  - `skins_host::set_shareable(fk: i32, idx: i32, ok: bool)`
  - `pub fn Shareable(fk: i32, idx: i32) -> bool` in skins_host.
  - Verdicts are cached in `<mods>/.skins/verdicts.json` as `{rule, entries: {"<sha hex>": {"ok": bool, "note": str}}}`. A different `rule` recomputes everything (MU's `kOnlineRule`).

- [ ] **Step 1: Write failing tests.** `identical_skeleton_is_shareable`: a synthetic DAT with the vanilla `*_Share_joint` tree and different textures → `Ok(n)`. `moved_bone_is_local_only`: rest pose differs by one float → `Err` naming "rest pose". `verdict_cache_rule_bump_recomputes`: a cache with `rule: 0` is ignored.
- [ ] **Step 2: Run** `cargo test -p melee --lib skin_share`. Expected: compile errors.
- [ ] **Step 3: Implement** `verdicts` and the cache. In `main.rs`, after `set_mods`, run it over every row with a `source`, reading vanilla from the disc (`Gcm::open(iso)`) at boot. Log one line per refused row: `skins: <short> local only: <reason>`.
- [ ] **Step 4: Run** the tests. Expected: PASS.
- [ ] **Step 5: Commit** `skin_share: only skeleton-identical skins are shareable (MU's online rule)`.

### Task 3: Per-port presentation override, and the presentation-only proof (GATE)

**Files:**
- Modify: `rust/melee_engine/src/skins_host.rs` (`scene_color` at :940; new override table; `add_session_skin`; `rebuild_between_matches`)
- Modify: `rust/melee/src/slp_play.rs`, `rust/melee/src/clip.rs`, `rust/melee/src/spectate.rs` (call sites only in Task 6)
- Test: `skins_host` tests; a gate script `scratch/skins-everywhere/proof.sh` (outside the repo) for the hash comparison

**Interfaces:**
- Produces:
  - `pub fn set_port_override(ov: [Option<SkinSource>; 4])`: cleared by `set_port_override([None; 4])`.
  - `pub fn PortOverride(n: i32) -> Option<SkinSource>`.
  - `scene_color(n, ck, color)` returns `FindBySha(fk, &ov.sha256)` when port `n` has an override, that row is `Shareable`, and the row's `like` equals the retail `color`. Otherwise it keeps today's behaviour.
  - `pub fn add_session_skin(m: SkinMod)` and `pub fn rebuild_between_matches() -> Result<(), &'static str>`. The latter returns `Err("in match")` while a fighter is loaded, and `Err("online")` while a rollback session is live (MU's freeze).

- [ ] **Step 1: Write failing tests.**
  - `override_maps_retail_colour_to_row`: rows for Fox (`like` 0). With override port 1 set to that source and `color` 0 → the row index. With `color` 2 (`like` mismatch) → 2.
  - `override_ignored_when_not_shareable`.
  - `ditto_same_skin_shares_one_row`: ports 0 and 1 both override with the same source → the same index, and `Count()` is unchanged.
  - `rebuild_refused_in_match_and_online`.
- [ ] **Step 2: Run** `cargo test -p melee_engine --lib skins_host`. Expected: compile errors.
- [ ] **Step 3: Implement** the table (a `static` set before scene launch, read only by `scene_color`) and the rebuild guard.
- [ ] **Step 4: Run** the tests. Expected: PASS.
- [ ] **Step 5: The proof (gate).** Pick three replays from `_build/replay-corpus`: a Fox ditto, an Ice Climbers game, and a Sheik/Zelda transform game. Use a synthetic shareable skin per character (texture bytes changed, skeleton identical; built by a test helper, not committed). Through `run_game`, run each replay twice: `melee play --replay R --hash-out A.txt`, then with the override (Task 6's `--skins` once it exists; before that, `MELEE_SKIN_OVERRIDE_TEST=<port>:<sha hex>`, a test-only env var compiled out of real-net builds) `--hash-out B.txt`.
  - Expected: `cmp A.txt B.txt` reports no difference for all three, and the B runs log `skins: p<N> override sk1-… -> costume <row>`.
  - Also compare the rollback checksum (`rollback.rs:28`, `checksum(frame)`) over the same frames. Use `melee slpcheck R` if it prints per-frame checksums; otherwise add a test-only `--checksum-out` beside `--hash-out`. Run it with and without the override. Expected: identical.
  - **If any differ, stop. Report which field differs (the costume index is in the player struct). Do not start Task 6 or Task 9.**
- [ ] **Step 6: Commit** `skins_host: per-port presentation override; hash-out and checksum identical with it (proof in commit body)`.

### Task 4: `skin_store`: Nucleus fetch and the SHA-256-verified cache

**Files:**
- Create: `rust/melee/src/skin_store.rs`
- Modify: `rust/melee/src/main.rs` (CLI `Some("skins") => skin_store::cli(&args[1..])` beside `cosmetics` at :858)
- Test: `skin_store.rs` `mod tests` with `http_mock.rs`

**Interfaces:**
- Consumes: `nucleus::http::get(url, caps, progress) -> Resp` and `catalog::download_url(base, m, file)` (`catalog.rs:411`); `HTTP_NUCLEUS_FILE` caps.
- Produces:
  - `pub fn cache_dir() -> PathBuf`: `MELEE_SKIN_CACHE`, else `<mods>/.skins/cache`. Layout: `<cache>/<sha hex[0..2]>/<sha hex>.dat`, plus `.partner.dat` and `.json`. The `.json` holds the provenance: `{nucleus_mod, nucleus_file, title, author, page_url, character, colour, fetched_at}`.
  - `pub fn info(m: i64, f: i64) -> Result<NucleusFile, String>`. It calls `GET {API_BASE}/mods/{m}` and returns `NucleusFile { title, author, page_url, filename, character, colour, size, sha256: Option<[u8;32]>, csp_url }`.
  - `pub fn fetch(src: &SkinSource) -> Result<PathBuf, FetchError>`. A cache hit is re-hashed. A miss runs `info`, checks `size`/`sha256` against `src`, downloads through `download_url`, verifies the hash, then writes temp-and-rename. `FetchError` is one of `Offline | Removed | Mismatch | TooBig | Busy`.
  - `pub fn install(src: &SkinSource) -> Result<(i32, i32), String>`. It writes `<mods>/skins-nucleus/<sha16>/mod.json` (kind `skin`, one costume, `like` = the Nucleus colour, `source` set) and the payload, then `rebuild_between_matches()`. It is idempotent by hash.
  - CLI (box and agents only): `melee skins info M F` (prints `NucleusFile` as JSON), `melee skins fetch M F SHA` (prints the cached path), `melee skins list`.

- [ ] **Step 1: Write failing tests** (mock server).
  - `fetch_verifies_and_caches`: one download, a second `fetch` makes no request.
  - `api_sha_differs_from_expected_is_mismatch_without_download`.
  - `downloaded_bytes_differ_is_mismatch_and_nothing_kept`.
  - `cache_hit_with_wrong_bytes_is_refetched_once`: a second bad download returns `Mismatch`, and the cache file is gone.
  - `removed_404_410_is_removed`, `429_is_busy_no_retry_loop`.
  - `install_is_idempotent_by_hash`.
- [ ] **Step 2: Run** `cargo test -p melee --lib skin_store`. Expected: compile errors.
- [ ] **Step 3: Implement.** Size cap: `HTTP_NUCLEUS_FILE.max_body`. The cache trims to `MELEE_SKIN_CACHE_MB` (default 500), least recently used first, and never trims a file that an installed mod references.
- [ ] **Step 4: Run** the tests. Expected: PASS.
- [ ] **Step 5: Commit** `skin_store: Nucleus fetch, sha256-verified cache, install as a skins_host mod`.

### Task 5: Nucleus costume installs go to skins_host (additive), not Cosmetics

**Files:**
- Modify: `rust/melee/src/nucleus/install.rs` (`install_costumes` at :227-275), `rust/melee/src/nucleus/mod.rs` (doc :17-21)
- Test: `install.rs` tests

**Interfaces:**
- Consumes: Task 4's `install`-style mod writer, factored as `skin_store::write_mod(src: &SkinSource, prov: &Provenance, dat: &[u8], partner: Option<&[u8]>, csp: Option<&[u8]>, stock: Option<&[u8]>) -> Result<PathBuf, String>`.
- Produces: `install_costumes` returns the same `Result<String, String>`. Each file becomes one skins_host mod with `source` set from the post id, `CostumeIn.file_id` and the hash of `data`. Existing Cosmetics entries stay where they are (no migration). Cosmetics stays the "how I see everyone" system.

- [ ] **Step 1: Write the failing test** `nucleus_costume_installs_additive`: a mock post with one `character_dat` (Peach, `Default`) → `<mods>/skins-nucleus/<sha16>/mod.json` exists with `like` 0 and `source.nucleus_file == 7271`, and nothing is written under `Cosmetics/skins`.
- [ ] **Step 2: Run** `cargo test -p melee --lib nucleus::install`. Expected: FAIL.
- [ ] **Step 3: Implement**, and update the module docs that say "Costumes install into the skin catalog".
- [ ] **Step 4: Run** the tests. Expected: PASS.
- [ ] **Step 5: Commit** `nucleus: costumes install as additive skins_host skins (mod browser plan decision 2)`.

### Task 6: `--skins FILE` for replay, clip and spectate

**Files:**
- Create: `rust/melee/src/skin_map.rs`
- Modify: `rust/melee/src/slp_play.rs` (arg parse near :443), `rust/melee/src/clip.rs` (:412 onward; `dargs` at :575), `rust/melee/src/spectate.rs`
- Test: `skin_map.rs` tests

**Interfaces:**
- Consumes: the **render map** document (overview §2): `{"v":1,"ports":[{"port":1..4,"nucleus_mod":i64,"nucleus_file":i64,"sha256":"hex","partner_sha256":"hex"|null,"character":u8,"colour":u8,"why":"player"|"default"}]}`. A port that is missing, or not in the list, means retail.
- Produces:
  - `pub struct SkinMap { pub ports: [Option<MapEntry>; 4] }`
  - `pub fn parse(text: &str) -> Result<SkinMap, String>`
  - `pub fn apply(map: &SkinMap, fetch: bool) -> [Option<SkinSource>; 4]`: install (fetching only when `fetch`), then `set_port_override`. An entry that fails is logged and left retail.
  - `--skins FILE` on `play --replay`, `clip`, `spectate`. `clip` and `play` pass `fetch = true`, since the box map lists approved skins only.

- [ ] **Step 1: Write failing tests.** `parses_overview_example` (the exact JSON in overview §2). `port_out_of_range_rejected`. `unknown_v_rejected`. `character_mismatch_with_game_start_is_ignored`: the entry says Fox and Game Start says Falco → that port is retail, logged.
- [ ] **Step 2: Run** `cargo test -p melee --lib skin_map`. Expected: compile errors.
- [ ] **Step 3: Implement**, and wire the three commands. `apply` runs before engine boot.
- [ ] **Step 4: Verify** through `run_game`: `clip --replay R --skins map.json --hash-out H` against the same without `--skins`. Expected: identical hashes, and a frame grab shows the skin on the mapped port only.
- [ ] **Step 5: Commit** `skin_map: --skins render map for replay, clip and spectate`.

### Task 7: The `.slp` metadata `skins` key

**Files:**
- Modify: `rust/melee/src/slp_export.rs` (metadata block :466-509, beside `gameplayCodes`), `rust/melee/src/slp_play.rs` (read it)
- Test: `slp_export.rs` tests

**Interfaces:**
- Produces the metadata key `skins`: a UBJSON array of objects `{"port": 1..4, "nucleus_mod", "nucleus_file", "sha256": "hex", "partner_sha256"?}`. Only ports whose shown costume is a shareable sourced row are listed: the local player's own pick, plus a peer's skin once shown here. The key is omitted when the array would be empty.
- Consumes, when playing a local replay without `--skins`: the key becomes a `SkinMap` with `fetch = false` (shown only if already installed).

- [ ] **Step 1: Write failing tests.** `skins_key_written_for_sourced_ports`. `no_key_when_none`. `metadata_parses_with_stock_reader`: the file still parses through `melee_data::slp` and the site's `replay::metadata_has_key(bytes, "skins")`, and the event bytes are identical with and without skins.
- [ ] **Step 2: Run** `cargo test -p melee --lib slp_export`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the tests. Expected: PASS.
- [ ] **Step 5: Commit** `slp_export: skins metadata key (own key, Slippi readers skip it)`.

### Task 8: The report through the ladder client

**Files:**
- Modify: `rust/melee/src/ladder_client.rs` (`enum Cmd` :51, the worker match near :1478, the spool)
- Create: `rust/melee/src/skin_report.rs` (pure body builder)
- Test: `skin_report.rs` tests; `ladder_client` test view

**Interfaces:**
- Produces:
  - `Cmd::SkinReport(Box<SkinReport>)`.
  - `pub struct SkinReport { set_id: i64, game_no: i64, game_key: String, port: u8 /* 1-based */, character: u8, colour: u8, skin: SkinSource, partner_sha256: Option<[u8;32]> }`.
  - `pub fn body(r: &SkinReport) -> String`: the overview §1 JSON.
  - `pub fn game_key(match_id: Option<&str>, game_number: Option<u32>, seed: u32, stage: u16, ch_a: u8, ch_b: u8) -> String`. It is byte-for-byte the site's `ladder::ingest::game_key`: `"m:{m}#{n}:{seed:08x}"`, else `"s:{seed:08x}:{stage}:{a}:{b}"`, with a and b the lower and higher port's characters.
- Sent at Game Start, only when `in_set()` and the local port's shown costume is a shareable sourced row. It goes on the ladder worker thread (`POST /ladder/api/skins/report`), spooled like uploads, never during a fight's frame. A 4xx drops it and logs once. 5xx/offline retry with `retry_after`.

- [ ] **Step 1: Write failing tests.** `game_key_matches_site_vectors`: three vectors copied from the site's `ingest.rs` tests (m-form, s-form, s-form with ports swapped). `body_shape_is_overview_example`. `not_sent_outside_a_set`. `not_sent_for_local_only_row`.
- [ ] **Step 2: Run** `cargo test -p melee --lib skin_report` and `... ladder_client`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the tests. Expected: PASS.
- [ ] **Step 5: Commit** `ladder_client: report the player's skin at game start`.

### Task 9: The online skin exchange beside Slippi

**Files:**
- Modify: `rust/melee_net/src/slippi.rs` (`FEAT_SKINS`, `MSG_OUR_SKINS`, `FEATURE_NAMES` :496, `on_data` :1684, the id-table test :1794-1803)
- Create: `rust/melee/src/skin_exchange.rs`
- Modify: `rust/melee/src/slippi_np.rs` (send on selection lock; hand received messages over), `rust/melee/src/nucleus/mod.rs` (the one documented exception)
- Test: `slippi.rs` and `skin_exchange.rs` tests; a loopback pair through `run_game(net="loopback")`

**Interfaces:**
- Produces (wire, overview §3):
  - `pub const FEAT_SKINS: u32 = 1 << 6;`, added to `OUR_FEATURES`.
  - `pub const MSG_OUR_SKINS: u8 = 0xDF;` (free in every table listed at `slippi.rs:54-60`).
  - `pub struct SkinsMsg { version: u8, port: u8, character: u8, colour: u8, skin: Option<(i64, i64, [u8;32], Option<[u8;32]>)> }`.
  - `SkinsMsg::encode(&self) -> Vec<u8>` and `SkinsMsg::decode(b) -> Option<SkinsMsg>`. Layout: `0xDF 'G' 'D' 'M' 'S' u8 version(1) u8 port u8 character u8 colour u8 has(0|1) [u32 mod u32 file [32] sha u8 has_partner [32] partner_sha]`. A reader of version ≥ 1 takes this prefix and skips the rest.
  - Sent only to a peer whose `OurHello` has `FEAT_SKINS`, on reliable channel 0: once at selection lock, and again on change, before match launch.
- `skin_exchange`:
  - `pub fn decide(msg: &SkinsMsg, installed: &dyn Fn(&[u8;32]) -> bool, approved: &dyn Fn(&[u8;32]) -> bool) -> Decision`, where `Decision` is one of `Show | FetchThenShow | Standard`.
  - `pub fn approved_list() -> HashSet<[u8;32]>`: from `GET /ladder/api/skins/approved`, cached in `<mods>/.skins/approved.json` and refreshed at most every 10 min, at launch and on the online menu. No sign-in needed.
  - At match launch: `set_port_override` for the peer's port if `Show`, or if `FetchThenShow` has completed. Otherwise standard.
  - The local player's own pick: the Slippi wire colour is the row's `like` colour. The local port's override is the row.

- [ ] **Step 1: Write failing tests.**
  - `skins_msg_roundtrip_and_prefix_tolerant`. `foreign_port_or_bad_tag_ignored`. `stock_peer_never_gets_0xdf` (no hello → no send).
  - `decide_installed_unapproved_shows`. `decide_approved_not_installed_fetches`. `decide_unapproved_not_installed_standard`.
  - `fetch_not_done_by_launch_shows_standard`. `late_and_duplicate_skin_messages` (latest before launch wins; after launch ignored).
  - `wire_colour_is_like_colour`.
  - Add `MSG_OUR_SKINS` to the id-table test's `taken` checks.
- [ ] **Step 2: Run** `cargo test -p melee_net --lib slippi` and `cargo test -p melee --lib skin_exchange`. Expected: FAIL.
- [ ] **Step 3: Implement.** The fetch runs on the nucleus files thread (the queue in `nucleus/mod.rs`) and never blocks the CSS or the match start. Update the `nucleus/mod.rs` header to state the single exception.
- [ ] **Step 4: Loopback proof.** `run_game(lane="skins", net="loopback")` runs two of our builds. Side A has skin X installed and picks it. Side B has it (1) installed, (2) not installed and approved through a mocked site, (3) not installed and unapproved. Scripted pads (`MELEE_PAD_SCRIPT`), 3,600 frames each.
  - Expected: no desync and no checksum mismatch in either log.
  - B's log shows `override sk1-…` in (1) and (2), and the standard colour in (3).
  - Each side's `.slp` events are byte-identical to the other side's.
- [ ] **Step 5: Commit** `slippi: skin exchange (0xDF behind hello feature 6); opponents see installed or approved skins`.

### Task 10: First-launch install of the approved seed list

**Files:**
- Modify: `rust/melee/src/firstrun.rs`
- Test: `firstrun.rs` tests with `http_mock.rs`

**Interfaces:**
- Consumes: Task 9's `approved_list` source (`GET /ladder/api/skins/approved`, entries with `"seed": true`), and Task 4's `fetch` and `install`.
- Produces: `pub fn seed_skins(done: &Path) -> SeedResult { installed, failed, skipped }`. It runs on a background thread after the first-run screens. It installs every `seed` entry not already present. The marker `<mods>/.skins/seeded.json` holds `{list_version, done: [sha hex]}`. A later list version installs only the new seeds. Caps: 64 skins and 100 MB per run, with Nucleus pacing at one download every 2 s.

- [ ] **Step 1: Write failing tests.** `first_launch_installs_seeds_once`. `first_launch_offline_retries_next_launch`. `new_list_version_installs_only_new`. `removed_skin_is_skipped_not_fatal`.
- [ ] **Step 2: Run** `cargo test -p melee --lib firstrun`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the tests. Expected: PASS.
- [ ] **Step 5: Commit** `firstrun: install the site's approved seed skins in the background`.

### Task 11: Whole-branch verification

- [ ] **Step 1:** `cargo test -p melee_engine --lib skins_host`, `-p melee --lib skin_`, `-p melee_net --lib slippi`. Expected: all pass.
- [ ] **Step 2:** `build(lane="skins")` with `--features real-net`. Expected: OK, and `MELEE_SKIN_OVERRIDE_TEST` is compiled out (`strings melee.exe` has no match).
- [ ] **Step 3:** Re-run Task 3 Step 5 and Task 9 Step 4 on the final branch. Expected: unchanged results.
- [ ] **Step 4:** Request a review through `gdws review` (agy). Merge into rust-port with `gdws merge` once the review is green.

---

## Amendment (desktop's call, Dec 12)

Decided by the desktop after Tasks 1-4 and the Task 3 gate passed. Mirror into `scratch/skins-everywhere/plan-overview.md`; where this amendment and the older text disagree, the amendment wins.

**A1. The partner contract (Ice Climbers' Nana, Zelda's Sheik).**
- A skin's identity gains its partner file: `SkinSource { nucleus_mod, nucleus_file, sha256, partner: Option<PartnerSource { nucleus_file, sha256 }> }`. In every JSON shape the pair is `"partner_file": <Nucleus file id, same post> | null` beside `"partner_sha256": "<64 hex>" | null`. The two are given together or not at all; one without the other is malformed.
- One unit, all or nothing. The main file and the partner file are fetched, verified (SHA-256 of the bytes held), installed and shown together. If a skin names a partner and the partner is missing, unverifiable or not shareable, the skin is not shown: the port stays retail. Never a skinned Popo with a retail Nana, never a skinned Zelda with a retail Sheik.
- Popo and Zelda skins must name a partner (a Popo or Zelda skin without one is never shown or installed from Nucleus). A partner on any other fighter is refused. The partner file is the partner fighter's costume of the same colour slot as the skin's `like` colour (Popo Or, colour 2, pairs with Nana Aq, colour 2).
- Where it applies: the mod.json costume `source` key (`partner_file`, `partner_sha256`); the render map (§2: each port entry gains `partner_file` next to `partner_sha256`); the store fetch (`melee skins fetch M F SHA [--partner F2 SHA2]`); the `.slp` metadata `skins` key (Task 7: each entry gains `partner_file` next to `partner_sha256`); the report body (Task 8, overview §1: `partner_file` next to `partner_sha256`); and the 0xDF `SkinsMsg` (Task 9: `skin: Option<(mod, file, sha, Option<(partner_file, partner_sha)>)>`; wire layout after `[32] sha`: `u8 has_partner [u32 partner_file [32] partner_sha]`).
- Tests: a partner that 404s, a partner whose bytes do not match, a Popo skin without a partner, a partner of another colour slot, a partner on Fox, a partner not shareable (skeleton), a partner row missing (the partner fighter's costume count differs): each leaves the port retail / installs nothing.

**A2. Installs only stage.** `skin_store::Store::install` (and the Nucleus browser's installs) write and enable the mod and queue it (`skins_host::queue_session_skin`, any thread). Nothing is rebuilt on a worker. The queue is drained only on the game thread at a between-matches point (`skins_host::drain_pending`: the scene end and the menus' per-frame tick), refused while a fighter is loaded, a scene has launched, or a rollback game is alive (`melee_hoststate::ROLLBACK_LIVE`). Before the engine has built its costume table (CLI, replay and clip setup) a drained skin joins the registry. Once the game runs, the costume descriptors (ftdata's per-kind file and joint rows, built once from the registry) are fixed for the process, so the registry is never re-indexed mid-session: a skin installed in a running game shows from the next start (one log line). Live in-session installs need the descriptors rebuilt with the registry: a later task if wanted.

**A3. No first-query hitch.** The registry (file hashing and the skeleton judge's disc reads) is built at engine boot when skin mods are mounted, and again eagerly at each drain: never on a first costume query inside a fight.

**A4. Retail is always logged.** Every port that stays retail logs one line with the reason, e.g. `skins: p2 stays retail: mod disabled`, `skins: p2 stays retail: colour mismatch (...)`, `skins: p1 stays retail: partner missing (...)`. No on-screen text. The reasons: not installed, local only, colour mismatch, partner missing, partner ambiguous, mod disabled, character mismatch, no player, install failure.

**A5. Mod path.** A Nucleus skin installs as `<mods>/skins-nucleus-<key>/` (a mod is one folder level; the plan's `<mods>/skins-nucleus/<sha16>/` would be one mod with subfolders), its files at `files/skins/<key>/skin.dat` and `files/skins/<key>/partner.dat` (each install its own disc path, so two skins never collide in the overlay). `<key>` is 16 lowercase hex digits:
- without a partner: the first 16 hex digits of the main file's SHA-256 (the `sk1-` short form's digits);
- with a partner: the first 16 hex digits of SHA-256 over the raw 64 bytes `main_sha256 || partner_sha256` (the two 32-byte digests concatenated, main first; not their hex text). The same main file with another partner file is then its own install, never a replacement.

**A5b. Partner pairing never guesses (Dec 12, second round).** Installing a Nucleus post: a Popo / Zelda costume file pairs with the post's Nana / Sheik file of the same colour slot when that slot has exactly one main and one partner file. With more than one of either, it pairs only with the one partner whose file-name stem is exactly its own (the base name without extensions and without the leading costume code, case-insensitive: "PlPpOr Jessie.dat" and "PlNnAq Jessie.dat" both give "jessie"). Otherwise nothing installs for that costume, logged as `skins: ... stays retail: partner ambiguous`.

**A6. Numbering.** The plan's numbering stands. Task 5 (Nucleus costume installs go to skins_host) goes ahead; the render map for `clip` / `play --replay` is Task 6 (`--skins`, alias `--skin-map`).

**A7. Report and approved-list contracts (desktop, Dec 12).** Verbatim from overview §1 and §4 with A1 applied, as the desktop sent them. Where this and Tasks 8-10 disagree, this wins.

§1 REPORT. `POST /ladder/api/skins/report`, with the ladder bearer token. Sent at Game Start by the ladder worker thread, only in a ladder set, and only for the local player's port when the shown costume is a shareable sourced skin. Body:

```json
{"v":1,"set_id":4182,"game_no":2,"game_key":"m:<match_id>#2:1a2b3c4d","port":1,"character":12,"colour":0,
 "skin":{"nucleus_mod":12816,"nucleus_file":7271,"sha256":"<64 hex>","partner_file":null,"partner_sha256":null}}
```

- `port` is 1-based; `character` is the external id; `colour` is the retail costume on the Slippi wire (the skin's `like`).
- `partner_file` and `partner_sha256` are both null or both set (A1).
- `game_key` (amended Dec 12, the desktop's call): the client sends `m:{match_id}#{game_number}:{seed:08x}` when the game has a match id and a game number, else `s:{seed:08x}:{stage}:{char_lower_port}:{char_higher_port}` (the characters by lower, then higher port). The site's own `ladder::ingest::game_key` stays as it is (it is the ingest identity, whose s-form orders the characters by set side A/B); when matching a report, the site also computes the port-ordered s-form, and it adds its own test vectors.
- A7 test vectors (the engine's, `skin_report::tests::game_key_matches_site_vectors`):
  - m-form: match id `mode.ranked-2026-12-12T03:04:05.06-0`, game 2, seed `0x1a2b3c4d`, stage 31, ports 1 / 2 with characters 2 / 20 -> `m:mode.ranked-2026-12-12T03:04:05.06-0#2:1a2b3c4d`
  - s-form: no match id, seed `0x00c0ffee`, stage 8, port 1 character 2, port 4 character 20 -> `s:00c0ffee:8:2:20`
  - s-form with the ports given the other way round (port 4 character 20 first, port 1 character 2 second; a game number but no match id) -> `s:00c0ffee:8:2:20`
- Answers: 204; 400 `bad_report`; 403 `not_your_set`; 429 rate. Retry rule: 204 done; other 4xx drop and log one line; 429, 5xx and offline retry with backoff, honouring Retry-After when present, giving up when the set ends. Never block the game thread.
- The site trusts the port only after ingest proves that port's connect code is the reporter's.

§4 APPROVED LIST. `GET /ladder/api/skins/approved`, public, cached 300 s:

```json
{"v":1,"list_version":7,"skins":[{"nucleus_mod":12816,"nucleus_file":7271,"sha256":"<64 hex>","partner_file":null,"partner_sha256":null,"character":12,"colour":0,"title":"...","author":"...","page_url":"https://ssbmnucleus.net/post/...","seed":true}]}
```

- Clients install `seed: true` entries on first launch, and new seeds when `list_version` goes up.
- The exchange uses the whole list to decide whether a fetch is allowed.
- The box pre-warms the whole list.

Laptop notes on A7 (Dec 12), for the desktop to confirm:
- Settled (desktop, Dec 12): the site's `game_key` orders its s-form by set side (ingest.rs:119-123, upload.rs:495); the client keeps the port order above and the site matches reports on both forms.
- The site had no unit tests for `game_key` (no `m:` / `s:` literals in its crates at site-download); the vectors above are the engine's.
