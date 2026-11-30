"""orphans.json narrowed (round 2, pass 1): per-kind unions keep only writers in the reader's TU; Fighter_MotionVars
keeps mv.co pairs and same-TU writers.

  python3 tools/rust-port/unionaudit/orphans_tu.py <out>/orphans.json
"""
import json,sys
rows=json.load(open(sys.argv[1]))
PK={"GroundVars","Item_ItemVars","Fighter_FighterVars","ItemSpecialAttributes"}
f=lambda L:{x.split('@')[1] for x in L}
for r in rows:
    rf=f(r['readers'])
    sp=[s for s in r['srcs'] if not s['same_native']]
    if r['union'] in PK:
        sp=[s for s in sp if f(s['writers'])&rf]
    elif r['union']=="Fighter_MotionVars":
        v=r['leaf'].split('.')[0]
        sp=[s for s in sp if s['leaf'].split('.')[0]=='co' or v=='co' or f(s['writers'])&rf]
    if not sp: continue
    ok=[s for s in r['srcs'] if s['same_native'] and (r['union'] not in PK or f(s['writers'])&rf)]
    print(f"{r['union']} {r['leaf']} gc={r['gc']:#x} nat={r['nat']:#x} R={','.join(r['readers'])[:300]}")
    for s in sp: print(f"     SPLIT<- {s['leaf']} nat={s['nat']:#x} W={','.join(x.split('@')[0] for x in s['writers'])[:200]}")
    for s in ok[:3]: print(f"     same <- {s['leaf']} W={','.join(x.split('@')[0] for x in s['writers'])[:120]}")
