#!/bin/bash
# ours <-> ours: short Slippi-protocol netplay games between two copies of our build on loopback (scripted pads,
# 40 ms each way so the session rolls back), each recording its .slp, the host also serving the Slippi broadcast,
# which a third copy watches and captures. Per game it checks:
#   - no desync: both peers' per-frame checksums agree (the netplay compare, and their --out CSVs row for row);
#   - both .slp files pass `melee slpconform` (the host's also against the captured broadcast);
#   - the two players' files agree frame by frame (`slpconform --pair`).
# usage: ours_ours.sh OUTDIR [GAMES (1-3, default 3)] [BASEPORT]      EXE = the melee.exe to test
# Results: OUTDIR/results.tsv (one row per game), OUTDIR/conform.tsv (every rule of every file).
. "$(dirname "${BASH_SOURCE[0]}")/common.sh"
O=$1; G=${2:-3}; P=${3:-$((20000 + RANDOM % 9000 * 2))}; mkdir -p "$O"
[ -n "${GW_ISO_VANILLA:-}" ] || { echo "xclient: no disc (GW_ISO_VANILLA)"; exit 2; }
printf 'game\tstage\thost_rc\tguest_rc\tdesyncs\tchecksums\tconform_host\tconform_guest\tagree\tstream\n' > "$O/results.tsv"
rc=0; n=0
# name stage(ext) host-char guest-char padgen-seed (Fox 2, Marth 9, Sheik 19, Falco 20)
while read -r name st ch cg seed; do
  n=$((n + 1)); [ $n -gt "$G" ] && break
  d="$O/$name"; mkdir -p "$d"; sp=$((P + 2))
  common=(slippi-netplay --stage "$st" --lag-ms 40 --padgen "$seed" --frames "$frames" --slp-ids "$ids")
  export MELEE_SLIPPI_MATCH_ID="mode.direct-xclient-$name"   # a fake session id: exercises the 3.14.0 fields
  MELEE_WINDOW_TITLE="xclient:$name:host" "$B" "${common[@]}" --host --port $P --peer 127.0.0.1:$((P+1)) --char "$ch" \
    --out "$d/h.csv" --slp "$d/h.slp" --spectator-port $sp > "$d/h.log" 2>&1 < /dev/null & hp=$!
  MELEE_WINDOW_TITLE="xclient:$name:watch" "$B" slp-spectate --connect 127.0.0.1:$sp --out "$d/s.slp" --capture "$d/s.jsonl" \
    --games 1 --seconds 300 > "$d/s.log" 2>&1 < /dev/null & wp=$!
  MELEE_WINDOW_TITLE="xclient:$name:guest" "$B" "${common[@]}" --join --port $((P+1)) --peer 127.0.0.1:$P --char "$cg" \
    --out "$d/g.csv" --slp "$d/g.slp" > "$d/g.log" 2>&1 < /dev/null; grc=$?
  wait $hp; hrc=$?; wait $wp
  P=$((P + 4))
  "$B" slpconform --iso "$GW_ISO_VANILLA" --tsv "$O/conform.tsv" --stream "$d/s.jsonl" "$d/h.slp" > "$d/conform-h.txt" 2>&1
  "$B" slpconform --iso "$GW_ISO_VANILLA" --tsv "$O/conform.tsv" "$d/g.slp" > "$d/conform-g.txt" 2>&1
  "$B" slpconform --tsv "$O/conform.tsv" --pair "$d/h.slp" "$d/g.slp" --checksums "$d/h.csv" "$d/g.csv" > "$d/pair.txt" 2>&1
  ds=$(( $(desyncs "$d/h.log") + $(desyncs "$d/g.log") ))
  ck=$(grep -aE 'PASS|FAIL' "$d/pair.txt" | grep -a 'pair.checksums' | awk '{print $1}')
  ag=$(grep -aE 'PASS|FAIL' "$d/pair.txt" | grep -a 'pair.agree' | awk '{print $1}')
  sr=$(grep -a 'stream.reassembly' "$d/conform-h.txt" | awk '{print $1}')
  row="$name	$st	$hrc	$grc	$ds	${ck:-none}	$(verdict "$d/conform-h.txt")	$(verdict "$d/conform-g.txt")	${ag:-none}	${sr:-none}"
  printf '%s\n' "$row" >> "$O/results.tsv"; echo "xclient $row"
  case "$row" in *FAIL*|*none*) rc=1 ;; esac
  [ "$hrc" = 0 ] && [ "$grc" = 0 ] && [ "$ds" = 0 ] || rc=1
done <<'CASES'
bf 31 2 20 21
fd 32 9 19 22
ys 8 20 2 23
CASES
echo "xclient ours-ours: $([ $rc = 0 ] && echo PASS || echo FAIL)"
exit $rc
