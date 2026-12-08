#!/bin/bash
# A bracket set's procedure end to end (scratch/bracket-strikes-plan.md G10): two of our clients play a Bo3 bracket set
# on a local site, loopback only (the site repo's `ladder_game_demo` example, the mock matchmaker; nothing real).
#   guided:   both clients on the procedure: blind declaration, the coin, strikes 1-2-1 on the stage select, lock-in by
#             itself, the match (MELEE_SLIPPI_TEST_STOCKS=1, a 1-stock event), then ban, pick with the stage clause,
#             winner's then loser's declaration, until the set is over.
#   skip1:    guided, the first mover lets its first strike time out (the site strikes at random: "Time's up").
#   skip2:    guided, the first mover lets both its strikes time out (two missed turns: the set waits for it, and its
#             client's next poll brings it back at once).
#   fallback: side b announces no bracket features (MELEE_NP_TEST_FEATURES=0): both selects say "Continue on melee.rs",
#             bracket_web_moves.py plays both set pages, the chooser locks in with the site's stage by itself.
# usage:
#   menu_bracket_procedure.sh prep OUT SCENARIO   (the demo listening on $PORT, default 43570; the mock MM on $MM_PORT)
#       a fresh bracket set, both sides' account files, pad scripts, and sides.env (each side's MELEE_* environment);
#       start each side with `play --iso <disc> --skip-intro --slippi-menus on --slp auto --max-frames 45000` and its env
#       (agents: gdws run_game, net loopback).
#   menu_bracket_procedure.sh check OUT LOG_A LOG_B
#       PASS / FAIL: each .slp's stage and fighters are the site's chosen stage and declared fighters (the clients' last
#       `ready` per game), the site counted every game played, no procedure log line between a match's start and its
#       end, no desync and no fight tick over 16 ms.
# The demo: (in the site repo, WSL) cargo run -p autobracket-server --example ladder_game_demo 43570
set -u
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
P=${PORT:-43570}; MM=${MM_PORT:-43170}
cmd=$1; O=$2; shift 2
api() { curl -s -m 15 -H "Authorization: Bearer $(python -I -c "import json,sys;print(json.load(open(sys.argv[1]))['access_token'])" "$O/acct-$1/ladder-account.json")" "http://127.0.0.1:$P$2"; }
case $cmd in
prep)
  sc=${1:-guided}; mkdir -p "$O"
  curl -s "http://127.0.0.1:$P/demo-game/bracket?code=1&stocks=1" > "$O/bracket.json" || { echo "no demo on $P"; exit 1; }
  for s in a:game-player-1 b:stock-player-2; do n=${s%%:*}; mkdir -p "$O/acct-$n" "$O/slp-$n"
    curl -s "http://127.0.0.1:$P/demo-game/token?sub=${s#*:}&secs=7200" | python -I -c "
import json,sys,time
j=json.load(sys.stdin); print(json.dumps({k:j[k] for k in ('refresh_token','access_token','id_token')} | {'expires_at':int(time.time())+j['expires_in']}))" > "$O/acct-$n/ladder-account.json"; done
  set_id=$(api a /ladder/api/queue | python -I -c "import json,sys;print(json.load(sys.stdin)['set_id'])")
  fm=$(api a "/ladder/api/sets/$set_id/procedure?wait=0" | python -I -c "import json,sys;print(json.load(sys.stdin)['first_mover'])")
  a1=0; [ "$fm" = me ] && a1=1
  skip=0; [ $sc = skip1 ] && skip=1; [ $sc = skip2 ] && skip=2
  fb=; [ $sc = fallback ] && fb=--fallback
  python -I "$here/bracket_scripts.py" "$O" a $a1 --skip-strikes $((a1 * skip)) $fb
  python -I "$here/bracket_scripts.py" "$O" b $((1 - a1)) --skip-strikes $(((1 - a1) * skip)) $fb
  : > "$O/sides.env"
  for s in a:MAPL#001:0 b:BBBB#002:1; do IFS=: read n code k <<< "$s"
    { echo "[$n]"; echo "MELEE_RETAIL_FIRST=1 MELEE_CARD=0 MELEE_PAD_SCRIPT=$O/$n-g1.txt MELEE_SLIPPI_SET_PAD_SCRIPT_G2=$O/$n-g2.txt"
      echo "MELEE_SLIPPI_SET_PAD_SCRIPT_G3=$O/$n-g3.txt MELEE_SLIPPI_MM_URL=ws://127.0.0.1:$MM/v1/queue MELEE_SLIPPI_NP_PORT=$((MM + 100 + k))"
      echo "MELEE_SLIPPI_TEST_CODE=$code MELEE_SLIPPI_NP_PADGEN=7 MELEE_SLIPPI_TEST_STOCKS=1 MELEE_SLIPPI_NP_MAX_SECONDS=300"
      echo "MELEE_SLP_DIR=$O/slp-$n MELEE_LADDER_ACCOUNT=$O/acct-$n/ladder-account.json MELEE_LADDER_ISSUER=http://127.0.0.1:$P"
      echo "MELEE_LADDER_CLIENT_ID=native-test MELEE_LADDER_API_LOOPBACK=$P MELEE_LADDER_NO_BROWSER=1"
      [ $sc = fallback ] && [ $n = b ] && echo "MELEE_NP_TEST_FEATURES=0"; } >> "$O/sides.env"; done
  if [ $sc = fallback ]; then
    # the fighters the pad scripts choose (a: the cursor's, b: one to the right) are what the pages declare
    nohup python -I "$here/bracket_web_moves.py" $P $set_id "$O/acct-a/ladder-account.json" 20 "$O/acct-b/ladder-account.json" 14 900 > "$O/web.log" 2>&1 &
    echo "web pages: pid $!"
  fi
  echo "set $set_id, scenario $sc, first mover $([ $a1 = 1 ] && echo a || echo b)"
  ;;
