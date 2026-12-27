#!/usr/bin/env bash
# Advisories, licences, sources and duplicates. The advisory database is fetched first, every
# time: a check against a stale local copy reports green on what it has not heard of.
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
command -v cargo-deny >/dev/null || { echo "cargo-deny missing: nothing checked counts as failure" >&2; exit 1; }
# RUSTSEC-2026-0620 (curve25519-dalek 4.1.3) is ignored because its AVX-512 backend only exists
# in nightly builds: make that a checked fact, not an assumption.
rustc -V | grep -q nightly && { echo "the toolchain is nightly: RUSTSEC-2026-0620 would apply" >&2; exit 1; }
# cargo-deny keeps a git copy of its data under the temporary directory. The system prunes old files
# from /tmp one by one, and cargo-deny cannot mend a copy left in pieces: keep it where nothing does.
deny_tmp="${CARGO_TARGET_DIR:-$PWD/target}/cargo-deny-tmp"
mkdir -p "$deny_tmp" || exit 1
export TMPDIR="$deny_tmp"
cargo deny fetch all || { echo "could not refresh the advisory database" >&2; exit 1; }
cargo deny check || exit 1
if command -v cargo-audit >/dev/null; then
    cargo audit --deny warnings || exit 1
else
    echo "cargo-audit missing (cargo install --locked cargo-audit)" >&2; exit 1
fi
