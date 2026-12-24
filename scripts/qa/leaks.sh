#!/usr/bin/env bash
# Memory or handles kept on purpose (leak, forget, ManuallyDrop, into_raw) must be recorded in
# leak-allow.txt as `path<TAB>count<TAB>why`.
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
fail=0
while read -r f n; do
    [ -z "$f" ] && continue
    allowed=$(awk -F'\t' -v f="$f" '$1 == f {print $2}' scripts/qa/leak-allow.txt 2>/dev/null)
    if [ "$n" -gt "${allowed:-0}" ]; then echo "  $f: $n (allowed ${allowed:-0})" >&2; fail=1; fi
done < <(grep -rcE '\bleak\(|mem::forget\(|ManuallyDrop|\binto_raw(_fd)?\(' --include='*.rs' crates \
         | grep -v ':0$' | grep -vE '(/|_)tests\.rs:' | tr ':' ' ')
while IFS=$'\t' read -r f allowed _; do
    n=$(grep -cE '\bleak\(|mem::forget\(|ManuallyDrop|\binto_raw(_fd)?\(' "$f" 2>/dev/null)
    [ "${n:-0}" -ge "$allowed" ] || { echo "  $f: ${n:-0} left, leak-allow.txt allows $allowed" >&2; fail=1; }
done < <(grep -vE '^(#|$)' scripts/qa/leak-allow.txt)
[ "$fail" = 0 ] && echo "  nothing kept on purpose outside leak-allow.txt"
exit $fail
