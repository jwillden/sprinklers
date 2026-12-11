# Secrets

The build reads site-specific secrets from `secrets/` (git-ignored). To set up:

```sh
mkdir -p secrets
cp secrets.example/wpa_supplicant.conf secrets/   # then edit SSID and password
cat ~/.ssh/id_localnetwork.pub > secrets/authorized_keys
```

- `wpa_supplicant.conf`: installed as `/etc/wpa_supplicant.conf`.
- `authorized_keys`: SSH public keys allowed to log in as `root`.
