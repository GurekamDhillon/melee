# Controllers in the Rust build

Status: 2026-11-04, branch `port/pads`. Our own implementation; Hero's melee-unlocked was used only to
see which devices and features matter (unlocked-survey.md, "Switch Pro / DS4 / DualSense / generic HID").

## Path

Every source ends as a `PADStatus` in `PadSystem::read` (rust/melee_platform/src/pad_read.rs), in this order:

1. Aurora layer: keyboard bindings plus gilrs gamepads (`aurora.rs`, `gamepads.rs`);
2. launcher remaps (`bindings.rs`, `MELEE_PORT_SETTINGS`);
3. **controller profiles** (`profiles.rs`, `socd.rs`; new): a port whose gamepad has a profile is
   rebuilt from its raw state by the profile instead of Aurora's arithmetic;
4. GameCube adapter (a controller in the adapter wins its port);
5. pad script (`MELEE_PAD_SCRIPT`), then the reset combo.

Profiles run before the sim sees anything, so replays, the pad script, rollback and netplay see
plain PAD bytes. SOCD state is per port, input side only. With no profile options set nothing in
step 3 runs and the input is exactly what it was before.

## Devices

| device | how | notes |
|---|---|---|
| GameCube adapter (WUP-028) | `adapter/` (existing port of `gc_adapter.c`), hotplug scanner | Not changed. Its unit and pad_system tests pass. A PhOB or any GC controller in the adapter goes this way. |
| Xbox / XInput | gilrs | family `xinput` (vendor 0x045e or name) |
| Switch Pro | gilrs (SDL mapping db) | `switch_pro` (057e:2009); ZL/ZR are digital, read as full travel plus L/R |
| DS4 / DS5 | gilrs | `ds4` (054c:05c4/09cc/0ba0), `ds5` (054c:0ce6/0df2) |
| PhOB in USB mode | gilrs, by name | `phob`: no deadzone added (the firmware calibrates) |
| box controllers | gilrs, by name (B0XX, Frame1, GP2040, Haybox, hitbox) or a forced profile | `box`: digital stick, ModX/ModY, light/mid shield, SOCD |
| anything else | gilrs | `generic`: no built-in profile, Aurora default |

gilrs was kept rather than adding SDL: it is already the platform's backend and on Windows reads
WGI/XInput and HID pads with the SDL mapping database. Hotplug: gilrs connect/disconnect events
reassign ports in connection order (existing), the profile is chosen again every frame from the
device on the port, and a port's SOCD history resets when its pad goes away.

## Config file and flags

`--controllers <file>` (or `MELEE_CONTROLLERS=<file>`) loads a file; `--controllers default` loads only
the built-in family profiles. `--pad-profile <port>=<name>` forces a profile on a port; `--socd <mode>`
overrides every profile's SOCD mode. Bad lines are reported as `controllers: line N: ...` and skipped.
The format is documented at the top of `profiles.rs`; example:

```ini
[profile mypro]
match = switch_pro          ; xinput switch_pro ds4 ds5 phob box generic
match_name = 8BitDo         ; or a name substring
mode = pad                  ; pad | box
stick_deadzone = 0.10       ; radial, rescaled
stick_radius = 1.0          ; travel that reads as a full push (0.5..1)
cstick_deadzone = 0.10
trigger_deadzone = 0.05
trigger_threshold = 0.85    ; analog L/R past this presses digital L/R; 0 = never
remap = South:B, East:A, Back:none
socd = 2ip_noreact          ; neutral | 2ip | 2ip_noreact | first
box = DpadLeft:Left, LeftShoulder:ModX, C:CUp

[port 2]
profile = mypro
```

