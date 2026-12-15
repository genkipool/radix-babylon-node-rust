# Mainnet Gateway answers

What the official Babylon Gateway (C#, 1.10.7) on mainnet answered, kept for the conformance
tests of `radixd-api-compat` to compare with. They are read when a test runs, never compiled into
a crate (`scripts/qa/anti-stubs.sh`).

- `request-answers.jsonl`: odd request bodies on every route and the errors the Gateway listed
  (in its order), or null where it read the body.
- `key-json-found.jsonl`: real keys of each kind given as programmatic JSON and as variants of
  it, and what the Gateway found for each.
- `package-blueprints.jsonl.zst`, `package-codes.jsonl.zst`: `/state/package/page/blueprints` and
  `/state/package/page/codes` for every package genesis publishes, at version 9, and pages of the
  resource package (request, status, answer without its trace id).
- `pool-states.json`: the `state` of one `OneResourcePool`, one `TwoResourcePool` and one
  `MultiResourcePool` in `/state/entity/details` (2026-12-15).
- `entity-details-genesis.jsonl.zst`: `/state/entity/details` at version 9 (end of genesis) for 47
  entities genesis creates, every opt-in on, at both aggregation levels (request, status, answer
  without its trace id; 2026-12-15).