check)
  la=$1; lb=$2; fail=0; bad() { echo "FAIL: $*"; fail=1; }
  # the stage and the fighters each game was locked in for (the clients' last `ready` of each game)
  ready() { grep -E "ladder: procedure: set [0-9]+ rev [0-9]+ game [0-9]+ Ready" "$1" | sed -E 's/.* game ([0-9]+) Ready .*chosen Some\(([0-9]+)\) chars \[Id\(([0-9]+)\), Id\(([0-9]+)\)\].*/\1 \2 \3 \4/' | awk '{r[$1]=$0} END {for (g in r) print r[g]}' | sort -n; }
  ready "$la" > "$O/ready-a.txt"; ready "$lb" > "$O/ready-b.txt"
  # the fallback's pages: the site's ready states, from the page log
  [ -s "$O/ready-a.txt" ] || echo "(no guided ready lines: the fallback; stages from the site's games)"
  n=0
  for f in "$O"/slp-a/*.slp; do [ -e "$f" ] || continue; n=$((n + 1))
    read -r _ st chars <<< "$(python -I "$here/slp_start.py" "$f" | sed -E 's/^.* stage=([0-9]+) p1=([0-9]+) p2=([0-9]+).*/x \1 \2,\3/')"
    want=$(awk -v g=$n '$1 == g {print $2, $3 "," $4}' "$O/ready-a.txt")
    if [ -n "$want" ]; then
      ws=${want% *}; wc=${want#* }; a=${wc%,*}; b=${wc#*,}
      [ "$st" = "$ws" ] || bad "game $n: .slp stage $st, the site chose $ws"
      case "$chars" in "$a,$b"|"$b,$a") ;; *) bad "game $n: .slp fighters $chars, declared $a and $b" ;; esac
      echo "game $n: stage $st fighters $chars (site: stage $ws, declared $a / $b)"
    fi
  done
  [ $n -ge 2 ] || bad "fewer than 2 games played ($n)"
  st=$(curl -s "http://127.0.0.1:$P/demo-game/state")
  counted=$(echo "$st" | python -I -c "import json,sys;print(sum(1 for g in json.load(sys.stdin)['games'] if g[2]=='counted'))")
  echo "site: $counted counted of $n played; $(echo "$st" | python -I -c "import json,sys;print(json.load(sys.stdin)['sets'])")"
  [ "$counted" = "$n" ] || bad "the site counted $counted of $n games"
  for l in "$la" "$lb"; do
    awk '/Slippi match started/{m=1} m && /procedure/{print} /final checksums/{m=0}' "$l" | grep -q . && bad "a procedure line in a fight: $l"
    grep -E "final checksums" "$l" | grep -qvE " 0 HARD desyncs.* 0 of [0-9]+ ticks over 16 ms" && bad "a desync or a tick over 16 ms: $l"
  done
  grep -hE "procedure: (note|B8)|the set waits|front (guided|fallback)|Keep once" "$la" "$lb" | sort | uniq -c | sed 's/^/  /'
  if [ $fail = 0 ]; then echo PASS; exit 0; else echo FAIL; exit 1; fi
  ;;
esac
