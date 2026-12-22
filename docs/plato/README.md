# plato: the internet side of the phone page

plato (192.168.1.2, Raspbian 12) runs the nginx that serves
https://water.anthemapps.com and https://water.jaredwillden.com. The router
(OPNsense) forwards ports 80 and 443 to plato. These are copies of the files
on plato, kept here for reference; edit them there, then copy back.

| File here | On plato |
|---|---|
| `water.anthemapps.com` | `/etc/nginx/sites-available/water.anthemapps.com` (linked from `sites-enabled`) |
| `hobbes-pin.conf` | `/etc/fail2ban/filter.d/hobbes-pin.conf` |
| `hobbes.local` | `/etc/fail2ban/jail.d/hobbes.local` |

**nginx** passes both names to zoneweb on hobbes (`http://192.168.1.7:80`;
OpenSprinkler used 8080). It adds `X-Real-IP` and `X-Forwarded-Proto`, which
zoneweb uses to log the real address and mark the cookie Secure. The water
site has its own access log, `/var/log/nginx/water.access.log`.

**fail2ban** watches that log. A wrong PIN (401) or a login during zoneweb's
lockout (429) counts as a failure; 5 in an hour blocks the address on ports
80 and 443 for a day, longer for repeat offenders (up to 4 weeks). The home
network, 192.168.1.0/24, is never blocked.

Two layers, two jobs: zoneweb's own lockout slows guessing for everyone
(it can't tell addresses apart behind the proxy), and fail2ban shuts out the
address doing the guessing.

```sh
sudo fail2ban-client status hobbes-pin             # failures and blocked addresses
sudo fail2ban-client set hobbes-pin unbanip 1.2.3.4
sudo fail2ban-regex /var/log/nginx/water.access.log /etc/fail2ban/filter.d/hobbes-pin.conf
```

fail2ban removes the date from each line before matching, so the filter must
allow an empty `[]` where the timestamp was.

From inside the house these names don't load: OPNsense has NAT reflection
off. Use http://hobbes.local at home.
