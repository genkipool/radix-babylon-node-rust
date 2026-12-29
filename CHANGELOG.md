# Change log

[Español](CHANGELOG.es.md) · [README](README.md) · [Roadmap](ROADMAP.md)

For whoever already runs `radixd` and updates it: what changes for them and what they have to do.
What each phase built is in its [page](docs/README.md#pages). No version of `radixd` has been
released yet, so the entries go by phase.

## F3 (December 2026)

**When you update** ([how to](docs/guides/install.md#what-to-do-next))

- The index's tables have changed. The first start empties the index and fills it again by itself;
  the API answers "not synced" meanwhile ([how long it takes](docs/phases/F3.md#4-measurements-before-and-after)).
- `radixd.toml` with both `keystore_password_credential` and `keystore_password_prompt = true` is now
  refused: they exclude each other. Leave one.
- A command given the same flag twice is refused; before, the last one won in silence.
- If you built `radixd` with `docker run` and `scripts/build/radixd.sh`, that command no longer works.
  Use `scripts/build/release.sh release-files` ([how to](README.md#the-same-files-as-a-release)).

**New**

- Every route of the Gateway API ([list](docs/phases/F3.md#every-route-of-the-gateway-api)).
- The API can be opened to other machines, with HTTPS and a share of the work for each client:
  [guide](docs/guides/open-the-api.md).
- `init` puts `radixd` in `/usr/local/bin`, with its `radix-cli` link, if they are not there.
- The fork of the Java node has a published release, so you no longer have to build it:
  [how to download it](https://github.com/genkipool/babylon-node/blob/HEAD/docs/guides/build.md#download-the-release).
- `radix-cli version` says 0.3.0; until now it always said 0.0.1.

**Changed**

- The installation guide now says that a node brought from `babylon-nodecli` needs both parts of the fork to
  have the API. Before, it named only `java.dist_dir`, which left the node with the official library
  ([how to](docs/guides/install.md#move-a-node-that-babylon-nodecli-runs)).
- The index answers about its last 8,000,000 versions, not 1,000,000
  ([what it costs](docs/phases/F3.md#5-differences-from-the-gateway)).
- With an official node, which cannot feed the index, `radixd` no longer spends hours filling an index that
  would never follow the ledger: it says so and leaves it empty. If the index was already filled, `radixd` says so too.
- With two nodes on the machine, `systemd stop` and `systemd restart` without `--type` act on the one
  that is running. Before, they always went to the first: a `restart` started it and stopped the other.
- Filling the index takes about half the memory at the peak on mainnet, in the same time
  ([how much](docs/guides/requirements.md#memory)).
- After starting again far behind the network, or with the node cut off from it, `radixd` could take an
  old ledger for the current one and answer from it. Now, once its last round is over five minutes old,
  it answers "not synced" to whoever asks about the present.
- When `radixd` stops, it still answers what comes on open connections for a quarter of a second, and
  says that they end. Before, a request sent at that moment could be left without an answer.
