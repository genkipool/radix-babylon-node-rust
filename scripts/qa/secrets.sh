#!/usr/bin/env bash
# No secret anywhere in the history; findings are printed redacted. Fails under CI without gitleaks.
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
if ! command -v gitleaks >/dev/null; then
    echo "gitleaks missing" >&2; exit 1
fi
if git rev-parse HEAD >/dev/null 2>&1; then
    gitleaks git --redact --no-banner --log-level error . || exit 1
fi
# Files not committed yet: each tracked or new path, never the build directory.
fail=0
while IFS= read -r -d '' f; do
    gitleaks dir --redact --no-banner --log-level error "$f" || fail=1
done < <(git ls-files -z --cached --others --exclude-standard)
[ "$fail" = 0 ] && echo "no secrets in the history or the working tree"
exit $fail
