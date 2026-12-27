#!/usr/bin/env python3
"""page_check.sh's frame-time check: page_frames.py RUN.log PROFILE_DIR SLACK_MS. Exit 1 when one of its rules fails.

The run is the plain main menu first, then the page (MELEE_NUCLEUS_PERF starts with the page's first visit, so its lines
are the page's alone). The profile (MELEE_PROFILE=1, notes/profiling.md) has a row per frame. A frame's work is its
interval without the pacing sleep and the wait on the display, which no game code can shorten or stretch."""
import csv
import glob
import re
import sys

log, prof, slack = sys.argv[1], sys.argv[2], float(sys.argv[3])
fail = 0


def rule(good, text):
    global fail
    print(("ok   " if good else "FAIL ") + text)
    fail |= not good


text = open(log, encoding="utf-8", errors="replace").read()
pump = [tuple(map(float, m)) for m in re.findall(r"game-thread pump p50 ([\d.]+) p99 ([\d.]+) max ([\d.]+) us", text)]
if pump:
    p99 = max(p[1] for p in pump)
    rule(p99 < 1000, f"pump: p99 {p99:.1f} us, max {max(p[2] for p in pump):.1f} us ({len(pump)} x 600 frames)")
else:
    rule(False, "no pump times in the log")

files = glob.glob(prof + "/profile-*.csv")
rows = [r for r in csv.DictReader(open(files[0], newline="")) if r["scene"].startswith("menu")] if files else []
MENU, PAGE = (60, 1000), 1240  # frames of the menu scene: the plain menu; from here the page
if len(rows) < PAGE + 1800:
    rule(False, f"the profile has {len(rows)} menu frames, too few")
    sys.exit(1)


def p99(v):
    return sorted(v)[len(v) * 99 // 100]


def times(part):
    iv = [float(r["interval_ms"]) for r in part]
    return iv, [t - float(r["pacing_sleep_ms"]) - float(r["display_wait_ms"]) for t, r in zip(iv, part)]


need = (len(rows) - PAGE) // 600
rule(len(pump) >= need and "nucleus page: closed" not in text, f"the page stayed open and timed: {len(pump)} pump lines, want {need}")
(menu, menu_work), (page, page_work) = times(rows[MENU[0]:MENU[1]]), times(rows[PAGE:])
limit = 16.7 + max(0.0, p99(menu) - 16.7) + slack
rule(p99(page) <= limit, f"frame interval p99: page {p99(page):.2f} ms, plain menu {p99(menu):.2f} ms (limit {limit:.2f}); max {max(page):.1f} / {max(menu):.1f}")
rule(max(page_work) < 16, f"work in one frame: page p99 {p99(page_work):.2f} ms, max {max(page_work):.1f} ms; plain menu {p99(menu_work):.2f} / {max(menu_work):.1f}")
busy = sum(float(r["sys_cpu_pct"] or 0) for r in rows) / len(rows)
print(f"     this PC was {busy:.0f}% busy" + (": NOT QUIET, run it again before believing a failure" if busy > 70 else ""))
sys.exit(fail)
