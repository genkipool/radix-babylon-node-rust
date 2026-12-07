#!/usr/bin/env bash
# Tests never touch the network or a real machine: they run offline and, where the kernel allows
# an unprivileged user namespace, with no network interface at all.
set -uo pipefail
export LC_ALL=C
ulimit -c 0
cd "$(dirname "$0")/../.." || exit 1
cargo build --tests --all-features --offline -q || exit 1
if unshare -rn true 2>/dev/null; then
    echo "(no network: unshare -rn)"
    exec unshare -rn cargo test --all-features --offline
fi
echo "(unshare unavailable: offline only)"
exec cargo test --all-features --offline