Source names: South East West North Start Back Guide LeftShoulder RightShoulder LeftStick RightStick
DpadUp/Down/Left/Right LeftTrigger2 RightTrigger2 C Z. Targets: A B X Y Z L R Start DUp DDown DLeft
DRight none, and in box mode Left Right Up Down CLeft CRight CUp CDown ModX ModY LightShield MidShield.
File profiles win over built-ins for the same device. A trigger feeds the GameCube trigger it is remapped to
(`LeftTrigger2:R` gives R its travel, clicked at `trigger_threshold`; unmapped: its own); remapped to another
button it is that button only (no travel).

## The CONTROLS page (Game Settings)

Options, Game Settings, or F1 or D-pad Down + Start on a menu; also a tab of the launcher's window (controls_page.rs,
data side melee_platform::controls; MU rows A15-A20):

- Rumble: `pads.rumble` at once (off stops running motors); saved as `rumble 0|1` in the bindings file.
- Port 1-4: the controller (by name) a port prefers, for gilrs pads only (the GC adapter keeps its ports);
  `gamepads::assign_ports`; saved as settings.cfg `pad_port1..4`. Auto = connection order. Changing a row moves
  pads at once; a preferred pad plugged in later takes its port only when nobody plays on it.
- GC adapter: Polling rate (reports per second over half-second windows from the reader thread's count,
  `adapter::RateMeter`; "None" without an adapter), Recalibrate (as F9, once the adapter's controllers are released,
  or after three seconds).
