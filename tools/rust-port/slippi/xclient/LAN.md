# LAN leg: ours on the desktop <-> ours on the laptop

Owner-run. Agents do not run it: it crosses the home network and Windows asks for firewall approval the first time.
The script is `lan.sh` in this folder; it plays short Slippi-protocol netplay games between the two machines with
generated pads (no controller needed), records each side's `.slp` and checksums, runs `melee slpconform` on the file,
and appends one row per game to a TSV.

## Before

- [ ] Both machines have the same build of `melee` (same commit). The desktop uses its Windows exe, the laptop its
      Linux binary. Point `EXE` at it, or the script takes `build/cargo/fast/melee(.exe)` of the checkout.
- [ ] Both have the vanilla disc in `.env` (`GW_ISO_VANILLA`).
- [ ] Find each machine's **LAN** address (desktop: `ipconfig`, the Wi-Fi/Ethernet IPv4; laptop: `ip -4 addr`).
      It starts with `192.168.`, `10.` or `172.16-31.`. A `100.x` address is the tailnet: the script refuses it.
- [ ] Nobody is playing on the desktop (it is a 3-minute run per game at most; the games are 15 s each).

## Run

Start both within about 30 seconds of each other (the first one waits for the other):

```
desktop (Git Bash):  bash tools/rust-port/slippi/xclient/lan.sh host  <laptop LAN IP>
laptop:              bash tools/rust-port/slippi/xclient/lan.sh guest <desktop LAN IP>
```

Optional third argument: number of games (default 3). `XCLIENT_LAN_PORT` changes the UDP ports (default 51600 on the
desktop, 51601 on the laptop).

- [ ] **First run only, desktop:** Windows shows "Allow melee.exe on networks?" for
      `E:\Projects\Melee Workspace\_build\lan\melee.exe`. Tick **Private networks** and Allow. The script always copies
      the exe to that one path, so this is asked once, not per build.
- [ ] Laptop: if a firewall is on (`ufw status`), allow UDP 51600-51601 from the desktop's address once.

## After

Each machine prints one line per game and keeps everything under its fixed folder:

| machine | results |
|---|---|
| desktop | `E:\Projects\Melee Workspace\_build\lan\lan-results.tsv`, one `lan-<time>-g<n>\` folder per game |
| laptop | `~/melee-lan/lan-results.tsv`, one `lan-<time>-g<n>/` folder per game |

TSV columns: `when machine role peer game rc desyncs frames rollbacks ping_us conform slp`.

- [ ] Every row: `rc` 0, `desyncs` 0, `frames` 900, `conform` PASS.
- [ ] Hand both TSVs and the game folders' `checksums.csv` + `game.slp` to the agent (tailcat drop box). It runs
      `melee slpconform --pair desktop.slp laptop.slp --checksums desktop.csv laptop.csv` per game: the two players'
      files must agree frame by frame and the checksums row for row.

## If it fails

- `rc` 1 and `frames` well under 900 on both: the link never came up. Check the address (LAN, not tailnet), that the
  firewall prompt was allowed, and that both started within the timeout.
- `desyncs` > 0: keep both folders as they are; that is the finding.
