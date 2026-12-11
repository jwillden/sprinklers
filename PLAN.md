# Sprinkler Linux Distro — Plan

Replace OpenSprinkler on **hobbes** (Raspberry Pi 3 Model B Plus Rev 1.4) with a custom, minimal Linux image and a local touchscreen UI for controlling each sprinkler relay.

## Status

- [x] Architecture chosen (below)
- [ ] Phase 0: Back up current OpenSprinkler setup
- [ ] Phase 1: Hardware inventory
- [ ] Phase 2: Minimal image boots
- [ ] Phase 3: Zone daemon
- [ ] Phase 4: Touch UI
- [ ] Phase 5: Hardening

## Open questions (answer before Phase 2)

1. **Relay board:** ~~OSPi or generic?~~ **Generic 8-channel opto-isolated relay board wired directly to GPIO** (see below). Still open: which GPIO pin drives each zone, and is the board set to high- or low-level trigger?
2. **Touchscreen:** Which model? The official 7" DSI, an HDMI panel with USB touch, or an SPI panel? (None fitted yet.)
3. **RTC:** Is a real-time clock module fitted? (None visible in the photo; looks like no.)

## Hardware findings

Photo: [`docs/hardware/pi-and-relay-board.jpg`](docs/hardware/pi-and-relay-board.jpg)

- **Pi:** Raspberry Pi 3 Model B+, no HAT; jumper wires run straight from the 40-pin header.
- **Relay board:** red 8-channel board, 8 × SONGLE SRD-5VDC-SL-C relays (5 V coil, 10 A contacts), optocoupler per channel.
  - 10-terminal input block: likely DC+, DC−, IN1–IN8 (to confirm from the silkscreen).
  - Yellow jumper blocks labeled S1–S4 / S5–S8 with High / Com / Low positions select the **trigger level per channel**.
  - Each relay has COM / NO / NC screw terminals; zone valve wires are on the bottom.
- **No shift register**, so the daemon can use plain `libgpiod` line writes, one line per zone.

**Why trigger level matters:** if a channel is set to *low* trigger, the relay turns ON when the GPIO is low. Pi GPIOs 9–27 default to pull-*down* at power-on, so a low-trigger board could open valves during boot. The `config.txt` safe state must be `dh` (drive high) for low-trigger channels and `dl` (drive low) for high-trigger channels.

### Pin map (to fill in)

| Zone | Relay channel | GPIO (BCM) | Header pin | Trigger | Area |
|---|---|---|---|---|---|
| 1 | IN1 | ? | ? | ? | ? |
| 2 | IN2 | ? | ? | ? | ? |
| 3 | IN3 | ? | ? | ? | ? |
| 4 | IN4 | ? | ? | ? | ? |
| 5 | IN5 | ? | ? | ? | ? |
| 6 | IN6 | ? | ? | ? | ? |
| 7 | IN7 | ? | ? | ? | ? |
| 8 | IN8 | ? | ? | ? | ? |

## Architecture

| Layer | Choice | Why |
|---|---|---|
| Distro build | **Buildroot** (`raspberrypi3_64_defconfig`) | ~30–60 MB image, fast boot. Yocto is overkill for one board; Pi OS Lite isn't a custom distro. |
| Relay control | **Zone daemon** in C or Rust using `libgpiod` | Separate from the UI so a UI crash can never leave a valve open. |
| Touch UI | **LVGL** on DRM/fbdev, evdev for touch | No X11, Wayland or browser; ~10 MB RAM vs 300 MB+ for a Chromium kiosk. |
| Time | `chrony`, plus RTC module if available | Schedules need correct time after a power outage. |
| Storage | Read-only root filesystem + small `/data` partition | Survives power loss without SD corruption. |
| IPC | Unix socket between daemon and UI | Optional small HTTP API on the same socket later for phone access. |

## Safety requirements (non-negotiable)

1. **Relays stay OFF during boot.** Set GPIO default states in `config.txt`: `gpio=<pin>=op,dl` for high-trigger channels, `gpio=<pin>=op,dh` for low-trigger channels. Verify by power-cycling with valves disconnected and watching the relay LEDs.
2. **Daemon enforces a maximum run time per zone**, regardless of what the UI or schedule requests.
3. **Only one zone runs at a time** (unless deliberately configured otherwise).
4. **Hardware watchdog** (`bcm2835_wdt`) enabled; if the daemon hangs, the board resets and all relays go OFF.

## Phases

### Phase 0 — Back up (30 min)
1. In the OpenSprinkler web UI, export the configuration (Settings → Export) — saves zone names, programs, run times as JSON.
2. Power down hobbes, pull the SD card, image it:
   `sudo dd if=/dev/sdX of=hobbes-opensprinkler.img bs=4M status=progress`
3. Use a **second SD card** for development. Swapping the original card back in restores watering in ~2 minutes.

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
LVGL screens: zone list, manual run (with duration), schedule editor, status/current run.

### Phase 5 — Hardening (one evening)
- Read-only root, `/data` partition for config and logs
- A/B updates with RAUC or SWUpdate so a bad update rolls itself back
