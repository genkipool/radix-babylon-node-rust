#!/usr/bin/env bash
# Tests never touch the network or a real machine: they run offline and, where the kernel allows
# an unprivileged user namespace, with no network interface at all.
set -uo pipefail
export LC_ALL=C
ulimit -c 0
cd "$(dirname "$0")/../.." || exit 1
cargo build --tests --all-features --offline -q || exit 1
# A new network namespace has no route out; its loopback is brought up so tests can run local
# fake servers on 127.0.0.1.
run() {
    if unshare -rn true 2>/dev/null; then
        unshare -rn sh -c 'ip link set lo up && exec "$@"' -- "$@"
    else
        "$@"
    fi
}
unshare -rn true 2>/dev/null && echo "(no network but loopback: unshare -rn)" || echo "(unshare unavailable: offline only)"
run cargo test --all-features --offline || exit 1
# The validator's build, without the index (`radixd run` must still run and say why).
run cargo test -p radix-babylon-node-rust --no-default-features --offline || exit 1
# The measurement harness's own tests (bench/test_*.py), without writing bytecode into the tree.
(cd bench && run python3 -B -m unittest -q) || exit 1
