#!/usr/bin/env bash
# `unsafe` is forbidden workspace-wide (Cargo.toml). A crate that needs it (JNI in Block A) must be
# listed in unsafe-budget.txt as `path<TAB>count<TAB>reason`, and every block needs a SAFETY: note.
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
fail=0
while read -r f n; do
    [ -z "$f" ] && continue
    allowed=$(awk -F'\t' -v f="$f" '$1 == f {print $2}' scripts/qa/unsafe-budget.txt 2>/dev/null)
    if [ "$n" -gt "${allowed:-0}" ]; then echo "  $f: $n unsafe (budget ${allowed:-0})" >&2; fail=1; fi
    missing=$(grep -nE '\bunsafe\b' "$f" | while IFS=: read -r ln _; do
        prev=$((ln - 1)); sed -n "${prev}p" "$f" | grep -q 'SAFETY:' || echo "$ln"; done)
    [ -n "$missing" ] && { echo "  $f: unsafe without SAFETY: at lines $missing" >&2; fail=1; }
done < <(grep -rcE '\bunsafe\b' --include='*.rs' crates | grep -v ':0$' | tr ':' ' ')
while IFS=$'\t' read -r f allowed _; do
    n=$(grep -cE '\bunsafe\b' "$f" 2>/dev/null)
    [ "${n:-0}" -ge "$allowed" ] || { echo "  $f: ${n:-0} left, unsafe-budget.txt allows $allowed" >&2; fail=1; }
done < <(grep -vE '^(#|$)' scripts/qa/unsafe-budget.txt)
grep -q 'unsafe_code = "forbid"' Cargo.toml || { echo "  workspace no longer forbids unsafe_code" >&2; fail=1; }
[ "$fail" = 0 ] && echo "  no unsafe outside the budget"
exit $fail
