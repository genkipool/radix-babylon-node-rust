#!/usr/bin/env bash
# Measurement harness, API load (plan §6): read-only Core API routes at rising concurrency with oha.
# Requests oha cuts at the end of each step ("aborted due to deadline") are not errors.
# Stops climbing a route once errors pass 1 % or p99 passes the SLO, so a node in use is not
# pushed further than needed to find its limit.
#
#   load.sh <base-url> <network> <account> <resource> <out-dir> [seconds-per-step]
set -uo pipefail
export LC_ALL=C
base=$1 net=$2 acct=$3 res=$4 out=$5 secs=${6:-20}
SLO_P99=0.5
mkdir -p "$out"
top=$(curl -s -m10 -X POST "$base/core/status/network-status" -H 'Content-Type: application/json' \
      -d "{\"network\":\"$net\"}" | jq -r '.current_state_identifier.state_version' 2>/dev/null)
case "$top" in ''|null|*[!0-9]*) echo "the node did not answer network-status at $base; nothing was loaded" >&2; exit 2 ;; esac
declare -A body=(
  [status__network-status]="{\"network\":\"$net\"}"
  [lts__state__account-fungible-resource-balance]="{\"network\":\"$net\",\"account_address\":\"$acct\",\"resource_address\":\"$res\"}"
  [lts__stream__account-transaction-outcomes]="{\"network\":\"$net\",\"account_address\":\"$acct\",\"from_state_version\":1,\"limit\":50}"
  [stream__transactions]="{\"network\":\"$net\",\"from_state_version\":$((top - 5000)),\"limit\":100}"
)
printf '%-48s %4s %9s %8s %8s %8s %7s\n' route conc rps p50_ms p99_ms max_ms err%
for name in "${!body[@]}"; do
    route="/core/${name//__//}"
    for c in 1 8 32 64; do
        f="$out/$name.c$c.json"
        oha -z "${secs}s" -c "$c" -m POST -H 'Content-Type: application/json' -d "${body[$name]}" \
            --no-tui --output-format json "$base$route" >"$f" 2>/dev/null
        read -r rps p50 p99 mx ok total < <(jq -r '[.summary.requestsPerSec, .latencyPercentiles.p50, .latencyPercentiles.p99,
              .summary.slowest, (.statusCodeDistribution["200"] // 0), ([.statusCodeDistribution[]] | add // 0)
              + ([.errorDistribution | to_entries[] | select(.key != "aborted due to deadline") | .value] | add // 0)] | @tsv' "$f")
        err=$(awk -v o="$ok" -v t="$total" 'BEGIN{print (t>0)?(100*(t-o)/t):100}')
        printf '%-48s %4d %9.1f %8.1f %8.1f %8.1f %7.2f\n' "$route" "$c" "$rps" "$(awk -v x="$p50" 'BEGIN{print x*1000}')" \
            "$(awk -v x="$p99" 'BEGIN{print x*1000}')" "$(awk -v x="$mx" 'BEGIN{print x*1000}')" "$err"
        awk -v e="$err" -v p="$p99" -v s="$SLO_P99" 'BEGIN{exit !(e > 1 || p > s)}' && break
    done
done
exit 0
