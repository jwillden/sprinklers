#!/bin/sh
# Install per-site secrets (Wi-Fi credentials, SSH public keys) that are kept
# out of git. Copy secrets.example/ to secrets/ and fill it in.
set -eu

BOARD_DIR="$(cd "$(dirname "$0")" && pwd)"
SECRETS="$BOARD_DIR/../../../secrets"

for f in wpa_supplicant.conf authorized_keys; do
    if [ ! -s "$SECRETS/$f" ]; then
        echo "ERROR: missing secrets/$f (see secrets.example/)" >&2
        exit 1
    fi
done

install -D -m 0600 "$SECRETS/wpa_supplicant.conf" "$TARGET_DIR/etc/wpa_supplicant.conf"
install -d -m 0700 "$TARGET_DIR/root/.ssh"

# The root filesystem is read-only. /data is the mount point for the writable
# partition (S00data), and SSH host keys live there so they survive reboots.
install -d "$TARGET_DIR/data"
ln -snf /data/dropbear "$TARGET_DIR/etc/dropbear"
install -m 0600 "$SECRETS/authorized_keys" "$TARGET_DIR/root/.ssh/authorized_keys"

# Buildroot's tzdata links zoneinfo/America -> posix/America. Jiff (zoned's
# time library) skips posix/ and treats a linked directory as a file, so it
# can't find "America/Denver" by name. Move the real directories into place
# and drop the posix/ and right/ copies, which nothing here uses.
ZONEINFO="$TARGET_DIR/usr/share/zoneinfo"
if [ -d "$ZONEINFO/posix" ]; then
	for link in "$ZONEINFO"/*; do
		target="$(readlink "$link")" || continue
		case "$target" in
			posix/*) rm "$link" && mv "$ZONEINFO/$target" "$link" ;;
		esac
	done
	rm -rf "$ZONEINFO/posix" "$ZONEINFO/right"
fi
