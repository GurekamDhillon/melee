#!/bin/bash
# The LAN leg: ours on the desktop <-> ours on the laptop over the home LAN (owner-run; see LAN.md). Run it on both
# machines at once, each naming the other's LAN address:
#   desktop:  bash lan.sh host  <laptop LAN IP>  [GAMES]
#   laptop:   bash lan.sh guest <desktop LAN IP> [GAMES]
# The exe is copied to one fixed path per machine first (XCLIENT_LAN_BIN; Windows: E:/Projects/Melee Workspace/_build/lan/
# melee.exe), so the Windows firewall asks once for that path and never again. Only private LAN addresses are taken
# (10/8, 172.16/12, 192.168/16): a tailnet (100.64/10, the Tailscale range) or public address is refused, as is loopback.
# Results: one row per game appended to XCLIENT_LAN_TSV (default <fixed dir>/lan-results.tsv) on each machine.
. "$(dirname "${BASH_SOURCE[0]}")/common.sh"
role=${1:?host|guest}; peer=${2:?the LAN IP of the other machine}; G=${3:-3}
case "$role" in host|guest) ;; *) echo "lan: role must be host or guest"; exit 2 ;; esac
# private IPv4 only
ok=0
IFS=. read -r a b c e <<< "$peer"
for x in "$a" "$b" "$c" "$e"; do [[ "$x" =~ ^[0-9]+$ ]] && [ "$x" -le 255 ] || { echo "lan: $peer is not an IPv4 address"; exit 2; }; done
[ "$a" = 10 ] && ok=1
[ "$a" = 172 ] && [ "$b" -ge 16 ] && [ "$b" -le 31 ] && ok=1
[ "$a" = 192 ] && [ "$b" = 168 ] && ok=1
if [ "$a" = 100 ] && [ "$b" -ge 64 ] && [ "$b" -le 127 ]; then echo "lan: $peer is a tailnet (100.64/10) address: refused, use the LAN address"; exit 2; fi
[ $ok = 1 ] || { echo "lan: $peer is not a private LAN address (10/8, 172.16/12, 192.168/16): refused"; exit 2; }
# fixed exe path (one firewall prompt per machine, ever)
case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) win=1 ;; *) win=0 ;; esac
if [ $win = 1 ]; then fixed="${XCLIENT_LAN_BIN:-E:/Projects/Melee Workspace/_build/lan/melee.exe}"; else fixed="${XCLIENT_LAN_BIN:-$HOME/melee-lan/melee}"; fi
mkdir -p "$(dirname "$fixed")"
if [ "$B" != "$fixed" ]; then cp -f "$B" "$fixed" || { echo "lan: could not copy $B to $fixed"; exit 2; }; fi
B="$fixed"; dir="$(dirname "$fixed")"
tsv="${XCLIENT_LAN_TSV:-$dir/lan-results.tsv}"
[ -s "$tsv" ] || printf 'when\tmachine\trole\tpeer\tgame\trc\tdesyncs\tframes\trollbacks\tping_us\tconform\tslp\n' > "$tsv"
# our own LAN address the peer must reach: bind to it (direct_bind_ip follows the peer's route)
port=${XCLIENT_LAN_PORT:-51600}
mine=$port; theirs=$((port + 1)); [ "$role" = guest ] && { mine=$((port + 1)); theirs=$port; }
flag=--host; [ "$role" = guest ] && flag=--join
echo "lan: $role, this machine on UDP $mine, peer $peer:$theirs, $G game(s) of $frames frames; exe $B"
rc=0
for n in $(seq 1 "$G"); do
  out="$dir/lan-$(date +%Y%m%d-%H%M%S)-g$n"; mkdir -p "$out"
  seed=$((40 + n)); stage=$([ $((n % 2)) = 1 ] && echo 31 || echo 32)
  MELEE_WINDOW_TITLE="xclient:lan:$role:g$n" "$B" slippi-netplay $flag --port $mine --peer "$peer:$theirs" \
    --stage $stage --char $([ "$role" = host ] && echo 2 || echo 20) --padgen $seed --frames "$frames" --slp-ids "$ids" \
    --max-seconds 180 --out "$out/checksums.csv" --slp "$out/game.slp" > "$out/netplay.log" 2>&1 < /dev/null
  r=$?
  "$B" slpconform ${GW_ISO_VANILLA:+--iso "$GW_ISO_VANILLA"} "$out/game.slp" > "$out/conform.txt" 2>&1
  line=$(grep -a 'final checksums' "$out/netplay.log" | tail -n 1)
  fr=$(echo "$line" | grep -oE 'online frames 1\.\.[0-9]+' | grep -oE '[0-9]+$')
  rb=$(echo "$line" | grep -oE 'rollbacks [0-9]+' | grep -oE '[0-9]+')
  pg=$(echo "$line" | grep -oE 'ping [0-9]+ us' | grep -oE '[0-9]+' | head -n 1)
  row="$(date -Iseconds)	$(hostname)	$role	$peer	$n	$r	$(desyncs "$out/netplay.log")	${fr:-0}	${rb:-}	${pg:-}	$(verdict "$out/conform.txt")	$out/game.slp"
  printf '%s\n' "$row" >> "$tsv"; echo "lan: game $n: rc $r, desyncs $(desyncs "$out/netplay.log"), conform $(verdict "$out/conform.txt")"
  [ $r = 0 ] || rc=1
done
echo "lan: results in $tsv (compare the two machines' checksums.csv with: melee slpconform --checksums A.csv B.csv --pair A.slp B.slp)"
exit $rc
