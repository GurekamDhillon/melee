# One loopback online match's own .slp (own_slp_check.sh): what Slippi Dolphin would have recorded, and what the engine's
# playback of it gives. Usage: own_slp_check.py DIR (h.slp g.slp h.csv h.log h.slpcheck g.slpcheck h.slc from the script)
# - Game Start: major scene 8, seed = the match's rng_offset (SendGameInfo runs after InitOnlinePlay), the online rules
#   InitOnlinePlay writes, the fake test identities as SendGameInfo writes them (Shift-JIS, '#' as 81 94);
# - frames: the first is -123, the scene's first tick, whose Frame Start seed is SyncRNG's for global frame 0;
# - playback: slpcheck matches both peers' files and arms their recorded gameplay codes;
# - the live match's finalised checksums (online frame f) equal the playback's at Slippi frame f - 124.
import os, re, struct, sys

D = sys.argv[1]
NAMES = (b'Tester One', b'Tester Two')
CODES = (b'TST\x81\x94123', b'FAK\x81\x94456')
bad = []


def fmix32(h):
    M = 0xFFFFFFFF
    h ^= h >> 16; h = (h * 0x85EBCA6B) & M; h ^= h >> 13; h = (h * 0xC2B2AE35) & M
    return h ^ (h >> 16)


def events(path):
    d = open(path, 'rb').read()
    i = d.index(b'raw[$U#l') + 8
    n = struct.unpack('>I', d[i:i + 4])[0]
    raw = d[i + 4:i + 4 + n]
    sz = {raw[2 + 3 * k]: struct.unpack('>H', raw[3 + 3 * k:5 + 3 * k])[0] for k in range((raw[1] - 1) // 3)}
    p, ev = 1 + raw[1], []
    while p < len(raw):
        s = sz[raw[p]]
        ev.append(raw[p:p + 1 + s])
        p += 1 + s
    return ev, d[i + 4 + n:]


log = open(f'{D}/h.log', encoding='utf-8', errors='replace').read()
m = re.search(r'rng_offset (0x[0-9a-fA-F]+)', log)
off = int(m.group(1), 16) if m else None
if off is None:
    bad.append('no rng_offset in the host log')
for who in ('h', 'g'):
    ev, meta = events(f'{D}/{who}.slp')
    gs = next(e for e in ev if e[0] == 0x36)
    seed = struct.unpack('>I', gs[0x13D:0x141])[0]
    if gs[0x1A4] != 8:
        bad.append(f'{who}: major scene {gs[0x1A4]}, not 8 (online)')
    if off is not None and seed != off:
        bad.append(f'{who}: Game Start seed {seed:08x} != rng_offset {off:04x}')
    b = 5
    if gs[b + 1] & 1 != 1 or gs[b + 9] != 1 or gs[b + 0x20:b + 0x28] != bytes.fromhex('fffffff80000000f'):
        bad.append(f'{who}: Game Start lacks the online rules (friendly fire, +0x9, item mask)')
    for k in range(2):
        o = b + 0x60 + 0x24 * k
        if (gs[o + 4], gs[o + 5], gs[o + 0xF]) != (0, k, 1):
            bad.append(f'{who}: player {k + 1} slot/spawn/cpu level {gs[o + 4]}/{gs[o + 5]}/{gs[o + 0xF]}, not 0/{k}/1')
        name, code = gs[0x1A5 + 31 * k:0x1A5 + 31 * (k + 1)], gs[0x221 + 10 * k:0x221 + 10 * (k + 1)]
        if name.rstrip(b'\0') != NAMES[k] or code.rstrip(b'\0') != CODES[k]:
            bad.append(f'{who}: player {k + 1} display name / connect code not written as SendGameInfo writes them')
        if NAMES[k] not in meta or CODES[k].replace(b'\x81\x94', b'#') not in meta:
            bad.append(f'{who}: metadata names.netplay / names.code missing for player {k + 1}')
    fs = [e for e in ev if e[0] == 0x3A]
    f0 = struct.unpack('>i', fs[0][1:5])[0]
    s0 = struct.unpack('>I', fs[0][5:9])[0]
    if f0 != -123:
        bad.append(f'{who}: first frame {f0}, not -123')
    if off is not None and s0 != fmix32(off):
        bad.append(f'{who}: frame {f0} seed {s0:08x} is not SyncRNG global frame 0 ({fmix32(off):08x})')
    out = open(f'{D}/{who}.slpcheck', encoding='utf-8', errors='replace').read()
    st = re.search(r'SLPCHECK \S+ (\S+) .*?compared (\d+) fighter-frames', out)
    if not st or st.group(1) != 'match' or int(st.group(2)) < 2 * (int(os.environ.get('OWN_SLP_FRAMES', '900')) - 10):
        line = next((l for l in out.splitlines() if l.startswith('SLPCHECK')), 'no SLPCHECK line')
        bad.append(f'{who}: playback: {line}')
    if 'replay gameplay codes (gameplayCodes)' not in out:
        bad.append(f'{who}: playback did not arm the recorded gameplay codes')
live = {int(l.split(',')[0]): l.split(',')[1].strip().upper() for l in open(f'{D}/h.csv').read().split()[1:]}
play = {}
for l in open(f'{D}/h.slc').read().splitlines():
    f = l.split()
    play[int(f[0])] = f[1].upper()
both = [of for of in sorted(live) if of - 124 in play]
diff = [of for of in both if live[of] != play[of - 124]]
if len(both) < int(os.environ.get('OWN_SLP_FRAMES', '900')) - 10:  # the whole scripted match, never a cut-short one
    bad.append(f'live finals vs playback: only {len(both)} frames in common')
if diff:
    bad.append(f'live finals vs playback: {len(diff)} of {len(both)} differ, first online frame {diff[0]} (Slippi {diff[0] - 124})')
print(f'own-slp {D.rstrip("/").split("/")[-1]}: rng_offset {off if off is None else hex(off)}, live/playback checksums compared {len(both)}: ' + ('OK' if not bad else 'FAIL'))
for b in bad:
    print('  ' + b)
sys.exit(1 if bad else 0)
