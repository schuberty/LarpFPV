# LarpFPV

Fly an FPV drone through the game's city with your own radio or a gamepad.

LarpFPV is a mod that runs through CNF/Larp and its forks, such as [Larp](https://github.com/larpcity/larp)
and [Vodka](https://github.com/skuza-oss/vodka). Under the hood it
is a real FPV sim: a real Betaflight flight controller (through
[libfpv](https://github.com/hammerill/libfpv)), Betaflight's OSD, analog or digital video, prop and
motor sound, and the drone's props in view like on a real quad. People on the street notice the drone,
step out of its way, and get hurt if you hit them. Cars and buses knock it around, and you can land on
one and ride along.

**Tested with:** Vodka 0.6.1 and Larp 1.3.0 (earlier releases also on Vodka 0.5.4 + 0.5.5 and Larp 1.2.4).

**Vodka or Larp?** Vodka is recommended: it runs the game at a higher frame rate, and on Larp the drone
camera can stutter when the frame rate drops. From now on LarpFPV is tested mainly on Vodka; Larp still
works but gets less thorough testing.

## Install

1. Download the latest `LarpFPV-v*.zip` from [Releases](https://github.com/Printathan/LarpFPV/releases).
2. Close the game.
3. Copy the mod in:
   - **Vodka:** open the zip's `Larp\mods` folder and copy `LarpFPV.dll` and the `LarpFPV` folder into
     the `mods` folder next to `vodka.exe` (make that folder if it isn't there).
   - **Larp:** copy the `Larp` folder from the zip next to your own `Larp` folder (the one with
     `series-x.cmd` in it) and say yes to merging the folders.
4. Start the game the way you normally do.

To uninstall, delete `LarpFPV.dll` and the `LarpFPV` folder from `mods`.

## Controls

| Key | What it does |
| --- | --- |
| **F2** | Start flying. Tap again to park the drone and go back to your character, and again to fly on. |
| **F2 (hold)** | A fresh drone on the ground in front of you |
| **F3** | Flip the drone upright |
| **F3 (hold, not flying)** | Save an FPV spot on the map where you stand (on the pause map: at your waypoint). Hold near a spot to remove it. Spots show once your save has discovered a Top Fun Drones location. Tip: pick Drone Races in the map legend to see them easily. They're kept in `mods\LarpFPV\spots.txt`. |
| **F1** | Switch to the standard game camera while the drone is active; F1 again for the FPV camera |
| **F4** | Settings (radio setup, rates, tuning, OSD, quad choice, camera, sound) |

### Fly with a radio

Plug in an EdgeTX radio by USB in joystick mode (an ExpressLRS Bluetooth joystick works too). Open
**F4 > Radio** and move your sticks and switches when asked: that's the whole setup. Arm, flight modes
and turtle mode go on switches like on a real quad.

**Radio plus gamepad:** play the game with the gamepad and fly with the radio. While the radio is
connected, the drone listens only to it: the gamepad drives your character on foot and is ignored by the
drone (sticks and buttons) while you fly. If the radio drops out mid-flight, the drone failsafes; once
it has disarmed, the gamepad can fly it (press A to arm). Turn this off in F4 > Fly > "Gamepad while
flying" (or `radio_only_flying=0` in `larpfpv.ini`) to let the gamepad fly whenever no radio is set up.

### Fly with a gamepad

Any Xbox or PlayStation controller works with no setup. A radio feels much more like the real thing,
since a gamepad's throttle stick springs back to the middle.

| Xbox | PlayStation | What it does |
| --- | --- | --- |
| Left stick up / down | Left stick up / down | Throttle (centre = idle) |
| Left stick left / right | Left stick left / right | Yaw |
| Right stick | Right stick | Pitch and roll |
| A | Cross | Arm / disarm |
| X | Square | Angle (self-levelling, the default) or Acro |
| B | Circle | Flip upright |
| Y | Triangle | Turtle mode |

### Good to know

- **Pick your quad** in F4 > Drone: 5" freestyle and racing quads, whoops like the BetaFPV Air65, and
  more. A heavy 5" hits harder than a whoop.
- **New to FPV?** Stay in Angle mode and pick the Beginner rates in F4 > Fly.
- **Crashed upside down?** Press F3, use turtle mode, or hit B or Circle on a gamepad. If it then won't arm, flip your arm switch off
  and on.
- **Parking** disarms the drone and leaves it where it lands. Throttle down and arm to fly on.
- **Pilot gear** (off by default): your character wears goggles and holds a radio while you fly. Turn
  it on in F4 > Fly > Pilot gear.
- **War mode** (off by default): you fly a 7" war drone, 25% heavier than the Nomade, with a trigger
  on its nose: it explodes when anything touches the front, or when it hits a vehicle or a person.
  Animals don't set it off and are kept safe from the blast. A
  camera shows the blast for 3 seconds, then you're back with your character; F2 takes off a new drone. Turn it on in F4 > Fly > War mode (`war_mode=1` in
  `larpfpv.ini`). Turning it off gives you your own quad back.
- **While flying,** your controls fly only the drone. Esc or Start pauses the game as usual.
- **Betaflight Configurator** can connect to the sim drone: in Configurator, use manual connection
  mode with `ws://localhost:5761`.
- **The drone doesn't break,** and the battery lasts forever unless you turn draining on (see
  [Settings file](#settings-file-larpfpvini)).

### Buy the drone in the game (optional)

Off by default: F2 then gives you the drone for free. To buy it in the game instead, open
`mods\LarpFPV\mods\larp_fpv.toml`, change `shop = false` to `shop = true`, and restart the game. If the file is not there, create
it with the two lines `[mod]` and `shop = true`.

1. Take out the phone. Its home screen has a **Drone Store** tile with a drone-racing picture. Select
   it: the phone goes away and the store opens.
2. Select **FPV drone** to order it for $500. The money comes out of your wallet cash, but the order
   only goes through once the story has given you a bank account.
3. Delivery takes 3 hours of in-game time, about 22 minutes of real play (an in-game minute is about
   7.3 real seconds). Only time while you play counts: loading screens and the pause menu don't.
4. The parcel is left on the ground beside the mailbox next to Jason's house, at the foot of the post,
   and marked on the map. Walk up to it on foot and press the interact button once to pick it up.
   From then on F2 flies the drone as usual.

If you can't get to the parcel, open the store again and pick **Bring the parcel to me**: it is put
down beside you instead.

Good to know:

- The purchase is stored once for this game installation, not per save. Loading an older save keeps
  the drone, and gives you back the money as that save had it.
- If the game crashes or closes while you pay, the order counts as placed when you start again. You
  are never charged twice.
- Sleeping or skipping time in the game doesn't make the delivery come sooner.
- Setting `shop` back to `false` gives you the drone for free again.
- The tile's picture is one that ships with the game.
- The store's tile changes the phone's data in the game's memory. It was made for game version
  1.0.2.1; if anything there doesn't look as expected, the tile switches itself off until the next
  start, and `zrox.log` says why.
- If the tile is off for that reason and you don't own the drone yet, F2 flies it for free until the
  next start (a message says so once); what you bought or ordered is kept.

Debug switches for scripted tests exist; they are described at the top of `mod/src/shop.rs` and
`mod/src/phoneapp.rs`.

Something wrong? `mods\LarpFPV\fpvhost.log` and `mods\LarpFPV\zrox.log` say what the mod saw. Attach
them to an [issue](https://github.com/Printathan/LarpFPV/issues).

---

## For tinkerers and contributors

Everything below is for changing how LarpFPV behaves or working on its code.

### Installed files

```
mods\LarpFPV.dll                     loader, picked up by Larp or Vodka
mods\LarpFPV\fpvhost.dll             runs libfpv, camera, sound, the F4 window
mods\LarpFPV\libfpv.dll              the simulator and Betaflight SITL
mods\LarpFPV\mods\larp_fpv.dll       the in-game mod
mods\LarpFPV\mods\larp_fpv.toml      pedestrian settings
mods\LarpFPV\larpfpv.ini             LarpFPV's own settings (written by the mod)
mods\LarpFPV\fpvhost.log, zrox.log   logs
```

libfpv keeps its own settings (radio mappings, rates, tuning, OSD) in `%APPDATA%\libfpv`.

### Settings file (larpfpv.ini)

Most options are buttons in F4 > Fly. A few live only in `mods\LarpFPV\larpfpv.ini`, under
`[settings]`. Edit it with the game closed, since the mod writes it while running.

| Setting | Default | What it does |
| --- | --- | --- |
| `radio_only_flying` | `1` | `1`: while a radio is connected, the gamepad never flies the drone (also a button in F4 > Fly). `0`: a gamepad flies when no radio is set up |
| `battery_drain` | `0` | `1` makes the battery drain, and keeps that across restarts |
| `moving_surfaces` | `1` | `0`: cars and people still block the drone but no longer push or carry it |
| `riding_grip` | `100` | How hard bigger quads grip moving roofs, in percent (0 to 300) |
| `surface_margin_mm` | `20` | How far from a surface the drone collides, in mm (0 to 100) |
| `drone_model` | `1` | `0` hides the game's drone prop in the outside view (F1) |
| `camera_hz` | `1000` | How many times a second the drone camera is written while flying, on an even clock (100 to 2000) |

The camera is always kept a few cm clear of walls, so it never shows what is behind them. Whether the
drone fits through an opening depends on the quad's size and on the game's collision there: some
things that look like gaps are solid.

### Pedestrian settings (larp_fpv.toml)

`mods\LarpFPV\mods\larp_fpv.toml` is read when the game starts. Delete a line to get the built-in value.

| Setting | Default | What it does |
| --- | --- | --- |
| `peds` | `true` | Pedestrian reactions on or off |
| `peds_look_range` | `12.0` | Metres within which people look at the drone |
| `peds_look_cooldown_ms` | `8000` | How often one person turns to look again |
| `peds_close_pass` | `2.5` | Metres: a drone passing closer makes people step away |
| `peds_close_pass_speed` | `3.0` | m/s: ...when passing at least this fast (or hovering at half the distance) |
| `peds_walk_away` | `7.0` | Metres they get away (they find a way around walls) |
| `peds_walk_away_ms` | `6000` | How long before they go back to what they were doing |
| `peds_walk_cooldown_ms` | `10000` | How long before the same person steps away again |
| `peds_escape_speed` | `12.0` | m/s: a pass this fast makes people run out of the area |
| `peds_escape_buzzes` | `3` | ...so does this many close passes by the same person (0: never) |
| `peds_escape_buzz_window_ms` | `60000` | ...within this time |
| `peds_escape_witness` | `15.0` | Metres: people this close to someone the drone hurts run off too (0: never) |
| `peds_escape_distance` | `50.0` | Metres they run from the drone before calming down |
| `peds_escape_ms` | `25000` | The longest they keep running |
| `peds_damage_scale` | `0.06` | Damage in % of health = scale × energy (J) ^ exponent |
| `peds_damage_exponent` | `1.3` | |
| `peds_min_energy` | `0.5` | Joules: softer touches do no damage |
| `peds_max_damage_pct` | `100` | Most one hit can take, in % of health |
| `peds_ragdoll_min_mass_g` | `250` | Lighter drones never knock anyone over |
| `peds_ragdoll_min_energy` | `40` | Joules needed to knock someone over (a 5" at about 12 m/s) |
| `peds_ragdoll_push` | `40` | The shove that goes with a knock-over (the game's own units) |
| `peds_hit_cooldown_ms` | `300` | One person takes at most one hit in this time |

Impact energy is ½ × drone weight × speed². Story and mission characters are left alone so a hit can't
break a mission. Each hit is logged to `zrox.log` as `ped hit`.

### Radio extras

- **3-position switch on one channel** (for example Acro / Horizon / Angle): set the radio up in
  F4 > Radio, leaving the switch low for the rest step and high for the Angle step. With the game
  closed, open `%APPDATA%\libfpv\radio_mappings.json`, find your radio under `devices`, and set
  `"analog": true` on that switch's entry in `channels` (5th entry = AUX1, 6th = AUX2, ...). Then give
  the middle position a mode in F4 > Import & CLI, e.g. `aux 6 2 1 1300 1700 0 0` and `save`. Running
  the radio setup again resets `"analog"` to `false`.
- **Flip upright on a switch:** F4 > Radio > "Set up game controls".
- **Debugging a radio:** `fpvhost.log` lists each device with its axes, buttons and GUID, which one is
  flying (`input:`), and the AUX channels Betaflight sees (`switches:`).

### Physics

F4 > Fly > Physics: **Classic** (default) or **V3**, each with an optional gravity boost (x1.3, x1.5,
x1.7) that fades out between 5 and 13 m/s of fall. V3 adds ground and ceiling effect and different
thrust falloff in a climb, but only for quads whose JSON sets `groundEffectStrength`,
`ceilingEffectStrength` or `inflowExponent`; libfpv's stock presets don't. Changes apply from the next
take-off.

### Custom models (optional)

The game can show your own models as props, such as race gates. You don't need this to fly, and the
release zip doesn't include it. It needs Python 3, [vicerpf](https://github.com/0x000NULL/vicerpf),
files from your own copy of the game, and [VISE](https://github.com/letilav0/VISE) with two plugins
from `tools/` (a patched VISE asset plugin and a spawn plugin). Tested on Linux (Larp under Proton)
only. [tools/zdr/README.md](tools/zdr/README.md) has the whole route.

### Code layout

| Part | Folder | What it does |
| --- | --- | --- |
| `LarpFPV.dll` | `loader/` | Loaded by Larp or Vodka from `mods`; links the Z-ROX mod into the game |
| `larp_fpv.dll` | `mod/` | Rust, inside the game: collision probes, flight keys, overlay (OSD, props, video look), input blocking, pedestrians (`peds.rs`) |
| `osd.gfx` | `mod/movie/` | The overlay movie (Haxe, built into `larp_fpv.dll`) |
| `fpvhost.dll` | `fpvhost/` | C: runs libfpv on its own thread (1 kHz while flying), writes the game camera, plays sound, draws the F4 window (`ui.c`), owns `larpfpv.ini` |
| `libfpv.dll` | `patches/` | Built from libfpv with LarpFPV's patches |

`zrox/` is the Z-ROX SDK (GPL-3.0-or-later) the mod is built on.

### Building

Windows, with Rust (MSVC target, rust-lld), MinGW-w64 gcc, CMake, Ninja, Git and Haxe 4.3.
`tools/env.ps1` puts portable copies on PATH; say where they are in `tools/env.local.ps1` (see the
comment in `env.ps1`).

1. **libfpv:** clone libfpv v1.5.4 with submodules into `refs/libfpv`, then apply the patches:
   `patches/libfpv-*.patch` in `refs/libfpv`, `patches/sdl-*.patch` in `refs/libfpv/third_party/SDL`,
   and `patches/betaflight-0001-*.patch` in `refs/libfpv/third_party/betaflight`. LarpFPV's SimITL
   change comes in through `libfpv-0010` as libfpv's own SimITL patch 0034, so libfpv's configure
   applies it with the rest. `.gitattributes` keeps the patches' exact bytes (SimITL has CRLF files),
   so plain `git apply` works on Windows and Linux.
   ```
   cmake -S refs/libfpv -B build/libfpv -G Ninja -DCMAKE_BUILD_TYPE=Release
   cmake --build build/libfpv --parallel
   ```
2. **fpvhost:**
   ```
   gcc -O2 -Wall -Wextra -Wno-format-truncation -shared -o build\fpvhost\fpvhost.dll fpvhost\fpvhost.c -Irefs\libfpv\include -Lbuild\libfpv -lfpv -lwinmm -lshell32 -lole32 -lws2_32 -lgdi32 -static-libgcc
   ```
3. **Overlay movie:** `tools\build-movie.ps1`
4. **Mod and loader:** `cargo build --release` in `mod/` and in `loader/`
   **Offline check of fpvhost** (no game needed): `gcc -O2 -o build\fpvhost\smoke.exe fpvhost\smoke.c`,
   copy `libfpv.dll` next to `fpvhost.dll` in `build\fpvhost`, and run `smoke.exe` there. It takes off,
   checks the camera writes and lets go; it ends with `PASS` (exit code 0) or the first `FAIL`.
5. **Release zip:** `tools\package.ps1 -Version 0.9.0`

F5 to F10 belong to Larp and Vodka; don't bind mod keys there.

## Credits

**Special thanks to [schuberty](https://github.com/schuberty)**, whose fork and ideas
([issue #3](https://github.com/Printathan/LarpFPV/issues/3)) shaped a lot of LarpFPV, and who
contributed:

- ExpressLRS Bluetooth joystick as a radio ([#2](https://github.com/Printathan/LarpFPV/pull/2))
- The Meteor 75 Pro (Chonky AF Edition) preset ([#4](https://github.com/Printathan/LarpFPV/pull/4))
- 3-position switches on one AUX channel, and radio logging ([#5](https://github.com/Printathan/LarpFPV/pull/5))
- The Physics V3 option ([#6](https://github.com/Printathan/LarpFPV/pull/6))
- Parking that disarms the drone and lets it come to rest ([#7](https://github.com/Printathan/LarpFPV/pull/7))
- Pedestrians that really fall when knocked over, and mission characters left alone ([#8](https://github.com/Printathan/LarpFPV/pull/8))
- The F1 outside view with the game's drone prop, and hearing the game from the character ([#9](https://github.com/Printathan/LarpFPV/pull/9))
- Vehicles and people as moving surfaces the drone bumps into and rides on ([#10](https://github.com/Printathan/LarpFPV/pull/10))
- Pilot gear: goggles and a stand-in radio while flying ([#11](https://github.com/Printathan/LarpFPV/pull/11))

LarpFPV is built on:

- [libfpv](https://github.com/hammerill/libfpv) by hammerill: the simulator, Betaflight and the
  settings window
- [Betaflight](https://github.com/betaflight/betaflight): the flight controller
- [SimITL](https://github.com/AJ92/SimITL) by AJ92: the flight physics behind libfpv
- [Larp](https://github.com/larpcity/larp): runs the game and loads the mod
- Z-ROX: the mod runtime
- DejaVu fonts and Betaflight's OSD font

Command names and argument layouts were checked against VISE, Kerosene and the vicehook/scripthook-vi
NativeDB (CC BY 4.0). Only facts were used; no code was taken.

## License

GPL-3.0 (see `LICENSE`). Uses libfpv (GPL-3.0 / MIT parts), Betaflight (GPL-3.0), Z-ROX
(GPL-3.0-or-later), DejaVu fonts and Betaflight's OSD font; see `mod/movie/DejaVu-LICENSE` and
`mod/movie/BFONT-README.md`.
