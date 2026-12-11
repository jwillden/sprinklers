#!/bin/sh
# Runs inside the build container (see Makefile). With no argument, builds the
# image and copies it to out/; otherwise runs the given Buildroot make target.
set -eu

BR=/work/buildroot
OUT=/work/output
EXT=/src/br2-external

# Fetch (or switch to) the pinned Buildroot release.
if [ "$(cat "$BR/.br-version" 2>/dev/null)" != "$BR_VERSION" ]; then
    rm -rf "$BR"
    git clone --quiet --depth 1 --branch "$BR_VERSION" \
        https://gitlab.com/buildroot.org/buildroot.git "$BR"
    echo "$BR_VERSION" > "$BR/.br-version"
fi

cd "$BR"
# Apply the committed defconfig on first build or when it changed, but not
# otherwise, so `make menuconfig` changes survive until `make savedefconfig`.
if [ ! -f "$OUT/.config" ] || [ "$EXT/configs/hobbes_defconfig" -nt "$OUT/.config" ]; then
    make -s O="$OUT" BR2_EXTERNAL="$EXT" hobbes_defconfig >/dev/null
fi

if [ $# -gt 0 ]; then
    make O="$OUT" "$@"
    exit
fi

make O="$OUT"

mkdir -p /src/out
cp "$OUT/images/sdcard.img" /src/out/sdcard.img
echo
echo "Built out/sdcard.img ($(du -h /src/out/sdcard.img | cut -f1))"
