#!/usr/bin/env python3
"""Measurement harness, summary (plan §6): reads collect.py's JSON lines and prints the baseline.

Rates come from differences between consecutive samples of the same process (a restart, seen as a
new pid or a counter going down, starts a new segment instead of producing a negative rate).

The Java node exports commit latency as a Prometheus *summary* without quantiles
(`rn_ledger_commit_seconds_sum`/`_count`), so per-commit p50/p99 cannot be measured on it: this
reports the mean per interval and the p50/p99 of those interval means, and says so. radixd will
export a histogram, and its report will carry true per-commit percentiles.

  summarize.py <file.jsonl> [--json]
"""
import json
import sys


def pct(values, p):
    if not values:
        return None
    s = sorted(values)
    return s[min(len(s) - 1, int(round(p / 100 * (len(s) - 1))))]


def stats(values):
    return {"p50": pct(values, 50), "p99": pct(values, 99), "max": max(values) if values else None, "n": len(values)}


def rates(rows, get):
    out = []
    for a, b in zip(rows, rows[1:]):
        if a.get("pid") != b.get("pid"):
            continue
        va, vb = get(a), get(b)
        dt = b["at"] - a["at"]
        if va is None or vb is None or dt <= 0 or vb < va:
            continue
        out.append((vb - va) / dt)
    return out


def metric(name):
    return lambda r: r.get("metrics", {}).get(name)


def commit_means(rows):
    out = []
    for a, b in zip(rows, rows[1:]):
        if a.get("pid") != b.get("pid"):
            continue
        ma, mb = a.get("metrics", {}), b.get("metrics", {})
        dn = mb.get("rn_ledger_commit_seconds_count", 0) - ma.get("rn_ledger_commit_seconds_count", 0)
        ds = mb.get("rn_ledger_commit_seconds_sum", 0) - ma.get("rn_ledger_commit_seconds_sum", 0)
        if dn > 0 and ds >= 0:
            out.append(ds / dn * 1000)
    return out


def summarize(rows):
    rows = [r for r in rows if r.get("pid")]
    if len(rows) < 2:
        return {"error": "need at least two samples of a running process"}
    db = [sum(v for k, v in r.get("metrics", {}).items() if k.startswith("rn_raw_db_size")) for r in rows]
    startup = [r["metrics"].get("rn_misc_node_startup_seconds_sum") for r in rows if r.get("metrics")]
    return {
        "window_hours": round((rows[-1]["at"] - rows[0]["at"]) / 3600, 2),
        "samples": len(rows),
        "restarts": sum(1 for a, b in zip(rows, rows[1:]) if a["pid"] != b["pid"]),
        "rss_gib": stats([r["status"]["VmRSS"] / 2**20 for r in rows]),
        "cpu_cores": stats(rates(rows, lambda r: r.get("cpu_seconds"))),
        "fds": stats([r["fds"] for r in rows]),
        "threads": stats([r["status"].get("Threads", 0) for r in rows]),
        "db_total_gb_last": round(db[-1] / 1e9, 2),
        "db_growth_gb_per_day": round((db[-1] - db[0]) / 1e9 / max((rows[-1]["at"] - rows[0]["at"]) / 86400, 1e-9), 3),
        "read_kb_s": stats([x / 1024 for x in rates(rows, lambda r: r["io"].get("read_bytes"))]),
        "write_kb_s": stats([x / 1024 for x in rates(rows, lambda r: r["io"].get("write_bytes"))]),
        "p2p_in_kb_s": stats([x / 1024 for x in rates(rows, metric("rn_networking_bytes_received_total"))]),
        "p2p_out_kb_s": stats([x / 1024 for x in rates(rows, metric("rn_networking_bytes_sent_total"))]),
        "versions_per_s": stats(rates(rows, metric("rn_ledger_state_version"))),
        "commit_ms_interval_mean": stats(commit_means(rows)),
        "commit_ms_note": "Java exports a summary without quantiles: p50/p99 here are of 5-min means, not per commit",
        "startup_seconds_last": startup[-1] if startup else None,
    }


def main():
    rows = [json.loads(l) for l in open(sys.argv[1]) if l.strip()]
    out = summarize(rows)
    if "--json" in sys.argv:
        print(json.dumps(out, indent=1))
    else:
        for k, v in out.items():
            print(f"{k:26} {v}")


if __name__ == "__main__":
    main()
