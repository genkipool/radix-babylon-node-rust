# Install a node

[Español](install.es.md) · [Docs index](../README.md)

How to put a node to work with `radixd` on a Linux machine with systemd: from nothing, or from one
that `babylon-nodecli` already runs. `radixd` is experimental: do not use it on a validator or on
any node you cannot afford to resync.

## What you need

- A machine that is big enough: [what machine a node needs](requirements.md).
- `radixd`, [built](../../README.md#build-and-check): `target/release/radixd`.
- The fork of the Java node, downloaded or built, in a folder called `DIR` here:
  [how to get the fork](../ARCHITECTURE.md#the-java-node-fork). The official release works too, but
  it cannot feed the index, so that node has no Gateway-compatible API.

## A new node

```sh
sudo target/release/radixd init --network=stokenet --dist=DIR
sudo radix-cli systemd start
```

`init` copies `radixd` to `/usr/local/bin`, where the service looks for it, and makes a link to it
named `radix-cli`, unless they are already there.

`init` makes the user, the files, the password of the node's key and the service; it never replaces
an installation. `systemd start` waits until the node answers. The node makes its key on the first
start and syncs from the network's own nodes.

| Option of `init` | What it changes |
|---|---|
| `--network=mainnet` | The network. |
| `--version=VERSION` | Downloads that official release and checks it, instead of `--dist`. It turns the index off. |
| `--type=validator` | A validator, which only takes part in consensus: no index and no API. |
| `--dir=DIR` | Where the node lives, instead of `/srv/radixd`. |
| `--tpm2`, `--ask-password` | The key's password is sealed to the machine's TPM2, or typed at each start and never kept. |

## Check that it works

```sh
sudo radix-cli status
sudo radix-cli doctor
curl -X POST -H 'content-type: application/json' -d '{}' \
  http://127.0.0.1:5208/status/gateway-status
```

`status` says how the node is, and `doctor` what to fix in the machine or the installation; it
changes nothing. Both need `sudo`, because only root and the node's user can read the configuration.

Until the index is filled for the first time
([how long it takes](../phases/F3.md#4-measurements-before-and-after)), every route of the API
answers `NotSyncedUpError` (500). The service log says when that starts and ends:

```sh
journalctl -u radixd -f
```

## Move a node that `babylon-nodecli` runs

`import` reads the old installation and changes nothing in it. The node keeps its key and its data.

```sh
sudo install -m 755 target/release/radixd /usr/local/bin/radixd
sudo ln -sf radixd /usr/local/bin/radix-cli
sudo radix-cli import > radixd.toml
head -8 radixd.toml
```

The first lines of the file are the steps that remain, written for your machine: save the file,
install the service, stop the old one, start `radixd`, and how to go back. Follow them in that order:
two processes must never run the same key.

The imported file keeps the old node's program, the official release, which cannot feed the index:
`radixd` sees it, does not fill the index and says so in its log. If you do not want the API, set
`enabled = false` under `[index]`. For the API, the node needs the two parts of the fork, and each part is
named in a different file: follow [the guide of the
fork](https://github.com/genkipool/babylon-node/blob/HEAD/docs/guides/build.md#if-radixd-already-runs-a-node-here).
One of those files is the environment file, which the old service also reads: to go back to the old
service, first undo your change in the environment file.

## A second node on the same machine

`init --type=` with the type the machine does not have yet adds a second node, which shares the
ledger of the first. Only one runs at a time: starting one stops the other.

```sh
sudo radix-cli init --network=stokenet --dist=DIR --type=validator
sudo radix-cli systemd start --type=validator
```

Without `--type`, `systemd stop` and `systemd restart` act on the one that is running, and
`systemd start` on the first. After a reboot the first node comes back.

The second node has its own settings, `/etc/radixd/validator.toml` or `/etc/radixd/full.toml`, and
its own service, `radixd-validator` or `radixd-full`. A command that takes a file reads the first
node's unless you give it: `sudo radix-cli doctor /etc/radixd/validator.toml`.

## What to do next

- Change a setting: [configuration reference](configuration.md).
- Let other machines use the API: [open the API](open-the-api.md).
- Update the node: `sudo radix-cli update check` says what there is, and `sudo radix-cli update apply
  VERSION --yes` installs it, going back by itself if the node does not come back healthy. It
  installs official releases, which replace the fork.
- Update `radixd`: read the [change log](../../CHANGELOG.md), build the new version, put it in
  place with `sudo install -m 755 target/release/radixd /usr/local/bin/radixd` and run
  `sudo radix-cli systemd restart`, which restarts the node too.
