#!/usr/bin/env bash
# Nothing tracked is a core dump, a program or larger than 5 MiB (except tracked-files-allowed.txt),
# and nothing from private planning docs, Gateway recordings or local measurements.
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
LARGEST=$((5 * 1024 * 1024))
fail=0
tracked=$(git ls-files --cached --others --exclude-standard)
# An entry for a file that is no longer tracked lets nothing through: drop it.
while IFS= read -r p; do
    grep -qxF -- "$p" <<<"$tracked" || { echo "tracked-files-allowed.txt lists a file not tracked: $p" >&2; fail=1; }
done < <(grep -v '^#' scripts/qa/tracked-files-allowed.txt 2>/dev/null | grep .)
while IFS= read -r -d '' p; do
    [ -f "$p" ] || continue
    grep -qxF -- "$p" scripts/qa/tracked-files-allowed.txt 2>/dev/null && continue
    case "$(file -b -- "$p")" in *"core file"* | ELF* | *PE32* | *Mach-O*) echo "program or dump: $p" >&2; fail=1 ;; esac
    [ "$(stat -c %s -- "$p")" -gt "$LARGEST" ] && { echo "over 5 MiB: $p" >&2; fail=1; }
    case "$p" in *plan-desarrollo* | *gateway-recordings* | *mediciones-base* | *informes/*)
        echo "private planning material must never be tracked: $p" >&2; fail=1 ;; esac
done < <(git ls-files -z --cached --others --exclude-standard)
# A recording copied in under another name: compare every tracked file with the recordings'
# hash lists when they are beside this repository (they are never tracked themselves).
sums=$(cat ../gateway-recordings/*/SHA256SUMS.txt 2>/dev/null | awk '{print $1}' | sort -u)
if [ -n "$sums" ]; then
    while IFS= read -r -d '' p; do
        [ -f "$p" ] || continue
        h=$(sha256sum -- "$p" | awk '{print $1}')
        grep -qxF "$h" <<<"$sums" && { echo "a Gateway recording is tracked as $p" >&2; fail=1; }
    done < <(git ls-files -z --cached --others --exclude-standard)
fi
[ "$fail" = 0 ] && echo "nothing tracked is a dump, a program, too large, private or a recording"
exit $fail
