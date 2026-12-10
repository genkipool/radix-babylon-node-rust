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

Made with `scripts/testdata/mainnet-corpus.py DATA_DIR` from the larger data that
`scripts/qa/real-data-tests.sh` reads; set the variables the tests document to run them on that
data instead.
