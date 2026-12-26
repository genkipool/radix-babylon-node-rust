# Mainnet corpus

Public Radix mainnet ledger data for the tests that compare radixd with a real node. It runs on
every `cargo test` (crate `radixd-testdata`), so they are not only run by hand.

- `n10a-<i>.json.zst`: N10a pages (`/stream/ledger-transactions`, base64), ten runs of 120
  transactions between versions 150 000 000 and 150 010 000, each the run with the most user
  transactions in its 1000 (71 user transactions in all; the rest are round changes).
- `stream-<i>.json.zst`: the same versions from the node's `/stream/transactions`.
- `balances-<i>.json.zst`: the same with `balance_changes=true`.
- `vault-seed.json.zst`: the vaults made before those versions (Engine State API).
- `n10a-recent.json.zst`: 120 transactions from version 575 632 398, for the decoding tests.
- `epoch-proofs.json.zst`: epoch proofs from `/stream/proofs`.
- `epoch-<i>.json.zst`: N10a pages from the first epoch proof through the next two (versions
  278 729 926 to 278 735 925).
- `epoch-vault-seed.json.zst`: the 219 vaults those pages touch without making them, with their
  owner chain and resource, recorded from the mainnet Gateway with
  `scripts/testdata/epoch-vault-seed.py` (the vaults to record are listed by an ignored test in
  `crates/indexer/tests/epoch_pages_from_mainnet/to_record.rs`).
- `kv-owners.json.zst`: the key-value stores the `n10a-<i>` and `epoch-<i>` pages write without
  making them, each with the component that owns it (mainnet Gateway, `ancestor_identities`).
- `tracker-reset-<i>.json.zst`: N10a pages of the whole of epoch 32816 (versions 123 499 to
  125 074); its last transaction, the change to epoch 32817, discards the transaction tracker's
  oldest partition (the engine's one change to a partition as a whole). `tracker-proofs.json.zst`:
  the epoch proofs that start and end it.
- `proof-kinds.json.zst`: one proof of each kind `/stream/proofs` gives (inside an epoch, starting
  a protocol update, a protocol update's own), with the epoch proofs announcing the sets that sign
  them.
- `schemas-<i>.json.zst`: N10a pages of one transaction each, publishing a package with several
  schemas (version 958, three schemas; version 42 672 513, two).

Made with `scripts/testdata/mainnet-corpus.py DATA_DIR` from the larger data that
`scripts/qa/real-data-tests.sh` reads; set the variables the tests document to run them on that
data instead.
