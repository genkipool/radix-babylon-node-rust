# Open the API to other machines

[Español](open-the-api.es.md) · [Docs index](../README.md)

`radixd` answers its Gateway-compatible API only on the machine it runs on. This guide opens it to
wallets, dApps and web pages elsewhere. It needs a full node with its index filled
([install a node](install.md)); every key named here is in the
[configuration reference](configuration.md#public-the-api-for-other-machines).

## 1. Choose who holds the certificate

Wallets and web pages need HTTPS, so your node needs a name (`api.example.org` here) that leads to it
and a certificate for that name.

| Way | When |
|---|---|
| `radixd` holds it | Nothing else on the machine serves web pages. |
| A reverse proxy holds it | You already have one (nginx, Caddy, HAProxy), or you want HTTP/2: `radixd` speaks HTTP/1.1 only. |

Either way, the settings of step 2 go in `/etc/radixd/radixd.toml`, with `public_http` at the top of
the file, above the first `[section]`. If the full node is the
[second on the machine](install.md#a-second-node-on-the-same-machine), its file is
`/etc/radixd/full.toml`: use that one here and in step 3, also after `doctor`, and `radixd-full` in
`journalctl`.

## 2a. With the certificate in `radixd`

certbot keeps its files where only root reads them. Let it hand them over each time it gets or renews
the certificate. Save this as `/usr/local/sbin/radixd-certificate`, executable, with the user
the service runs as in place of `radixd` if it is another one (`User=` in the output of
`systemctl cat radixd`; `init` makes `radixd`), and ask for the certificate once (certbot needs port 80):

```sh
#!/bin/sh
# Leaves each new certificate where radixd reads it.
set -e
install -d -o radixd -m 700 /etc/ssl/radixd
cd "$RENEWED_LINEAGE"
install -o radixd -m 600 fullchain.pem privkey.pem /etc/ssl/radixd/
```

```sh
sudo certbot certonly --standalone -d api.example.org \
  --deploy-hook /usr/local/sbin/radixd-certificate
```

Then write this in the settings file:

```toml
public_http = true

[public]
certificate = "/etc/ssl/radixd/fullchain.pem"
private_key = "/etc/ssl/radixd/privkey.pem"
```

The renewed certificate is used without a restart.

## 2b. Behind a reverse proxy

Give `radixd` an address that only the proxy reaches. With the proxy on this same machine, write this
in the settings file:

```toml
public_http = true

[public]
bind = "127.0.0.1:5209"
```

Point the proxy at that address and have it add each client's address to `X-Forwarded-For`. A proxy on
this machine is believed without being listed. If it is on another machine, give `bind` an address
that machine reaches and list the proxy in `trusted_proxies`; if it is not in that list, all its
clients share the limits of a single one.

## 3. Apply it and check

```sh
sudo radix-cli config check /etc/radixd/radixd.toml
sudo radix-cli systemd restart
sudo radix-cli doctor
```

`doctor` checks the certificate, and warns when there is neither certificate nor proxy: in that case
anyone on the way can read and change the answers. If `radixd` holds the certificate, open port 5209
in your firewall and router. Then ask from another machine (behind a proxy, at the proxy's port:
without `:5209` if it is 443):

```sh
curl -X POST -H 'content-type: application/json' -d '{}' \
  https://api.example.org:5209/status/gateway-status
```

If nothing answers, look at `journalctl -u radixd`: if it says that the API is open, what is missing
is outside `radixd` (the name, the firewall, the router or the proxy).

## 4. What each client gets

Each client has a share of the node's work, so that none can take it all. A client that spends its share
gets `429`, and in `Retry-After` the seconds to wait. The shares are changed with
`public.client_work_ms` and `public.client_saved_ms`. The programs of this machine keep using
`127.0.0.1:5208`, without those limits.

## Close it again

Set `public_http = false` and restart: `sudo radix-cli systemd restart`.
