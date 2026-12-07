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


def usable(row):
    """A sample of a running process with its memory read: a process that died between `ps` and
    `cat` leaves a pid without a status, which is no sample at all."""
    return bool(row.get("pid")) and "VmRSS" in row.get("status", {})


def pairs(rows):
    """Consecutive samples of the same process: a restart (new pid) starts a new segment."""
    return [(a, b) for a, b in zip(rows, rows[1:]) if a["pid"] == b["pid"] and b["at"] > a["at"]]


def rates(rows, get):
    """Per-second rate of a counter. A pair where either side lacks the value (a failed scrape) or
    the counter went down (a reset) is skipped, never read as zero."""
    out = []
    for a, b in pairs(rows):
        va, vb = get(a), get(b)
        if va is None or vb is None or vb < va:
            continue
        out.append((vb - va) / (b["at"] - a["at"]))
    return out


def metric(name):
    return lambda r: r.get("metrics", {}).get(name)


def commit_means(rows):
    """Mean commit time per interval in ms, from the summary's sum and count. Both sides must
    carry both series; a failed scrape would otherwise pass the lifetime mean off as an interval's."""
    out = []
    keys = ("rn_ledger_commit_seconds_count", "rn_ledger_commit_seconds_sum")
    for a, b in pairs(rows):
        ma, mb = a.get("metrics", {}), b.get("metrics", {})
        if not all(k in ma and k in mb for k in keys):
            continue
        dn, ds = mb[keys[0]] - ma[keys[0]], mb[keys[1]] - ma[keys[1]]
        if dn > 0 and ds >= 0:
            out.append(ds / dn * 1000)
    return out


def db_total(row):
    sizes = [v for k, v in row.get("metrics", {}).items() if k.startswith("rn_raw_db_size")]
    return sum(sizes) if sizes else None


def disks(rows):
    """Per-device IOPS, KB/s and mean latency per I/O from /proc/diskstats, for the devices that did
    any I/O in the window, busiest first. Fields: 3 reads, 5 sectors read, 6 ms reading, 7 writes,
    9 sectors written, 10 ms writing (sectors are 512 bytes)."""
    per = {}
    for a, b in pairs(rows):
        da = {d[2]: d for d in a.get("diskstats", []) if len(d) > 10}
        dt = b["at"] - a["at"]
        for d in b.get("diskstats", []):
            if len(d) <= 10 or d[2] not in da:
                continue
            x, y = [int(v) for v in da[d[2]][3:11]], [int(v) for v in d[3:11]]
            delta = [q - p for p, q in zip(x, y)]
            if min(delta) < 0:
                continue
            reads, rsec, rms, writes, wsec, wms = delta[0], delta[2], delta[3], delta[4], delta[6], delta[7]
            per.setdefault(d[2], []).append({
                "r_iops": reads / dt, "w_iops": writes / dt,
                "r_kb_s": rsec * 512 / 1024 / dt, "w_kb_s": wsec * 512 / 1024 / dt,
                "r_ms": rms / reads if reads else None, "w_ms": wms / writes if writes else None,
            })
    out = {}
    for dev, samples in sorted(per.items(), key=lambda kv: -sum(s["r_iops"] + s["w_iops"] for s in kv[1])):
        if not any(s["r_iops"] or s["w_iops"] for s in samples):
            continue
        out[dev] = {k: stats([s[k] for s in samples if s[k] is not None]) for k in samples[0]}
    return out


def summarize(rows):
    rows = [r for r in rows if usable(r)]
    if len(rows) < 2:
        return {"error": "need at least two samples of a running process"}
    with_db = [(r["at"], db_total(r)) for r in rows if db_total(r) is not None]
    startup = [r["metrics"]["rn_misc_node_startup_seconds_sum"] for r in rows
               if "rn_misc_node_startup_seconds_sum" in r.get("metrics", {})]
    days = (with_db[-1][0] - with_db[0][0]) / 86400 if len(with_db) > 1 else 0
    return {
        "window_hours": round((rows[-1]["at"] - rows[0]["at"]) / 3600, 2),
        "samples": len(rows),
        "restarts": sum(1 for a, b in zip(rows, rows[1:]) if a["pid"] != b["pid"]),
        "rss_gib": stats([r["status"]["VmRSS"] / 2**20 for r in rows]),
        "cpu_cores": stats(rates(rows, lambda r: r.get("cpu_seconds"))),
        "fds": stats([r["fds"] for r in rows if "fds" in r]),
        "threads": stats([r["status"]["Threads"] for r in rows if "Threads" in r["status"]]),
        "db_total_gb_last": round(with_db[-1][1] / 1e9, 2) if with_db else None,
        "db_growth_gb_per_day": round((with_db[-1][1] - with_db[0][1]) / 1e9 / days, 3) if days > 0 else None,
        "read_kb_s": stats([x / 1024 for x in rates(rows, lambda r: r.get("io", {}).get("read_bytes"))]),
        "write_kb_s": stats([x / 1024 for x in rates(rows, lambda r: r.get("io", {}).get("write_bytes"))]),
        "p2p_in_kb_s": stats([x / 1024 for x in rates(rows, metric("rn_networking_bytes_received_total"))]),
        "p2p_out_kb_s": stats([x / 1024 for x in rates(rows, metric("rn_networking_bytes_sent_total"))]),
        "versions_per_s": stats(rates(rows, metric("rn_ledger_state_version"))),
        "commit_ms_interval_mean": stats(commit_means(rows)),
        "commit_ms_note": "Java exports a summary without quantiles: p50/p99 here are of 5-min means, not per commit",
        "startup_seconds_last": startup[-1] if startup else None,
        "disks": disks(rows),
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
