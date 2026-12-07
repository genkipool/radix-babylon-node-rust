#!/usr/bin/env bash
# A gate whose subject does not exist yet. It passes only while the subject is truly absent; the
# moment it appears anywhere in the workspace this stub fails, so the real gate must be written.
#   pending.sh <conformance|memory|parity|benches>
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
present() {
    case "$1" in
        conformance) [ -n "$(find conformance -type f 2>/dev/null | head -1)" ] ;;
        memory) [ -d crates/memory-budget ] || grep -rqs 'memory_budget' crates --include='*.rs' ;;
        parity) ls port-map* >/dev/null 2>&1 || ls -d crates/{consensus,p2p,sync,mempool-relay} >/dev/null 2>&1 ;;
        benches) [ -n "$(find crates -type d -name benches 2>/dev/null | head -1)" ] \
                 || grep -qsE '^\[\[bench\]\]|^criterion' crates/*/Cargo.toml Cargo.toml ;;
        *) echo "unknown subject $1" >&2; return 0 ;;
    esac
}
declare -A waits=([conformance]="recorded Gateway cases (F3)" [memory]="a running radixd (F1, plan §4.4)"
       [parity]="a unit declared ported (plan §4.11)" [benches]="criterion benchmarks of a hot path")
if present "$1"; then
    echo "$1 now exists in the workspace: replace scripts/qa/pending.sh $1 with the real gate" >&2
    exit 1
fi
echo "NOT YET APPLICABLE: waits for ${waits[$1]}"