- Layout: a device (Keyboard, or a gamepad family) and one row per GameCube button (A then press, or left /
  right). The keyboard goes to port-settings.ini `key_*` lines (bindings.rs reads them back); a family goes to
  its `[profile <family>]` section of controllers.ini (written whole, every source explicit; other sections
  kept). "Default" = no section yet (Aurora's mapping); the first change writes the built-in values with it.
- Live views (controls_view.rs, A15b), drawn in the panel in place of the rows; the D-pad / A / B / Start drive
  them (never the sticks), B back. While a view or a press-to-bind is open the device it reads is masked from the
  game as the overlay's owner port is (`State::mask_port`), so a stick rolled in a match never reaches it:
  - Sticks, triggers (a gamepad family): the gate, the deadzone (filled) and full-push (ring) circles, the live
    dot (grey while the game reads neutral, yellow past the full-push ring) and the reach per sector since it opened;
    the C-stick with its deadzone (Aurora's per-axis deadzone, with no profile, is a cross); L / R bars filling with the travel, marked where the game's byte reaches 43 (the
    shield starts) and at the click (`trigger_threshold`), yellow once clicked. Up / down picks Deadzone, Full push
    (`stick_radius`) or Trigger press, left / right moves it from what the pad uses now (Aurora's values when no
    profile applies) into the family's section; a port on another profile (`[port N]`, `match_name`) says so instead. Under it the raw values beside the game's, and the least reach
    once the rim was rolled: a stick that never reaches its gate is worn, one that does and reads short is a setting.
  - Calibrate stick: let go of everything (45 ticks of rest drift; a moved stick restarts it), each of the eight
    directions (hold, A; B steps back; more than 30 degrees off or under half travel is refused), trace the rim
    (14 of 16 sectors past half travel). Writes deadzone = drift + 3 points (0..30; drift past 27% says it is capped),
    full push = least reach - 2 points (70..100; a direction's reach is the better of its A sample and the rim trace
    there, so a thumb that relaxed as A went down does not shrink it), and raises `cstick_deadzone` to the C-stick's drift + 3 if that is more
    (melee_platform::controls::calibrate, tested).
  - Remap all (gamepads and the keyboard): each binding row in turn listens as a press-to-bind does; a time out
    skips that button, a second time out in a row or Escape stops (what was bound stays). The rows stay editable one by one.
  - GameCube: Input check only (the game's bytes, the shield mark, the held buttons; no settings). Its
    B and Start are buttons to check: Escape, or B held a second, goes back.
  - The device's port (`controls_view::device_port`): a gamepad of the family on a port the game reads from it (a
    slot the GC adapter took over is skipped), the one in use when there are two; the GC check on the port that
    opened the overlay, left by that port's B only. Its release (the B held at a view's exit, a press-to-bind's held
    answer) is swallowed like the overlay's close (buttons until released, sticks until at rest), and the mask reaches
    the early-input sampler and the offline delay queue (port/mask-leaks: `Overlay::masked`).
  - Not during an online fight (the views, calibration and Remap all write controllers.ini on the game thread): the
    rows say "Not during an online match", and a view or pass open when one starts closes.
  - Test hook: `MELEE_CONTROLS_DEMO=<family>[:<segments>]` puts a synthetic pad on port 1 in `--settings-window`
    only (settings_window.rs); a pad script's port stands in for an adapter port in the input check.
- Files: `MELEE_PORT_SETTINGS` (the launcher's) else `port-controls.ini` beside settings.cfg (the launcher's
  format; not `port-settings.ini`, which the launcher keeps in the game folder); `--controllers` /
  `MELEE_CONTROLLERS` else `controllers.ini` beside settings.cfg (only its own sections load, on top of what
  `--pad-profile` / `--socd` / `--controllers default` load: other families keep the default input).
  `launcher_compat::apply_input` loads both at startup, except the page's own files in a `MELEE_PAD_SCRIPT` run.
  The early-input sampler takes each change (`PadSystem::controls_changed`).
- Device "GameCube": every controller on the GC adapter (stock, modded, a PhOB through it). Nothing on
  the page processes it: an Input check row (live view, no settings) and no binding rows.
  The adapter path itself (adapter/decode.rs) gives the game what a GameCube / Slippi Dolphin does: sticks and
  triggers relative to the origin taken at the first report or on F9 / Recalibrate (the SDK's ClampS8 /
  ClampU8: a trigger is `raw - rest` floored at 0, never rescaled, live however deep it rests), buttons as read
  (nothing masked); an origin stick X past 192 is centred (the SDK's X patch). A port takes its origin again on
  F9 / Recalibrate (all ports), X+Y+Start held three seconds (that port, as on the controller and Dolphin) and
  when the adapter reopens. The early-input sampler decodes with the same origins (`AdapterPeek`). "PhOB (USB)" is a PhOB plugged in by USB as a PC gamepad (gilrs).
- Keyboard: with no table yet (settings window, pad-script runs) the page starts from aurora's preset layout.
- The L / R rows show the triggers by default; "None" there cannot unbind a trigger's travel. A key bound by the
  launcher to a box action (ModX, LightShield ...) is not swapped off when bound to a button here.

Built-in values (port-side choices): deadzone xinput 0.08, ds4/ds5 0.06, switch_pro 0.12, phob 0,
C-stick at least 0.10 (phob 0); trigger threshold 0.85. Box stick (GC raw units): rim 80, diagonal
56/56, ModX 53 horizontal, (59,25) diagonal, ModY 43 vertical, (25,59) diagonal; light shield 49,
mid shield 94 on R analog. Default box layout: D-pad directions, LB ModX, Back ModY, rest standard.

## Tested

- Unit tests (`cargo test -p melee_platform`): family detection, radial deadzone and rescale,
  analog-to-trigger, Switch Pro digital triggers, remaps, box values, all four SOCD modes,
  config parsing with a bad line, port overrides, determinism of two independent states.
- Game runs only through `MELEE_PAD_SCRIPT` (gate, rematch css). Scripted runs force gamepads off,
  so profiles do not affect them.
- **No real hardware was used.** Nothing here was tried with a Switch Pro, DS4/DS5, PhOB, box or
  adapter; the USB ids and the gilrs mappings are untested on devices.

## Open

- Box mode reads only buttons gilrs names; a box exposing more than ~19 buttons needs raw HID.
- Keyboard as a box (SOCD on keys) is not wired.
- Gamepad rumble is still not implemented (adapter rumble is).
- Profiles do not apply to adapter ports (the adapter already has `gc_maps` remaps).
