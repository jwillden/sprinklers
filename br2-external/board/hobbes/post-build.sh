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
install -m 0600 "$SECRETS/authorized_keys" "$TARGET_DIR/root/.ssh/authorized_keys"
