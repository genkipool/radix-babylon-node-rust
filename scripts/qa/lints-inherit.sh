#!/usr/bin/env bash
# Every crate inherits the workspace lints (`[lints] workspace = true`): without it a crate skips
# forbid(unsafe_code), the unwrap/expect/panic denials and the rest, and every other gate still
# passes. The pure decision crates also deny clippy::pedantic (plan §4.2).
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
PEDANTIC=(config i18n cli supervisor admin-core mcp)
fail=0
for toml in crates/*/Cargo.toml; do
    if ! python3 -I - "$toml" <<'PY'
import sys, tomllib
d = tomllib.load(open(sys.argv[1], "rb"))
sys.exit(0 if d.get("lints", {}).get("workspace") is True else 1)
PY
    then echo "  $toml does not inherit the workspace lints" >&2; fail=1; fi
done
for c in "${PEDANTIC[@]}"; do
    grep -q '^#!\[deny(clippy::pedantic)\]' "crates/$c/src/lib.rs" || { echo "  crates/$c does not deny clippy::pedantic" >&2; fail=1; }
done
[ "$fail" = 0 ] && echo "  every crate inherits the workspace lints; pure crates deny pedantic"
exit $fail
