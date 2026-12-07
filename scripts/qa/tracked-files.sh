#!/usr/bin/env bash
# Nothing tracked is a core dump, a program or larger than 5 MiB (except tracked-files-allowed.txt),
# and nothing from the plan, the Gateway recordings or the owner's measurements (plan §4.10).
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
LARGEST=$((5 * 1024 * 1024))
fail=0
while IFS= read -r -d '' p; do
    [ -f "$p" ] || continue
    grep -qxF -- "$p" scripts/qa/tracked-files-allowed.txt 2>/dev/null && continue
    case "$(file -b -- "$p")" in *"core file"* | ELF* | *PE32* | *Mach-O*) echo "program or dump: $p" >&2; fail=1 ;; esac
    [ "$(stat -c %s -- "$p")" -gt "$LARGEST" ] && { echo "over 5 MiB: $p" >&2; fail=1; }
    case "$p" in *plan-desarrollo* | *gateway-recordings* | *mediciones-base* | *informes/*)
        echo "private planning material must never be tracked: $p" >&2; fail=1 ;; esac
done < <(git ls-files -z --cached --others --exclude-standard)
[ "$fail" = 0 ] && echo "nothing tracked is a dump, a program, too large or private"
exit $fail
