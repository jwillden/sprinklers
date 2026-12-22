# Sprinkler Linux Distro — Plan

Replace OpenSprinkler on **hobbes** (Raspberry Pi 3 Model B Plus Rev 1.4) with a custom, minimal Linux image and a local touchscreen UI for controlling each sprinkler relay.

## Status

- [x] Architecture chosen (below)
- [x] Phase 0: Back up current OpenSprinkler setup
- [x] Phase 1: Hardware inventory (screen confirmed working on 2026-12-21)
- [x] Phase 2: Minimal image boots — done 2026-12-21: Wi-Fi, SSH, time sync, display and touch work; no relay lights during boot; every zone's relay clicks on the expected channel
- [x] Phase 3: Zone daemon — `zoned` (Rust), done 2026-12-21: relays, one zone at a time, 60-minute cap, watchdog, clock-sync gate, schedules, control socket and `zonectl`. Live tests passed: a timed run ends on its own, `stop` is immediate, and killing zoned mid-run resets the board within ~15 s with every relay off; after the reset, schedules stayed paused until chrony synced the clock
- [x] Phase 4: Touch UI — working on hobbes 2026-12-21: home screen (zone tiles, status bar with clock, sync state, countdown and Stop), run pop-up (minutes/seconds steppers that speed up when held; each zone remembers its last run time in `/data`), and schedule screens (program list with on/off switches, editor for days, up to 4 start times and minutes per zone, delete with confirmation). Not yet: renaming programs (needs an on-screen keyboard; new ones are "Program N"), and custom zone order (programs run in zone order)
- [ ] Phase 5: Hardening (read-only root + `/data` done; A/B updates next)
- [x] Extras, done 2026-12-21/22: screen-saver clock, run log, rain delay and seasonal %, and phone control (`zoneweb`, below)

## Phone control

`zoneweb` serves a phone page at http://hobbes.local (port 80, home network
only, plain HTTP). It does everything the touch screen does: run and stop
zones, view and edit programs (including names), run log, rain delay and
seasonal %. It can't touch the relays itself; it checks each request and
passes it to `zoned` over `/run/zoned.sock`.

- Login is a PIN (4-8 digits) kept in `/data/sprinkler/web-pin`. The touch
  screen shows it under Settings -> Phone access and can make a new random one,
  which logs every phone out. A login lasts a year (HttpOnly, SameSite=Strict
  cookie, Secure over https).
- Every API request must carry `X-Hobbes: 1`, so other web pages can't send
  commands through a logged-in phone's browser.
- From the internet: https://water.anthemapps.com and
  https://water.jaredwillden.com go through nginx on plato, which also runs
  fail2ban to block addresses that keep guessing. See `docs/plato/`.
  zoneweb's lockout grows with each wrong PIN past 5 (30 s doubling to an
  hour) and resets only on a correct PIN.
- `mdnsd` announces `hobbes.local`. It starts before Wi-Fi has an address and
  then mistakes its own announcements for another "hobbes", so a udhcpc hook
  restarts it once the address arrives.

## SD card swap, 2026-12-22

The first card (SanDisk Ultra 32 GB, made 2013, reused from Locke) began
returning read errors on the root partition; hobbes would run for a while,
then fail to start programs. `/data` read cleanly and was restored onto a
64 GB card, which was hobbes's OpenSprinkler card (its full image is saved in
`backup/`). On the new card the Pi 3B+'s second USB hub (touchscreen and
Ethernet) reports no devices at boot; `S15usbhub` re-enumerates it if the
Ethernet chip hasn't appeared after 5 s. Cause not found; the old card never
needed it.

## Open questions (answer before Phase 2)

1. **Relay board:** ~~OSPi or generic?~~ **Generic 8-channel opto-isolated relay board wired directly to GPIO** (see below). High-trigger; pin map below. ✅
2. **Touchscreen:** **ROADOM 10.1" IPS, 1024×600, HDMI** (arrived 2026-12-21, working). ✅ See *Touchscreen* below.
3. **RTC:** **None, and not adding one.** Use NTP (chrony) after power loss; see safety rule 5. ✅

## Hardware findings

Photo: [`docs/hardware/pi-and-relay-board.jpg`](docs/hardware/pi-and-relay-board.jpg)

- **Pi:** Raspberry Pi 3 Model B+, no HAT; jumper wires run straight from the 40-pin header.
- **Relay board:** red 8-channel board, 8 × SONGLE SRD-5VDC-SL-C relays (5 V coil, 10 A contacts), optocoupler per channel.
  - 10-terminal input block: likely DC+, DC−, IN1–IN8 (to confirm from the silkscreen).
  - Yellow jumper blocks labeled S1–S4 / S5–S8 with High / Com / Low positions select the **trigger level per channel**.
  - Each relay has COM / NO / NC screw terminals; zone valve wires are on the bottom.
