# Mainnet Gateway answers

What the official Babylon Gateway (C#, 1.10.7) on mainnet answered, kept for the conformance
tests of `radixd-api-compat` to compare with. They are read when a test runs, never compiled into
a crate (`scripts/qa/anti-stubs.sh`).

- `request-answers.jsonl`: odd request bodies on every route (1162; the 60 after the first 735,
  typed lists and values and text after the end, 2026-12-15; the 48 before the last 163, `key_json` bodies
  that end inside the loaded value, odd `kind` tokens and comments, 2026-12-16; the last 163,
  `/stream/transactions`, 2026-12-26) and the errors the
  Gateway listed (in its order), or null where it read the body.
- `key-json-found.jsonl`: real keys of each kind given as programmatic JSON and as variants of
  it, and what the Gateway found for each.
- `role-badges.jsonl.zst`: `/extensions/entities-by-role-requirement/lookup` for 270 of the badges
  the access rules of `genesis-1`, `schemas-0` and `schemas-1` ask for (recorded 2026-12-26), with
  the entities first seen at those pages' versions.
- `genesis-holders.jsonl.zst`: what each holder of a resource had at version 9, the end of genesis,
  from `/state/entity/details` (recorded 2026-12-26): its amount and the version last written.
- `package-blueprints.jsonl.zst`, `package-codes.jsonl.zst`: `/state/package/page/blueprints` and
  `/state/package/page/codes` for every package genesis publishes, at version 9, and pages of the
  resource package (request, status, answer without its trace id).
- `entity-schemas.jsonl.zst`: `/state/entity/page/schemas` at version 9 for the same packages and
  the entities of `entity-details-genesis.jsonl.zst`, pages of the resource package and odd
  requests (request, status, answer without its trace id; 2026-12-26).
- `pool-states.json`: the `state` of one `OneResourcePool`, one `TwoResourcePool` and one
  `MultiResourcePool` in `/state/entity/details` (2026-12-15).
- `entity-details-genesis.jsonl.zst`: `/state/entity/details` at version 9 (end of genesis) for 47
  global entities genesis creates (2026-12-15) and 44 internal ones (42 vaults, 2 key-value
  stores; 2026-12-16), every opt-in on, at both aggregation levels (request, status, answer
  without its trace id).
- `vault-details.jsonl.zst`: the current `/state/entity/details` (aggregation `Vault`, ids
  included) of 228 non-fungible vaults and 42 fungible ones (2026-12-16).
- `component-royalty-configs.jsonl.zst`: the `royalty_config` (method rules, in the Gateway's
  order) of 12 components with method royalties in the `/state/entity/details` answers recorded
  on 5 December 2026 on mainnet and Stokenet; for the one whose rules were rewritten after
  instantiation, every write its receipts made (`/stream/transactions`, 2026-12-16).
- `two-way-links.jsonl.zst`: 646 entities at state version 580149919 (2026-12-26), everything
  their links name among them: each one's metadata about dApps and about who issues it
  (`raw_hex`), the state of the pools and validators, the supply of their units, and the dApp
  links and `native_resource_details` the Gateway gave; then their 216 vaults' balances.
- `access-controllers.jsonl.zst`: 100 states of the 59 access controllers of mainnet (36) and
  Stokenet (23), `network` says which: the substate as a node keeps it, at the version that wrote
  it, and the `state` the Gateway gives then; then each one's recovery badge, with its
  `access_controller` metadata (`raw_hex`) and its `native_resource_details` (2026-12-26). Of
  Stokenet's, only what a pruned node still had.
- `metadata-values.jsonl.zst`: up to three distinct metadata item values of each of the 32
  types (`raw_hex`, `programmatic_json`, `typed`) from the metadata pages recorded on 5 December
  2026 on mainnet and, for the types mainnet pages did not show, on Stokenet (`network` says
  which).
- `sbor-roundtrip.jsonl.zst`: 317 real SBOR values (keys and values of key-value stores,
  non-fungible data) with the `programmatic_json` and `raw_hex` the Gateway wrote for each
  (2026-12-15).
- `address-edges.jsonl.zst`: addresses the request validation lets through but that name no
  entity (HRP of another kind or of none, mismatched entity byte, upper case, 29 or 31 bytes)
  on every route with an address, and the Gateway's answer to each (2026-12-15).
- `non-fungible-vault-pages.jsonl.zst`: every `/state/entity/page/non-fungible-vaults` (228) and
  `/state/entity/page/non-fungible-vault/ids` (228) answer recorded on 5 December 2026 that fits
  one page (route, request, answer).
- `proposer-timestamps.txt.zst`: every distinct `proposer_round_timestamp` in the answers
  recorded from the Gateway on 5–7 December 2026 (1 206, with 0 to 3 digits of fraction), as
  it wrote them.
- `old-rounds.json.zst`: mainnet's first 2,000 transactions as rounds see them. `kinds`: what a node
  says each one is, with the epoch, the round and the proposer's time (Unix ms) of those that start a
  round; `genesis`: the clock and the epoch the second one sets; `from`: what the mainnet Gateway
  gives first for `from_ledger_state` selectors that fall there; `transactions`: four of them whole,
  as the node and as the Gateway tell them.
- `committed-details.json.zst`: eight `/transaction/committed-details` answers (every opt-in the
  request says; 5 and 25 December 2026), with what a mainnet node said of each transaction
  (`/core/transaction/status`, `/core/stream/transactions`; of the eight transactions before it,
  only the round updates) and the index rows about the entities they touched.
- `manifest-classes.jsonl.zst`: 124 transactions of every manifest class and age
  (`raw_hex`, `manifest_classes`) from `/stream/transactions` (2026-12-25).
- `manifest-uses.jsonl.zst`: first the versions that 88 filters of `/stream/transactions` by what a
  manifest uses gave (the accounts withdrawn from, deposited into, with and without calls of their
  owner, the badges and the resources), then the 570 transactions in them (`raw_hex`, and whether
  they succeeded: a failed one is under no use) (2026-12-26).
- `tx-markers.jsonl.zst`: 410 questions to `/stream/transactions`, one filter each, over the
  versions of the mainnet corpus' `epoch-<i>` and `n10a-<i>` pages (`from`, `to`, `filter`), with
  every version the Gateway listed (2026-12-26).
