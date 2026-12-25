"""Records, from a mainnet Gateway, the owner chain and resource of the vaults that the epoch
pages of testdata/mainnet touch without making them, in the form of vault-seed:
{vault: {parent, root, resource}}. The vaults come from the ignored test that lists them:
  cargo test -p radixd-indexer --test epoch_pages_from_mainnet -- --ignored --nocapture \
    | python3 scripts/testdata/epoch-vault-seed.py GATEWAY_URL > epoch-vault-seed.json
then: zstd -19 epoch-vault-seed.json -o testdata/mainnet/epoch-vault-seed.json.zst"""
import json, sys, urllib.request

url = sys.argv[1].rstrip("/") + "/state/entity/details"
vaults = [l.split()[1] for l in sys.stdin if l.startswith("VAULT ")]
out = {}
for i in range(0, len(vaults), 20):
    body = json.dumps({"addresses": vaults[i:i + 20], "opt_ins": {"ancestor_identities": True}}).encode()
    req = urllib.request.Request(url, body, {"content-type": "application/json"})
    for item in json.load(urllib.request.urlopen(req, timeout=60))["items"]:
        a = item.get("ancestor_identities") or {}
        out[item["address"]] = {
            "parent": a.get("parent_address"),
            "root": a.get("global_address"),
            "resource": (item.get("details") or {}).get("resource_address"),
        }
missing = [v for v in vaults if v not in out or None in out[v].values()]
print(f"{len(out)} of {len(vaults)} recorded, {len(missing)} incomplete", file=sys.stderr)
json.dump(out, sys.stdout, sort_keys=True)
