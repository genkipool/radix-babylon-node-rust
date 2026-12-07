#!/usr/bin/env bash
# Tests never touch the network or a real machine: they run offline and, where the kernel allows
# an unprivileged user namespace, with no network interface at all.
set -uo pipefail
export LC_ALL=C
ulimit -c 0
cd "$(dirname "$0")/../.." || exit 1
cargo build --tests --all-features --offline -q || exit 1
run() { if unshare -rn true 2>/dev/null; then unshare -rn "$@"; else "$@"; fi; }
unshare -rn true 2>/dev/null && echo "(no network: unshare -rn)" || echo "(unshare unavailable: offline only)"
run cargo test --all-features --offline || exit 1
# The measurement harness's own tests (bench/test_*.py), without writing bytecode into the tree.
(cd bench && run python3 -B -m unittest -q) || exit 1
