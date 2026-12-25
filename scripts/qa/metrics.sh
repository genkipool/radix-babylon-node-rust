#!/usr/bin/env bash
# What no compiler enforces: file size, functions defined in more than one crate, English comments.
# (Function length ≤ 120 lines is clippy's too_many_lines, denied in Cargo.toml.)
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
MAX_RUST_FILE_LINES=400
fail=0
echo "== file size (max $MAX_RUST_FILE_LINES) =="
while read -r n f; do
    [ "$n" -gt "$MAX_RUST_FILE_LINES" ] && { echo "  $f: $n lines" >&2; fail=1; }
done < <(find crates -name '*.rs' -not -path '*/target/*' -exec wc -l {} + | grep -v ' total$')
echo "== functions defined in more than one crate =="
sources=$(find crates/*/src -name '*.rs' -not -name 'tests.rs' -not -name '*_tests.rs' -not -path '*/tests/*' | sort)
# Free functions only (they start the line): a method belongs to its type, so `get` on two types
# is not a copy. Definitions only: a declaration without a body (ends in `;`) is not a second copy.
dupes=$(xargs grep -hE '^(pub(\([a-z]+\))? )?(const )?(async )?fn [a-z_0-9]+' <<<"$sources" | grep -vE ';\s*$' \
    | grep -oE 'fn [a-z_0-9]+' \
    | sed -E 's/.*fn //' | grep -vE '^(main|run|new|default|fmt|from|drop|clone|next|as_str|code|tag|source|ok|fail)$' | sort | uniq -d)
ALLOWED=scripts/qa/duplication-budget.txt
shared=
while read -r name; do
    [ -z "$name" ] && continue
    crates=$(xargs grep -HE "^(pub(\\([a-z]+\\))? )?(const )?(async )?fn $name\b" <<<"$sources" | grep -vE ';\s*$' | cut -d: -f1 | cut -d/ -f2 | sort -u | wc -l)
    [ "$crates" -gt 1 ] || continue
    shared+="$name"$'\n'
    if ! awk -F'\t' -v n="$name" '$1 == n && $2 != "" {found = 1} END {exit !found}' "$ALLOWED"; then
        echo "  $name defined in $crates crates" >&2; fail=1
    fi
done <<<"$dupes"
while IFS=$'\t' read -r name _; do
    grep -qxF "$name" <<<"$shared" || { echo "  $name is in $ALLOWED but only one crate defines it" >&2; fail=1; }
done < <(grep -vE '^(#|$)' "$ALLOWED")
echo "== comments in English =="
# Rust and shell comments, and the comments of every message catalog (a translated catalog
# still keeps its notes in English for whoever edits it).
spanish=$( (find crates -name '*.rs'; find scripts -name '*.sh'; find crates -name '*.ftl') | xargs grep -nE '^\s*(//|#)' \
    | grep -vE '#\[|#!\[|#!/' | grep -v '«' \
    | grep -icE '\b(el|la|los|las|una|que|para|con|por|desde|cuando|porque)\b.*\b(el|la|los|las|una|que|para|con|por)\b' || true)
[ "$spanish" -gt 0 ] && { echo "  $spanish comment lines look Spanish" >&2; fail=1; }
[ "$fail" = 0 ] && echo "  all within budget"
exit $fail
