#!/usr/bin/env bash
# Advisories, licences, sources and duplicates. The advisory database is fetched first, every
# time: a check against a stale local copy reports green on what it has not heard of.
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
command -v cargo-deny >/dev/null || { echo "cargo-deny missing: nothing checked counts as failure" >&2; exit 1; }
cargo deny fetch all || { echo "could not refresh the advisory database" >&2; exit 1; }
cargo deny check || exit 1
if command -v cargo-audit >/dev/null; then
    cargo audit --deny warnings || exit 1
else
    echo "cargo-audit missing (cargo install --locked cargo-audit)" >&2; exit 1
fi
