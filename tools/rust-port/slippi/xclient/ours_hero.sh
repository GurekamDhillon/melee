#!/bin/bash
# ours <-> Melee Unlocked (Hero's native Source Port, never the static recomp) on loopback, over the Slippi netplay
# protocol with no matchmaking server. Not run by agents yet: gdws runs only a lane's own melee.exe, so this waits for
# a gdws route for a second exe or an owner run. Nothing in his repo is changed.
#
# His side (melee-unlocked >= 0.9.100, port/app/main.cpp; same flags in 1.0.7):
#   --online-test direct:<ck>   a Slippi Direct test match started without the menus
#   --local-peer 1:<port>:127.0.0.1:<our port>   peer index 1 (the guest); a local ticket replaces matchmaking
#                                                (slippi_net.cpp local_peer_ticket: isHost = index 0 = us)
#   --test-stage 31             Battlefield (his legal set: 2 3 8 28 31 32)
#   --headless --frames N --script F --replay-dir D --record-native   no window, scripted pads, .slp written
#   MELEE_NO_GC_ADAPTER=1, MELEE_TEST_SCRIPT_PAD_FRAMES=1 (the script's @match clock counts online frames)
# Our side: slippi-netplay --host on the paired port.
# Checks as ours_ours.sh: our log's desync count (his: "slippi: DESYNC" / "online: DESYNC" lines), both .slp through
# slpconform, the two files frame by frame (--pair). His checksums are not written as a CSV, so pair.checksums is not
# run; the netplay compare in our log covers every frame his side sent.
# usage: HERO_EXE=.../melee_source.exe [HERO_SCRIPT=.../port/scripts/online_bot.txt] ours_hero.sh OUTDIR [BASEPORT]
. "$(dirname "${BASH_SOURCE[0]}")/common.sh"
O=$1; P=${2:-$((20000 + RANDOM % 9000 * 2))}; mkdir -p "$O"
H="${HERO_EXE:?HERO_EXE: the Source Port melee_source.exe of Melee Unlocked, with Sys beside it}"
HS="${HERO_SCRIPT:-$(dirname "$H")/../../../port/scripts/online_bot.txt}"
[ -n "${GW_ISO_VANILLA:-}" ] || { echo "xclient: no disc (GW_ISO_VANILLA)"; exit 2; }
d="$O/hero-bf"; mkdir -p "$d/replays" "$d/home/appdata" "$d/home/localappdata" "$d/user" "$d/cards"
MELEE_WINDOW_TITLE="xclient:hero:ours-host" "$B" slippi-netplay --host --port $P --peer 127.0.0.1:$((P+1)) --stage 31 \
  --char 2 --padgen 21 --frames "$frames" --slp-ids "$ids" --out "$d/h.csv" --slp "$d/h.slp" > "$d/h.log" 2>&1 < /dev/null & hp=$!
APPDATA="$d/home/appdata" LOCALAPPDATA="$d/home/localappdata" MELEE_NO_GC_ADAPTER=1 MELEE_TEST_SCRIPT_PAD_FRAMES=1 \
  "$H" --iso "$GW_ISO_VANILLA" --headless --volume 0 --no-music --settings-path "$d/settings.ini" --user-dir "$d/user" \
  --card-dir "$d/cards" --replay-dir "$d/replays" --log-file "$d/hero.log" --frames $((frames + 600)) \
  --online-test direct:20 --local-peer 1:$((P+1)):127.0.0.1:$P --test-stage 31 --script "$HS" --record-native \
  > "$d/hero.out" 2>&1 < /dev/null; xrc=$?
wait $hp; hrc=$?
hs=$(ls -t "$d"/replays/*.slp 2>/dev/null | head -n 1)
"$B" slpconform --iso "$GW_ISO_VANILLA" --tsv "$O/conform.tsv" "$d/h.slp" ${hs:+"$hs"} > "$d/conform.txt" 2>&1
[ -n "$hs" ] && "$B" slpconform --tsv "$O/conform.tsv" --pair "$d/h.slp" "$hs" > "$d/pair.txt" 2>&1
hd=$(grep -acE 'slippi: DESYNC|online: DESYNC' "$d/hero.log" "$d/hero.out" 2>/dev/null | awk -F: '{s+=$NF} END{print s+0}')
row="hero-bf	ours_rc=$hrc	hero_rc=$xrc	desyncs_ours=$(desyncs "$d/h.log")	desyncs_hero=$hd	hero_slp=${hs:+yes}	conform=$(verdict "$d/conform.txt")	agree=$(grep -a 'pair.agree' "$d/pair.txt" 2>/dev/null | awk '{print $1}')"
printf '%s\n' "$row" | tee -a "$O/results.tsv"
case "$row" in *FAIL*|*"hero_slp=	"*) exit 1 ;; esac
[ "$hrc" = 0 ] && [ "$xrc" = 0 ] && [ "$hd" = 0 ]