- **No shift register**, so the daemon can use plain `libgpiod` line writes, one line per zone.

**Why trigger level matters:** if a channel is set to *low* trigger, the relay turns ON when the GPIO is low. Pi GPIOs 9–27 default to pull-*down* at power-on, so a low-trigger board could open valves during boot. The `config.txt` safe state must be `dh` (drive high) for low-trigger channels and `dl` (drive low) for high-trigger channels.

### Pin map

Source: OpenSprinkler's `stns.dat` on hobbes (read 2026-12-10). Every zone is an OpenSprinkler "GPIO station" with **active = high**, and all relays are off while these pins are low, so the board is **high-trigger**.

| Zone | Name | GPIO (BCM) | Header pin | Active |
|---|---|---|---|---|
| 1 | South House | 7 | 26 | high |
| 2 | South Property Line | 12 | 32 | high |
| 3 | Park Strip | 20 | 38 | high |
| 4 | Back House | 21 | 40 | high |
| 5 | DEAD (unused) | — | — | — |
| 6 | North House | 6 | 31 | high |
| 7 | North Property Line | 13 | 33 | high |
| 8 | East Fence | 19 | 35 | high |

Which relay channel (IN1–IN8) each wire lands on doesn't matter to software. ✅ Checked 2026-12-21: zone N switches relay channel N for every zone, and channel 5 is never driven.

Boot-safe `config.txt` for the new image:

```
gpio=6,7,12,13,19,20,21=op,dl
```

GPIO 6 and 7 have a **pull-up** at power-on (BCM 0–8 do), so they're weakly high until `config.txt` takes effect. The pull-up current (~60 µA) is almost certainly too weak to switch the optocouplers, but confirm during Phase 2 by power-cycling and watching the relay LEDs. ✅ Confirmed 2026-12-21: no relay lit or clicked during a reboot.

**Never read zone pins with `gpioget`.** It turns the pin into an input, and GPIO 6 and 7 then float high through their pull-ups. Inspect pin state with `gpioinfo`, which changes nothing.

### Touchscreen

ROADOM 10.1" IPS, 1024×600, HDMI video + USB touch ([Amazon B09XDK2FRR](https://www.amazon.com/dp/B09XDK2FRR)). Doesn't use the GPIO header, so no conflict with the relay wiring.

Confirmed on first boot (2026-12-21):
- **Video:** HDMI → `vc4-kms-v3d` DRM driver. The EDID is correct: `HDMI-A-1` reports 1024×600 @ 60 Hz as its preferred mode, so no forced mode is needed. (If that ever changes, add `video=HDMI-A-1:1024x600@60` to `cmdline.txt`.)
- **Touch:** USB HID `yldzkj USB2IIC_CTP_CONTROL`, ID `27c0:0818`, handled by `hid-multitouch`; shows up as `/dev/input/event0`.
- **Power:** currently powered from the Pi's USB; no under-voltage warnings on first boot or while clicking each relay. A 10.1" backlight can draw more than the Pi 3B+'s USB ports comfortably supply, so keep an eye on it, and give the screen its own 5 V supply if the Pi shows under-voltage warnings or the screen flickers.
- **UI layout:** design the Slint screens for 1024×600 landscape; big touch targets (≥ 60 px) for a wall-mounted screen.

### Current software on hobbes

- Debian 13 (trixie), kernel 6.18, 64-bit.
- OpenSprinkler firmware built from source in `~/OpenSprinkler-Firmware` (OSPi build), run by `OpenSprinkler.service`.
- No `gpio=` lines in `/boot/firmware/config.txt` today.
- No RTC (`/dev/rtc*` absent).

## Architecture

| Layer | Choice | Why |
|---|---|---|
| Distro build | **Buildroot** (`raspberrypi3_64_defconfig`) | ~30–60 MB image, fast boot. Yocto is overkill for one board; Pi OS Lite isn't a custom distro. |
| Relay control | **Zone daemon** (`zoned/`, Rust) using the GPIO character device (`gpiocdev` crate) | Separate from the UI so a UI crash can never leave a valve open. |
| Touch UI | **Slint** (Rust, `ui/`) with its software renderer, drawing to `/dev/fb0`; touch read straight from evdev | No X11, Wayland or browser. Same language as zoned. Slint's own Linux display backend needs libinput and udev, so zoneui supplies a small platform layer instead and keeps mdev. |
| Time | `chrony` (NTP) + `fake-hwclock`-style timestamp saved to `/data`; no RTC | Schedules need correct time after a power outage; the saved timestamp keeps the clock roughly right until NTP syncs. |
| Storage | Read-only root filesystem + small `/data` partition | Survives power loss without SD corruption. |
| IPC | Unix socket between daemon and UI | Optional small HTTP API on the same socket later for phone access. |

