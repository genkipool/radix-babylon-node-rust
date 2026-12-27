#!/usr/bin/env python3
"""Of whom each stop of the node was, from the ledger itself: netstops.py NODE FROM TO [LEAST]

A round is committed when it and the two after it are consecutive. So, after the version the node
stopped at, the network could go on at the time of the third round of the first such three: what
the node took after that is its own delay; what came before is the network's stop.
Reads the node's journal (lgr_commit) and one page of its stream for each stop. FROM and TO in UTC."""
import datetime as dt, json, re, subprocess, sys, urllib.request

LINE = re.compile(r"(\d{4}-\S+?),(\d+) \[.*lgr_commit\{epoch=\d+ round=\d+ version=(\d+)")


def commits(since, until):
    out = subprocess.run(["journalctl", "-u", "*radix*", "--since", since + " UTC", "--until", until + " UTC",
                          "--no-pager", "-o", "cat", "-g", "lgr_commit"], capture_output=True, text=True).stdout
    for m in map(LINE.search, out.splitlines()):
        if m:
            at = dt.datetime.fromisoformat(f"{m[1]}.{m[2]}+00:00").timestamp()
            yield at, int(m[3])


def rounds(node, version):
    off = dict.fromkeys(["manifest", "blobs", "message", "raw_system_transaction",
                         "raw_notarized_transaction", "raw_ledger_transaction"], False)
    body = {"network": "mainnet", "from_state_version": version, "limit": 200,
            "sbor_format_options": {"raw": False}, "transaction_format_options": off}
    ask = urllib.request.Request(f"http://{node}/core/stream/transactions", json.dumps(body).encode(),
                                 {"content-type": "application/json"})
    with urllib.request.urlopen(ask, timeout=20) as answer:
        for t in json.load(answer)["transactions"]:
            t = t["ledger_transaction"]
            if t["type"] == "RoundUpdate":
                t = t["round_update_transaction"]
                yield t["round_in_epoch"], t["proposer_timestamp"]["unix_timestamp_ms"] / 1000


def could_go_on(seen):
    """When the first round of `seen` could be committed; a new epoch commits all before it."""
    for (a, _), (b, at_b), (c, at) in zip(seen, seen[1:], seen[2:]):
        if b < a:
            return at_b
        if (b, c) == (a + 1, a + 2):
            return at
    return None


if __name__ == "__main__":
    node, since, until = sys.argv[1:4]
    least = float(sys.argv[4]) if len(sys.argv) > 4 else 15
    seen, worst, n = list(commits(since, until)), 0, 0
    print(f"{len(seen)} commits seen")
    clock = lambda t: dt.datetime.fromtimestamp(t, dt.timezone.utc).strftime("%H:%M:%S")
    for (a, version), (b, _) in zip(seen, seen[1:]):
        if b - a < least:
            continue
        n += 1
        on = could_go_on(list(rounds(node, version + 1)))
        own = b - on if on else float("nan")
        worst = max(worst, own) if own == own else float("inf")
        print(f"{clock(a)} to {clock(b)}, at {version}: {b - a:.0f} s; the node's own {own:.1f} s")
    print(f"{n} stops of {least:.0f} s or more; the node's own delay, {worst:.1f} s at most")
