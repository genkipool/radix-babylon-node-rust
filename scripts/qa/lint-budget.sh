#!/usr/bin/env bash
# Lint ratchet: warnings per lint may go down, never up (lint-budget.txt). Deny-level lints are
# already zero and fail clippy itself.
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
BUDGET=scripts/qa/lint-budget.txt
json="${CLIPPY_JSON:-}"
if [ -z "$json" ]; then
    json=$(mktemp); trap 'rm -f "$json"' EXIT
    cargo clippy --all-targets --all-features --message-format=json >"$json" 2>/dev/null || { echo "clippy failed" >&2; exit 1; }
fi
jq -eR 'fromjson? | select(.reason == "build-finished") | .success' "$json" | grep -qx true \
    || { echo "clippy did not finish well: the debt cannot be counted" >&2; exit 1; }
now=$(jq -rR 'fromjson? | select(.reason == "compiler-message") | .message
        | select(.level == "warning" and .code != null)
        | [.code.code, ((.spans[0] // {}) | "\(.file_name):\(.line_start)")] | @tsv' "$json" \
      | sort -u | cut -f1 | sort | uniq -c | awk '{print $1"\t"$2}')
if [ "${1:-}" = --update ]; then
    { echo "# count<TAB>lint; may only shrink. Regenerate: scripts/qa/lint-budget.sh --update"; [ -n "$now" ] && echo "$now"; } >"$BUDGET"
    exit 0
fi
fail=0
while IFS=$'\t' read -r n lint; do
    [ -z "${lint:-}" ] && continue
    allowed=$(awk -F'\t' -v l="$lint" '$2 == l {print $1}' "$BUDGET")
    if [ "$n" -gt "${allowed:-0}" ]; then echo "REGRESSION $lint: $n (budget ${allowed:-0})" >&2; fail=1; fi
done <<<"$now"
while IFS=$'\t' read -r allowed lint; do
    case "$allowed" in ''|\#*) continue ;; esac
    n=$(awk -F'\t' -v l="$lint" '$2 == l {print $1}' <<<"$now")
    [ "${n:-0}" -lt "$allowed" ] && { echo "STALE $lint: $n (budget $allowed): lower it with --update" >&2; fail=1; }
done <"$BUDGET"
total=$(awk '{t+=$1} END {print t+0}' <<<"$now")
echo "warnings: $total"
exit $fail
