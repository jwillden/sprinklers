# sprinklers

A custom, minimal Linux image for **hobbes**, the Raspberry Pi 3 Model B+ that runs my sprinkler system. It replaces OpenSprinkler with a small, purpose-built system and, eventually, a local touchscreen for running each zone.

The full plan, hardware notes and safety rules are in [`PLAN.md`](PLAN.md). This page is the short version.

## Why

OpenSprinkler on full Debian works, but it's a 64 GB general-purpose OS doing one job. The goal is a system that:

- **boots fast and survives power cuts** (small image, read-only root),
- **can never leave a valve stuck open** (relays forced off at power-on, a hard cap on run time, one zone at a time, hardware watchdog),
- **has a simple touchscreen UI** right at the controller, no phone or browser needed.

## The hardware

![hobbes and its relay board](docs/hardware/pi-and-relay-board.jpg)

- **Raspberry Pi 3 Model B+**, no add-on board.
- **Generic 8-channel relay board**, wired straight to the Pi's GPIO pins with jumper wires. It's high-trigger: a pin going high turns its relay on.
- **7 active zones** (zone 5 is unused). The zone-to-GPIO map came from the existing OpenSprinkler config and is in `PLAN.md`.
- **No real-time clock.** Time comes from the internet after a power outage, and scheduled watering waits until the clock has synced.
- **Touchscreen:** a ROADOM 10.1" 1024×600 HDMI panel with USB touch. Display and touch both work with the current image.

## Progress so far

| Phase | Status |
|---|---|
| 0. Back up OpenSprinkler | ✅ Settings, web UI export and a full SD card image saved locally (not in git) |
| 1. Hardware inventory | ✅ Relay board, pin map, screen and time source all decided |
| 2. Minimal image boots | ✅ Boots on hobbes; Wi-Fi, SSH, time sync, display, touch and every relay checked |
| 3. Zone daemon | ✅ `zoned` (Rust) runs the relays; safety tests passed on hobbes |
| 4. Touch UI | ✅ Slint (Rust): manual runs and schedule editing on the touchscreen |
| 5. Hardening | 🔶 Read-only root and `/data` partition done; A/B updates next |
| Extras | ✅ Screen-saver clock, run log, rain delay, seasonal %, phone control at http://hobbes.local |

The first image includes Wi-Fi, SSH (key-only, as `root`), internet time with a saved clock for boots without a network, command-line GPIO tools for testing relays by hand, and the KMS display driver plus `modetest` and `evtest` for checking the screen. Its boot config holds every zone relay off from the moment the Pi powers on.

## How it's built

The image is built with [Buildroot](https://buildroot.org) **2026.02.3** (long-term-support release) inside Docker, so it builds on a Mac. It isn't based on an existing distribution; Buildroot compiles exactly the pieces we chose: Raspberry Pi's Linux 6.12 kernel, glibc, BusyBox, plus wpa_supplicant, Dropbear, chrony and libgpiod.

```sh
# one-time: per-site secrets (git-ignored)
mkdir -p secrets
cp secrets.example/wpa_supplicant.conf secrets/   # fill in Wi-Fi name and password
cat ~/.ssh/<your-key>.pub > secrets/authorized_keys

make image            # → out/sdcard.img
```

The first build takes about 20 minutes, since it compiles its own toolchain. Later builds take about a minute. Other targets: `make menuconfig`, `make savedefconfig`, `make shell`, `make clean`.

### Repo layout

```
PLAN.md                    full plan, pin map, safety rules
Makefile                   Docker wrapper around Buildroot
docker/Dockerfile          build environment
scripts/build.sh           runs inside the container
br2-external/              Buildroot external tree
  configs/hobbes_defconfig   what goes into the image
  board/hobbes/              config.txt, cmdline.txt, post-build script, rootfs overlay
zoned/                     zone daemon and zonectl (Rust)
ui/                        touch UI, zoneui (Rust + Slint)
web/                       phone page server, zoneweb (Rust, std only)
secrets.example/           templates for git-ignored secrets/
docs/hardware/             photos
```

Not in git: `secrets/` (Wi-Fi password, SSH keys), `backup/` (OpenSprinkler backup and SD card image), `out/` (build output).

## Next steps

1. ~~Flash and boot~~ ✅ Booted on hobbes; Wi-Fi, SSH, time sync, display and touch verified.
2. ~~Check the relays~~ ✅ No relay lights during boot, and each zone switches the expected relay channel. Phase 2 is done.
3. **Phase 3, zone daemon:** a small C or Rust service that owns the relays and enforces the safety rules: max run time, one zone at a time, watchdog, and no schedules until time is synced. It will import the two OpenSprinkler programs ("Weekly" and "Critical spots").
4. **Phase 4, touch UI:** Slint (Rust) screens for the zone list, manual run, schedule editor and status. The display test works on the panel.
5. **Phase 5, hardening:** ~~read-only root and a separate `/data` partition~~ ✅; next, A/B updates that roll back automatically.

The original OpenSprinkler card now runs hobbes (the first card failed). Its full image is saved in `backup/`, so OpenSprinkler can still be restored by flashing it to any 64 GB card.
