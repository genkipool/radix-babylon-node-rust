#!/usr/bin/env bash
# Runs the tests on data saved from a real node with the larger data set: those ignored by default
# (genesis, indexer), those that otherwise run on the small corpus in testdata/mainnet, and the
# comparisons with every answer recorded from the mainnet Gateway.
#
# DATA_DIR layout (all files saved from a mainnet node, in the forms the tests document):
#   n10a-575632398.b64.json   one N10a page starting at version 575632398
#   gen/p*.b64.json           N10a pages from version 1 (a few pages)
#   genesis-full/p*.b64.json  N10a pages from version 1, longer run (replay tests)
#   ep/p0*.b64.json           N10a pages across epoch changes; ep/proofs.json = epoch proofs
#   fee2/n*.b64.json          N10a pages; fee2/o*.json the same versions from /stream/transactions;
#   fee2/b*.json              the same with balance_changes=true; fee2/seed.json vault seed;
#   fee2/kv-owners.json       owner of each key-value store those pages write without making it
#   schemas/p*.b64.json       N10a pages of one transaction publishing a package with several schemas
set -uo pipefail
export LC_ALL=C
# Usage: scripts/qa/real-data-tests.sh [DATA_DIR]; default $RADIXD_REAL_DATA, then
# ../radixd-lab/real-data next to the repository. Output never shows the data's path.
cd "$(dirname "$0")/../.." || exit 1
D=${1:-${RADIXD_REAL_DATA:-../radixd-lab/real-data}}
unset RADIXD_REAL_DATA
if [ ! -d "$D" ]; then
    echo "NOT RUN: no real node data (set RADIXD_REAL_DATA to its directory)"
    exit 1
fi
D=$(cd "$D" && pwd) || exit 1
# Answers recorded from the mainnet Gateway (`RADIXD_RECORDINGS`, default ../gateway-recordings):
# only the api-compat tests read them, and the CLI refuses unknown RADIXD_* variables.
REC=${RADIXD_RECORDINGS:-../gateway-recordings}
unset RADIXD_RECORDINGS
list() { ls "$@" 2>/dev/null | sort -V | paste -sd,; }
fail=0
run() {
    local name=$1; shift
    local out
    out=$(env "$@" 2>&1)
    local rc=$?
    local passed
    passed=$(grep -oE 'test result: [a-z]+\. [0-9]+ passed' <<<"$out" | awk '{s+=$4} END {print s+0}')
    if [ $rc -ne 0 ] || [ "$passed" = 0 ]; then
        fail=1
        echo "FAIL  $name"
        grep -E 'panicked|error' <<<"$out" | head -5 | sed "s|$D|DATA_DIR|g; s|$HOME|~|g"
    else
        echo "ok    $name ($passed)"
    fi
}

gen=$(list "$D"/gen/p*.b64.json)
full=$(list "$D"/genesis-full/p*.b64.json)
n=$(list "$D"/fee2/n*.b64.json)
o=$(list "$D"/fee2/o*.json)
b=$(list "$D"/fee2/b*.json)
ep=$(list "$D"/ep/p0*.b64.json)
proofs=$(python3 -I - "$D/ep/proofs.json" <<'EOF'
import json, sys
ps = json.load(open(sys.argv[1]))["page"]
def f(p):
    h = p["ledger_header"]
    x = h["hashes"]
    return "%d:%s:%s:%s" % (h["state_version"], x["state_tree_hash"], x["transaction_tree_hash"], x["receipt_tree_hash"])
print(f(ps[0]) + "|" + ";".join(f(p) for p in ps[1:]))
EOF
) || fail=1

run "one page decodes, re-encodes and parses" \
    RADIXD_N10A_PAGE="$D/n10a-575632398.b64.json" RADIXD_N10A_FROM=575632398 \
    cargo test -q -p radixd-ledger-types -p radixd-ledger-source -- --include-ignored a_real_page
run "pages from genesis verify" RADIXD_N10A_PAGES="$gen" \
    cargo test -q -p radixd-ledger-types -- --include-ignored real_pages_from_genesis_verify
run "epoch proofs chain their signatures" RADIXD_PROOFS="$D/ep/proofs.json" \
    cargo test -q -p radixd-ledger-types -- --include-ignored real_epoch_proofs_chain
run "pages reach the next epoch proofs" \
    RADIXD_ANCHOR="${proofs%%|*}" RADIXD_EXPECT="${proofs#*|}" RADIXD_N10A_PAGES="$ep" \
    cargo test -q -p radixd-ledger-types -- --include-ignored real_pages_reach
run "indexer from genesis (pipeline, replay, restart)" RADIXD_N10A_PAGES="$full" \
    cargo test -q --release -p radixd-indexer --no-fail-fast -- --include-ignored \
    --skip fee_rows_equal_the_node_s_own_fee_summary
# The fee rows pair each page with the node's own stream for the same versions: the same pages
# as the ingest check below, never the genesis run's.
run "indexer fee rows match the node" \
    RADIXD_N10A_PAGES="$n" RADIXD_OFFICIAL_PAGES="$o" RADIXD_VAULT_SEED="$D/fee2/seed.json" \
    RADIXD_KV_OWNERS="$D/fee2/kv-owners.json" \
    cargo test -q -p radixd-indexer --test fees_from_mainnet -- --include-ignored
run "fees and vault balances match the node" RADIXD_N10A_PAGES="$n" RADIXD_OFFICIAL_PAGES="$o" \
    cargo test -q -p radixd-ingest --no-fail-fast -- --include-ignored derived_fees vault_balances_match
run "balance changes match the node" \
    RADIXD_N10A_PAGES="$n" RADIXD_BALANCE_PAGES="$b" RADIXD_VAULT_SEED="$D/fee2/seed.json" \
    cargo test -q -p radixd-ingest -- --include-ignored entity_changes_match
if [ -d "$REC" ]; then
    run "answers recorded from the mainnet Gateway come out the same" \
        RADIXD_RECORDINGS="$(cd "$REC" && pwd)" cargo test -q -p radixd-api-compat -- recorded the_gateway_status_names_radixd
else
    fail=1
    echo "NOT RUN: no recorded Gateway answers (set RADIXD_RECORDINGS to their directory)"
fi
exit $fail