## Safety requirements (non-negotiable)

1. **Relays stay OFF during boot.** Set GPIO default states in `config.txt`: `gpio=<pin>=op,dl` for high-trigger channels, `gpio=<pin>=op,dh` for low-trigger channels. Verify by power-cycling with valves disconnected and watching the relay LEDs.
2. **Daemon enforces a maximum run time per zone**, regardless of what the UI or schedule requests.
3. **Only one zone runs at a time** (unless deliberately configured otherwise).
4. **Hardware watchdog** (`bcm2835_wdt`) enabled; if the daemon hangs, the board resets and all relays go OFF.
5. **No scheduled runs until the clock is synced.** There's no RTC, so after a power outage the clock is wrong until NTP syncs. The daemon checks that chrony reports a sync (or the kernel's `adjtimex` says the clock is synchronized) before starting any scheduled run. Missed runs during an outage are skipped, not caught up. Manual runs from the touchscreen are always allowed. Run-time limits use `CLOCK_MONOTONIC`, so a clock jump can never stretch a run. The UI shows a "waiting for time sync" banner while unsynced.

## Phases

### Phase 0 — Back up (30 min)
1. In the OpenSprinkler web UI, export the configuration (Settings → Export) — saves zone names, programs, run times as JSON.
2. Power down hobbes, pull the SD card, image it:
   `sudo dd if=/dev/sdX of=hobbes-opensprinkler.img bs=4M status=progress`
3. Use a **second SD card** for development. Swapping the original card back in restores watering in ~2 minutes.

**Done 2026-12-10 (settings files):** `backup/opensprinkler-2026-12-10/opensprinkler-settings.tgz` (git-ignored) holds OpenSprinkler's `*.dat` settings (zones, programs, options), 188 watering log files, the systemd unit, and `/boot/firmware/config.txt`. Firmware commit: `e2d8b03`. Web UI export saved alongside as `opensprinkler-export.json` (2 programs: "Weekly", "Critical spots"; 8 zones). Full SD card image: `hobbes-opensprinkler.img.zst` (1.56 GB compressed, 64,021,856,256 bytes raw, verified; SHA-256 in `.sha256` next to it).

Restore if ever needed (check the disk number with `diskutil list` first!):
`diskutil unmountDisk /dev/diskN && zstd -dc hobbes-opensprinkler.img.zst | sudo dd of=/dev/rdiskN bs=4m status=progress`

### Phase 1 — Hardware inventory (30 min)
Answer the open questions above. Record a pin map: zone number → GPIO / shift-register bit.

### Phase 2 — Minimal image boots (one evening; ~1.5 h attention + 1–2 h first build on an x86 machine)
- Buildroot, `raspberrypi3_64_defconfig`
- BusyBox init, Wi-Fi, Dropbear SSH, chrony
- Hostname `hobbes`

### Phase 3 — Zone daemon (one weekend)
- `libgpiod` control (or SPI/bit-bang for a 74HC595)
- All zones OFF at startup, max-run-time cap, single active zone, watchdog
- Schedules stored in `/data` (JSON or SQLite)
- Import the exported OpenSprinkler programs

### Phase 4 — Touch UI (1–2 weekends)
Slint screens: zone list, manual run (with duration), schedule editor, status/current run.

Notes from the display test: the vc4 framebuffer is 16-bit RGB565 at 1024×600; zoneui scales the touch controller's range to the screen, and taps land correctly. Slint's font lookup links fontconfig and panics with no system font installed, so the image includes DejaVu Sans even though zoneui embeds its own fonts.

### Phase 5 — Hardening (one evening)
- [x] Read-only root, `/data` partition for config and state. SD card layout:
  boot (64 MB), rootfs-a (256 MB), rootfs-b (256 MB, reserved for A/B), data
  (128 MB, ext4, checked by `S00data` each boot). `/data` holds programs, UI
  settings, SSH host keys, the saved clock, the RNG seed and chrony's drift.
  Logs stay in RAM (`/var/log` -> `/tmp`). `rootrw` / `rootro` for maintenance.
- A/B updates with RAUC or SWUpdate so a bad update rolls itself back
