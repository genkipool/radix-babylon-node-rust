#!/usr/bin/env bash
# Coverage-guided fuzzing (cargo-fuzz, libFuzzer) of what radixd decodes from the node: receipts
# and identifiers (SBOR), each substate's bytes, and stream pages (plan SEC-2). Each corpus is
# seeded from the real mainnet pages in testdata/mainnet. Needs a nightly toolchain and
# `cargo install cargo-fuzz`; FUZZ_SECONDS per target (default 60), FUZZ_TARGETS to pick some.
# A crash leaves its input in fuzz/artifacts/<target>/ and fails this script.
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
command -v cargo-fuzz >/dev/null || { echo "  cargo-fuzz not installed: skipped"; exit 0; }
nightly="${FUZZ_TOOLCHAIN:-nightly}"
seconds="${FUZZ_SECONDS:-60}"
targets="${FUZZ_TARGETS:-receipt substate page}"
corpus=target/fuzz-corpus
mkdir -p "$corpus"/{receipt,substate,page}

# Seeds: every real page as it came, and its receipts and identifiers as bytes.
for f in testdata/mainnet/{n10a,genesis,epoch}-[0-9]*.json.zst testdata/mainnet/n10a-recent.json.zst; do
    [ -e "$f" ] || continue
    zstd -qdc "$f" >"$corpus/page/$(basename "$f" .json.zst).json"
done
python3 -I - "$corpus" "$corpus"/page/*.json <<'PY'
import base64, hashlib, json, sys
out, pages = sys.argv[1], sys.argv[2:]
for page in pages:
    for tx in json.load(open(page))["transactions"]:
        for field in ("ledger_receipt_sbor_base64", "identifiers_sbor_base64", "raw_ledger_transaction_base64"):
            data = base64.b64decode(tx[field])
            open(f"{out}/receipt/{hashlib.sha256(data).hexdigest()[:16]}", "wb").write(data)
PY
[ "${PIPESTATUS[0]:-0}" = 0 ] && [ -n "$(ls "$corpus/receipt")" ] || { echo "  could not seed the corpus"; exit 1; }
echo "  seeds: $(ls "$corpus/page" | wc -l) pages, $(ls "$corpus/receipt" | wc -l) receipts/identifiers/transactions"

fail=0
for t in $targets; do
    echo "== $t (${seconds} s)"
    out=$(cd fuzz && cargo "+$nightly" fuzz run "$t" "../$corpus/$t" -- \
        -max_total_time="$seconds" -rss_limit_mb=4096 -max_len=1048576 2>&1); rc=$?
    grep -E '^Done|#[0-9]+.*DONE|SUMMARY|panicked|ERROR' <<<"$out" | tail -4
    [ $rc -eq 0 ] || { echo "  $t FAILED (see fuzz/artifacts/$t)"; fail=1; }
done
exit $fail
