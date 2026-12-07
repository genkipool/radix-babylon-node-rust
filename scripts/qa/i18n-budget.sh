#!/usr/bin/env bash
# Text a person reads lives in the Fluent catalogs (crates/i18n/locales), never in the code.
# Counts Spanish-looking string literals in non-test Rust; the count may shrink, never grow.
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
BUDGET=scripts/qa/i18n-budget.txt
now=$(python3 -I - <<'PY'
import os, re
SPANISH = re.compile(r'"(?:[^"\\]|\\.)*(?:[áéíóúñÁÉÍÓÚÑ¿¡«»]|\b(?:del|los|las|una|para|está|nodo|fichero)\b)(?:[^"\\]|\\.)*"')
n = 0
for root, dirs, files in os.walk("crates"):
    dirs[:] = [d for d in dirs if d not in ("target", "tests")]
    for f in files:
        if not f.endswith(".rs") or f == "tests.rs":
            continue
        text = open(os.path.join(root, f), encoding="utf-8").read()
        cut = text.find("#[cfg(test)]")
        for line in (text if cut < 0 else text[:cut]).splitlines():
            if not line.strip().startswith("//"):
                n += len(SPANISH.findall(line))
print(n)
PY
)
[ "${1:-}" = --update ] && { echo "$now" >"$BUDGET"; exit 0; }
allowed=$(cat "$BUDGET" 2>/dev/null || echo 0)
echo "spanish literals in code: $now (budget $allowed)"
[ "$now" -le "$allowed" ]
