# Mainnet Gateway answers

What the official Babylon Gateway (C#, 1.10.7) on mainnet answered, kept for the conformance
tests of `radixd-api-compat` to compare with. They are read when a test runs, never compiled into
a crate (`scripts/qa/anti-stubs.sh`).

- `request-answers.jsonl`: odd request bodies on every route and the errors the Gateway listed
  (in its order), or null where it read the body.
- `key-json-found.jsonl`: real keys of each kind given as programmatic JSON and as variants of
  it, and what the Gateway found for each.
