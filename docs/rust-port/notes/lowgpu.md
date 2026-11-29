# Low-end GPU measurement (Job N, 2026-11-28): Iris Xe, with an estimate for UHD 630

**Machine.** Laptop GD-Archy: i7-1370P, Intel Iris Xe (RPL-P, 96 EU), Mesa 26.2.5 anv (Vulkan), Hyprland/Wayland.
The Intel ICD was forced (`VK_DRIVER_FILES` / `VK_ICD_FILENAMES` = `intel_icd.json`). The log confirms
`Vulkan on Intel(R) Iris(R) Xe Graphics (RPL-P) (driver Mesa 26.2.5-arch1.1)`, present mode Immediate, frame latency 2,
swapchain `Rgb10a2Unorm`. Power profile: `performance`. No clocks were capped.

**Build.** port/lowgpu at ffbf1384a (gdws `fast` profile, default features). That commit is merged into rust-port at
72ed10fcf.

**Scenario.** `melee play --match fox/cpu9,falco/cpu9,<stage> --time-secs 300 --skip-intro --max-frames 3700 --widescreen
--windowed --window WxH --render-scale S --msaa M`. This is the cpu_fox_falco_dl fighters through the windowed play path,
rendered, about 60 s of fight per cell. Settings: vsync off, `MELEE_PROFILE=1` (the frame profiler's per-present CSV), the
watchdog-hidden window, and `MELEE_GPUCACHE` / `MESA_SHADER_CACHE_DIR` under `~/melee_out/lowgpu`. Both caches were
emptied for the cold cell. Stages: Dream Land N64 (28), Pokemon Stadium (3), and Fountain of Dreams (2, the heavy one:
about 3700 draws a frame against about 900 on DL/PS). Only the in-match frames are counted (the first is dropped).
Scripts are in `~/melee_out/lowgpu/{measure.sh,analyze.py}`. The raw CSVs are in `~/melee_out/lowgpu/cells/`.

**How the GPU time was measured.** The game paces itself at 60 Hz and runs 1 tick per present, so a normal run's
`interval` is about 16.67 ms and hides GPU headroom. To get the GPU's share, each cell (except the cold one) has a
`_sync` twin of about 26 s, run with **`MELEE_GPU_SYNC=1`**. That knob is new in ffbf1384a and is measurement-only: after
each present it waits (`device.poll(wait)`) for the GPU to finish the frame, and books the wait as `display_wait_ms`.
- The drain time is a lower bound for the GPU frame time, because the EFB pass is submitted during `draw`, so part of the
  GPU work overlaps the CPU's blit/present.
- Drain + CPU submit (prepare + draw + present) is an upper bound.

The normal runs keep CPU/GPU overlap (frame latency 2). There, frame time is about max(CPU, GPU), never the sum.

## Results (normal runs: frame time = present-to-present interval)

`busy` = interval minus the deliberate pacing sleep, i.e. the work in the frame. `>16.7` is about half of all frames even
when the game is perfectly smooth, because a 60 Hz cadence puts the intervals at 16.66 or 16.70 ms. **`>18` and
`busy>16.7` are the meaningful miss counts.** Load is the 1/5/15-min load average before and after the cell.

| cell | frames | mean | p50 | p99 | worst | >16.7 | >18 | >33 | busy>16.7 | busy mean | tick/tick | prep+draw | load before → after |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| DL 1080 s1 m1 **cold** | 3698 | 16.67 | 16.66 | 18.28 | 33.6 | 1690 | 70 | 1 | 1 | 3.20 | 1.09 | 1.83 | 2.62 → 2.06 |
| DL 1080 s1 m1 warm | 3698 | 16.67 | 16.67 | 17.69 | 36.6 | 1717 | 16 | 1 | 1 | 2.94 | 1.05 | 1.64 | 2.06 → 1.80 |
| DL 1080 s1 m4 | 3698 | 16.67 | 16.68 | 17.65 | 41.4 | 1765 | 19 | 1 | 2 | 3.09 | 1.10 | 1.71 | 2.21 → 1.48 |
| DL 1080 s2 m1 | 3698 | 16.67 | 16.67 | 17.65 | 36.8 | 1735 | 16 | 1 | 1 | 3.14 | 1.12 | 1.74 | 1.34 → 1.19 |
| DL 1080 s2 m4 † | 3684 | 16.73 | 16.66 | 19.70 | 88.6 | 1592 | 123 | 5 | 10 | 6.20 | 2.28 | 3.29 | 11.68 → 9.19 |
| DL 1080 auto(=3) m1 † | 3695 | 16.68 | 16.66 | 18.72 | 45.1 | 1515 | 109 | 3 | 4 | 4.40 | 1.51 | 2.43 | 9.50 → 5.68 |
| DL 1080 auto(=3) m4 † | 3614 | 17.05 | 16.66 | 27.17 | 159.0 | 1549 | 193 | 23 | 118 | 6.45 | 2.42 | 3.30 | 5.03 → 6.97 |
| DL **720** s1 m1 (floor) † | 3695 | 16.68 | 16.67 | 18.49 | 48.3 | 1684 | 59 | 2 | 3 | 3.79 | 1.38 | 2.06 | 8.01 → 5.06 |
| PS 1080 s2 m4 | 3697 | 16.67 | 16.66 | 18.43 | 48.2 | 1556 | 72 | 1 | 1 | 4.30 | 1.23 | 2.53 | 3.86 → 2.56 |
| PS 1080 auto(=3) m4 | 3696 | 16.68 | 16.66 | 18.05 | 73.1 | 1571 | 44 | 1 | 1 | 5.01 | 1.44 | 2.90 | 2.08 → 1.79 |
| PS **720** s1 m1 (floor) | 3698 | 16.67 | 16.68 | 17.83 | 33.7 | 1742 | 26 | 1 | 1 | 3.98 | 1.23 | 2.26 | 1.65 → 1.71 |
| FoD 1080 s2 m4 | 3697 | 16.67 | 16.66 | 19.05 | 47.7 | 1683 | 194 | 1 | 3 | 7.91 | 1.76 | 4.76 | 2.05 → 2.23 |

† These ran while another lane's cold cargo build (akcrash, -j 8) was going, at load about 5 to 16. Their CPU columns
(tick, prep+draw, busy) are inflated by roughly 1.5 to 2× against the quiet cells. Their GPU drain numbers (below) are
GPU-side and still usable. The first four DL cells were rerun at load below 3 after the matrix, and the table above
shows the reruns. The originals, at load 10 to 16, are kept as `cells/*__loaded`: same picture, CPU about 3× higher.

**Single worst frames.** In the quiet cells the lone 33 to 41 ms frames are pacing, not work: `busy` is small, and the
frame is about 13 ms of deliberate pacing sleep plus an overshoot (a hidden, unfocused window on Hyprland). The real
misses are `busy>16.7`, which is 1 or 2 a minute in every quiet cell.

### GPU share (the `_sync` twins)

| cell | GPU drain mean | p50 | p99 | drain + CPU submit mean | p99 |
|---|---|---|---|---|---|
| DL 720 s1 m1 | 3.21 | 2.75 | 7.42 | 4.88 | 9.76 |
| PS 720 s1 m1 | 3.86 | 5.03 | 5.71 | 6.06 | 9.30 |
| DL 1080 s1 m1 | 4.18 | 4.55 | 5.27 | 5.67 | 7.96 |
| DL 1080 s1 m4 | 4.87 | 5.30 | 11.92 | 6.42 | 13.59 |
| DL 1080 s2 m1 | 6.30 | 7.13 | 12.73 | 7.91 | 15.39 |
| PS 1080 s2 m4 | 8.45 | 9.45 | 15.42 | 10.85 | 18.42 |
| DL 1080 s2 m4 † | 8.49 | 9.12 | 14.69 | 12.62 | 19.14 |
| FoD 1080 s2 m4 | 9.29 | 10.15 | 16.12 | 14.16 | 21.54 |
| DL 1080 auto(=3) m1 † | 10.39 | 10.97 | 14.14 | 12.86 | 17.98 |
| PS 1080 auto(=3) m4 | 10.88 | 11.20 | 14.70 | 13.72 | 17.78 |
| DL 1080 auto(=3) m4 † | 10.95 | 10.95 | 19.79 | 14.55 | 24.70 |

**GPU- or CPU-bound on Iris Xe.** No cell is GPU-bound at 60 fps. Scale 3 + MSAA 4 is the first to touch the budget
(DL p99 drain about 20 ms, 23 frames over 33 ms, 118 busy>16.7, though under some load). The CPU side on the i7-1370P is
small: about 1.0 to 1.2 ms tick, 1.6 to 2.5 ms prepare + draw (FoD 4.8), 0.1 ms present, so about 3 to 8 ms per frame.
The GPU cost grows with render scale (1 → 2 → 3: about 4 → 6.3 → 10.4 ms on DL), and MSAA 4 adds about 0.5 to 2 ms
(more at higher scales). Even scale 1 has about 3 to 4 ms of fixed GPU cost (EFB pass, blit to a 1080p Rgb10a2
swapchain).

**First-use pipeline / shader compile.** In the cold run (empty gpucache and Mesa shader cache), 92 pipelines were
created in the first 10 s of the match, 89 of them in the first 3 s. Against the warm run (0 created): worst frame
24.8 ms (cold) vs 18 to 25 ms (warm) in the first 3 s, and 33.6 vs 36.6 ms in the first 10 s (both of those are the
pacing-overshoot frame above). Frames over 18 ms: 70 (cold) vs 16 (warm) in the whole minute, and 15 vs 9 in the first
10 s. `pipeline_ms` stays 0: creation does not block the game thread. **So cold-cache compiles cost a few extra
mildly late frames (≤ 25 ms) early in the first match, not visible hitches. The second run is smoother.** The loading
screen itself has 113 to 131 ms frames in both runs (outside fights, acceptable).

## UHD 630 estimate (ESTIMATE, not measured)

Assumption: Iris Xe RPL-P is about 2 to 2.5× a UHD 630 (24 EU Gen9.5). The GPU share above (drain mean as the low end,
drain + submit as the high end, and the same for p99) is scaled by 2 to 2.5×. The CPU side is not scaled. The friend's
CPU is unknown: an 8th/9th-gen i5/i7 desktop would be similar or a bit slower per thread, and about 3 to 8 ms leaves
room. 60 fps is plausible when the estimated GPU mean is clearly under 16.7 ms and the p99 is not far over it (frame
latency 2 absorbs a few spikes).

| cell | est. GPU mean on UHD 630 | est. p99 | 60 fps on UHD 630? |
|---|---|---|---|
| 720 s1 m1 (DL / PS) | 6.4 to 15 ms | 11 to 24 | **yes** (the floor setting; PS high-end p99 tight) |
| 1080 s1 m1 | 8.4 to 14 ms | 10.5 to 20 | **yes, probably** (occasional late frames) |
| 1080 s1 m4 | 9.7 to 16 ms | 24 to 34 | borderline: mean OK, spikes over budget |
| 1080 s2 m1 | 12.6 to 20 ms | 25 to 38 | **no / marginal** |
| 1080 s2 m4 (DL / PS / FoD) | 17 to 35 ms | 30 to 54 | **no** (about 30 to 45 fps) |
| 1080 auto(=3) m1 / m4 | 21 to 36 ms | 28 to 62 | **no** (about 25 to 40 fps) |

**Takeaways for the friend's build.**
1. At a 1920x1080 window, `render_scale=auto` resolves to **3**. On a UHD 630 that is estimated at 25 to 40 fps. The
   double-click path's low-spec cap (571d2c549, `lowspec_scale`: auto ≤ 2) still lands at scale 2, which is estimated as
   marginal (s2 m1) or under 60 (with MSAA 4). For UHD 630-class parts (`intel` + `uhd` / `hd graphics`, not Iris),
   **cap auto at 1** with MSAA off. Iris Xe can keep 2.
2. MSAA should stay 1 (the default) on UHD 630.
3. FoD is the heaviest stage for both GPU and CPU (4× the draws). If any stage drops frames at scale 1, it is FoD.

## Mesa Intel (anv) issues seen

- **Crash, fixed:** the swapchain chose `Rgba16Unorm` (anv on Wayland lists it as the first non-sRGB format). It needs
  `TEXTURE_FORMAT_16BIT_NORM`, which the device does not request, so `Texture::create_view` panicked at the first
  present. Fix in ffbf1384a: take the first non-sRGB format whose required features the device has (here Rgb10a2Unorm).
  Windows Intel drivers normally list Bgra8Unorm first, so the friend was probably not affected, but the fix covers it.
- No other wgpu or validation errors. MSAA 4 is supported for the EFB formats, with no fallback message. PIPELINE_CACHE
  is available (the cold/warm difference shows it works). No texture-format limits were hit at render scale 3
  (2560x1440 EFB).
- Not GPU-related: audio was silent in these runs (ALSA `/dev/dsp`), which is expected for agent runs.
