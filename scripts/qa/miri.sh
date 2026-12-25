#!/usr/bin/env bash
# Undefined behaviour under Miri (plan SEC-2): `ingest`, where balances are added up and every
# receipt is decoded, and the pure crates listed in MIRI_CRATES. Tests that read the zstd-packed
# corpus are ignored under Miri (C code it cannot run); the fuzz tests run a few cases only.
# Needs a nightly with the miri component (MIRI_TOOLCHAIN, default nightly).
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
nightly="${MIRI_TOOLCHAIN:-nightly}"
cargo "+$nightly" miri --version >/dev/null 2>&1 || { echo "  Miri not installed: skipped"; exit 0; }
export MIRIFLAGS="${MIRIFLAGS:--Zmiri-disable-isolation}" RADIXD_FUZZ_CASES="${RADIXD_FUZZ_CASES:-50}"
fail=0
for c in ${MIRI_CRATES:-radixd-ingest}; do
    out=$(cargo "+$nightly" miri test -q -p "$c" --lib 2>&1); rc=$?
    echo "  $c: $(grep -E '^test result' <<<"$out" | tail -1)"
    [ $rc -eq 0 ] || { grep -E 'error|Undefined|panicked' <<<"$out" | head -10; fail=1; }
done
exit $fail
