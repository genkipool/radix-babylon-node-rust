#!/usr/bin/env bash
# No placeholder pretending to be an implementation, and no recorded answer pasted into code
# Recordings are read by the conformance suite, never copied into a crate.
# A key whose value is a literal looks pasted; a request built from a variable (`"state_version": tip`)
# does not.
set -uo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.." || exit 1
fail=0
stubs=$(grep -rnE '\b(todo|unimplemented)!\(' --include='*.rs' crates | grep -vE '((/|_)tests\.rs|/tests/[^:]+\.rs):')
[ -n "$stubs" ] && { echo "$stubs" >&2; fail=1; }
pasted=$(grep -rnE '"(ledger_state|state_version|intent_hash)"\s*:\s*[-0-9"{[]' --include='*.rs' crates | grep -vE '((/|_)tests\.rs|/tests/[^:]+\.rs):')
[ -n "$pasted" ] && { echo "looks like a recorded response in code:" >&2; echo "$pasted" >&2; fail=1; }
recs=$(grep -rnE 'include_(str|bytes)!\([^)]*(recording|\.jsonl)' --include='*.rs' crates)
[ -n "$recs" ] && { echo "recording compiled into a crate:" >&2; echo "$recs" >&2; fail=1; }
[ "$fail" = 0 ] && echo "no stubs, no pasted responses"
exit $fail
