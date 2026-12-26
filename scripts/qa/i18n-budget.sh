#!/usr/bin/env bash
# Text a person reads lives in the Fluent catalogs (crates/i18n/locales), never in the code.
# Counts, in non-test Rust, string literals that read as a sentence in any language (three or more
# words) and literals with Spanish characters. `#[error("…")]` texts are English for logs and are
# not counted. Each count may shrink, never grow: what is left are English diagnostics carried in
# error payloads (a corrupt node database, a broken invariant), read in logs like `#[error]` texts.
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
BUDGET=scripts/qa/i18n-budget.txt
now=$(python3 -I - <<'PY'
import os, re, sys
LITERAL = re.compile(r'"((?:[^"\\]|\\.)*)"')
REASON = re.compile(r'\breason = "(?:[^"\\]|\\.)*"')
SENTENCE = re.compile(r"[A-Za-zÁÉÍÓÚáéíóúñÑ]{2,}(?:[ ,;:']+[A-Za-zÁÉÍÓÚáéíóúñÑ]{2,}){2,}")
SPANISH = re.compile(r"[áéíóúñÁÉÍÓÚÑ¿¡«»]")
sentence = spanish = 0
# Files whose English is protocol text for programs, not words for a person (one per line, with
# the reason after a tab), in scripts/qa/i18n-allow.txt. A path ending in "/" allows a whole folder.
ALLOWED = {l.split("\t")[0] for l in open("scripts/qa/i18n-allow.txt") if l.strip() and not l.startswith("#")}
used = set()
def allowed(path):
    return {a for a in ALLOWED if path == a or (a.endswith("/") and path.startswith(a))}
for root, dirs, files in os.walk("crates"):
    # examples/ are development labs: cargo never installs them with radixd.
    dirs[:] = [d for d in dirs if d not in ("target", "tests", "benches", "examples")]
    for f in files:
        if not f.endswith(".rs") or f == "tests.rs" or f.endswith("_tests.rs"):
            continue
        # An allowed file may hold English sentences, never Spanish.
        entries = allowed(os.path.join(root, f))
        text = open(os.path.join(root, f), encoding="utf-8").read()
        # Tests live in tests.rs files (skipped above); every other line counts.
        for line in text.splitlines():
            code = line.strip()
            if code.startswith("//") or code.startswith("#[error("):
                continue
            # A lint exception's reason is for whoever reads the code: it is never printed.
            code = REASON.sub("", code)
            for m in LITERAL.finditer(code):
                s = m.group(1)
                if SENTENCE.search(s):
                    sentence += not entries
                    used |= entries
                spanish += bool(SPANISH.search(s))
print(f"sentence\t{sentence}")
print(f"stale\t{len(ALLOWED - used)}")
for entry in sorted(ALLOWED - used):
    print(f"  no English sentence there any more: {entry} (i18n-allow.txt)", file=sys.stderr)
print(f"spanish\t{spanish}")
PY
)
stale=$(awk -F'\t' '$1 == "stale" {print $2}' <<<"$now")
now=$(grep -v '^stale' <<<"$now")
if [ "${1:-}" = --update ]; then echo "$now" >"$BUDGET"; exit 0; fi
fail=0
[ "$stale" = 0 ] || fail=1
while IFS=$'\t' read -r kind n; do
    allowed=$(awk -F'\t' -v k="$kind" '$1 == k {print $2}' "$BUDGET")
    echo "  $kind literals in code: $n (budget ${allowed:-0})"
    [ "$n" -gt "${allowed:-0}" ] && fail=1
    [ "$n" -lt "${allowed:-0}" ] && { echo "  budget is stale: lower it with --update" >&2; fail=1; }
done <<<"$now"
exit $fail
