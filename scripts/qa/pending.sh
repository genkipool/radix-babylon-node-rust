#!/usr/bin/env bash
# A gate whose subject does not exist yet. It passes only while the subject is truly absent: the
# moment its directory has content, this stub fails so the real gate must be written.
#   pending.sh <dir-under-repo> <what it waits for>
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
dir="$1"; what="$2"
if [ -d "$dir" ] && [ -n "$(find "$dir" -type f 2>/dev/null | head -1)" ]; then
    echo "$dir/ has content: replace scripts/qa/pending.sh $dir with the real gate" >&2
    exit 1
fi
echo "NOT YET APPLICABLE: waits for $what"
