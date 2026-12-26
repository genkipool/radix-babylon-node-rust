#!/usr/bin/env python3
"""Cut the small mainnet corpus kept in testdata/mainnet/ out of the real node data that
scripts/qa/real-data-tests.sh reads. Usage: mainnet-corpus.py DATA_DIR [COUNT]

Every page of fee2/ (N10a page n<i>.b64.json, the same versions from /stream/transactions
o<i>.json and with balance_changes b<i>.json) gives the run of COUNT transactions that holds the
most user transactions (mainnet is ~96 % round changes), so each slice is contiguous and the three
files cover the same versions. Epoch proofs and the vault seed are
copied whole, and the first COUNT transactions of a recent page
(n10a-575632398.b64.json) cover another era for the decoding tests. The first page from genesis
(versions 1-9) and the pages between three epoch proofs (ep/) are copied whole, as are the
pages of epoch 32816 with the proofs around it and one proof of each kind (tracker/), and two
transactions that publish a package with several schemas (schemas/). Files are written zstd-compressed (Python 3.14+)."""
import json
import sys
from compression import zstd
from pathlib import Path

data = Path(sys.argv[1])
count = int(sys.argv[2]) if len(sys.argv) > 2 else 120
out = Path(__file__).resolve().parents[2] / "testdata" / "mainnet"
out.mkdir(parents=True, exist_ok=True)


def write(name, value):
    body = json.dumps(value, separators=(",", ":")).encode()
    (out / f"{name}.json.zst").write_bytes(zstd.compress(body, level=19))


i = users = 0
while (data / "fee2" / f"n{i}.b64.json").exists():
    n = json.loads((data / "fee2" / f"n{i}.b64.json").read_text())
    official = json.loads((data / "fee2" / f"o{i}.json").read_text())
    user = [t["ledger_transaction"]["type"] == "User" for t in official["transactions"]]
    at = max(range(len(user) - count + 1), key=lambda s: sum(user[s : s + count]))
    users += sum(user[at : at + count])
    start = n["from_state_version"] + at
    n["transactions"] = n["transactions"][at : at + count]
    assert n["transactions"][0]["state_version"] == start, i
    n["from_state_version"] = start
    n["next_state_version"] = start + len(n["transactions"])
    write(f"n10a-{i}", n)
    for kind in ("o", "b"):
        page = official if kind == "o" else json.loads((data / "fee2" / f"{kind}{i}.json").read_text())
        assert page["from_state_version"] == start - at, (kind, i)
        page["transactions"] = page["transactions"][at : at + count]
        page["from_state_version"] = start
        page["count"] = len(page["transactions"])
        write({"o": "stream", "b": "balances"}[kind] + f"-{i}", page)
    i += 1
recent = json.loads((data / "n10a-575632398.b64.json").read_text())
recent["transactions"] = recent["transactions"][:count]
recent["next_state_version"] = recent["from_state_version"] + len(recent["transactions"])
write("n10a-recent", recent)
write("genesis-1", json.loads((data / "gen" / "p1.b64.json").read_text()))
for e, page in enumerate(sorted((data / "ep").glob("p0*.b64.json")), start=1):
    write(f"epoch-{e}", json.loads(page.read_text()))
write("vault-seed", json.loads((data / "fee2" / "seed.json").read_text()))
write("epoch-proofs", json.loads((data / "ep" / "proofs.json").read_text()))
for t, page in enumerate(sorted((data / "tracker").glob("p*.b64.json"))):
    write(f"tracker-reset-{t}", json.loads(page.read_text()))
for p, page in enumerate(sorted((data / "schemas").glob("p*.b64.json"))[:2]):
    write(f"schemas-{p}", json.loads(page.read_text()))
write("tracker-proofs", json.loads((data / "tracker" / "proofs.json").read_text()))
write("proof-kinds", json.loads((data / "tracker" / "kinds.json").read_text()))
print(f"{i} slices of {count} transactions ({users} user transactions) in {out}")
