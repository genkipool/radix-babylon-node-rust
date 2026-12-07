#!/usr/bin/env python3
"""Measurement harness, collector (plan §6): one sample of a running node per call, as a JSON line.

Read-only: it reads /proc and the node's Prometheus endpoint over ssh and writes nothing remote.
The same collector runs against the Java node now and against radixd later, so the comparison is
exact. Host names and addresses are arguments, never stored here.

  collect.py --ssh <alias> --metrics <url seen from that host> --out <file.jsonl> [--every 300] [--count N]
"""
import argparse
import json
import subprocess
import sys
import time

# Runs on the node's host: the process with the largest RSS among java/radixd, then its /proc
# files, the disk counters, and the metrics endpoint. Plain POSIX sh, no tools beyond curl.
REMOTE = r"""
pid=$(ps -C java,radixd -o pid=,rss= --sort=-rss | awk 'NR==1{print $1}')
[ -n "$pid" ] || { echo "NO_PROCESS"; exit 0; }
echo "@@pid $pid"
echo "@@status"; cat /proc/$pid/status
echo "@@stat"; cat /proc/$pid/stat
echo "@@io"; cat /proc/$pid/io 2>/dev/null
echo "@@fds $(ls /proc/$pid/fd 2>/dev/null | wc -l)"
echo "@@uptime"; cat /proc/uptime
echo "@@clk $(getconf CLK_TCK)"
echo "@@diskstats"; cat /proc/diskstats
echo "@@metrics"; curl -s -m 20 "$1"
"""

KEEP_METRIC_PREFIXES = (
    "rn_raw_db_size", "rn_ledger_state_version", "rn_sync_target_state_version",
    "rn_ledger_commit_seconds", "rn_ledger_prepare_seconds", "rn_networking_", "process_open_fds", "process_cpu_seconds_total",
    "rn_ledger_self_consensus_rounds_committed", "rn_ledger_recent_self_proposal_miss_count",
    "jvm_gc_", "jvm_memory_", "rn_misc_node_startup_seconds", "rn_core_api_handle_request_seconds",
)


def parse(text):
    sections, current = {}, None
    for line in text.splitlines():
        if line.startswith("@@"):
            head, _, rest = line[2:].partition(" ")
            current = head
            sections[head] = rest if rest else []
            continue
        if current and isinstance(sections[current], list):
            sections[current].append(line)
    return sections


def proc_fields(lines):
    out = {}
    for line in lines:
        key, _, value = line.partition(":")
        parts = value.split()
        if parts and parts[0].isdigit():
            out[key.strip()] = int(parts[0])
    return out


def metrics(lines):
    out = {}
    for line in lines:
        if line.startswith("#") or not line.startswith(KEEP_METRIC_PREFIXES):
            continue
        name, _, value = line.rpartition(" ")
        try:
            out[name] = float(value)
        except ValueError:
            pass
    return out


def sample(ssh, url):
    started = time.time()
    raw = subprocess.run(["ssh", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10", ssh, "sh", "-s", "--", url],
                         input=REMOTE, capture_output=True, text=True, timeout=90).stdout
    if "NO_PROCESS" in raw:
        return {"at": int(started), "process": None}
    s = parse(raw)
    stat = " ".join(s.get("stat", [""])).rsplit(")", 1)[-1].split()
    clk = int(s.get("clk", "100") or 100)
    return {
        "at": int(started),
        "pid": int(s["pid"]),
        "status": {k: v for k, v in proc_fields(s.get("status", [])).items()
                   if k in ("VmRSS", "VmHWM", "VmSize", "RssAnon", "RssFile", "Threads")},
        "cpu_seconds": (int(stat[11]) + int(stat[12])) / clk if len(stat) > 12 else None,
        "io": proc_fields(s.get("io", [])),
        "fds": int(s.get("fds", "0") or 0),
        "host_uptime": float(s.get("uptime", ["0"])[0].split()[0]),
        "diskstats": [l.split() for l in s.get("diskstats", []) if l.split()[2:3] and not l.split()[2].startswith(("loop", "ram"))],
        "metrics": metrics(s.get("metrics", [])),
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--ssh", required=True)
    ap.add_argument("--metrics", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--every", type=int, default=300)
    ap.add_argument("--count", type=int, default=0, help="0 = until stopped")
    args = ap.parse_args()
    n = 0
    while True:
        try:
            row = sample(args.ssh, args.metrics)
        except (subprocess.SubprocessError, KeyError, ValueError) as err:
            row = {"at": int(time.time()), "error": type(err).__name__}
        with open(args.out, "a") as fh:
            fh.write(json.dumps(row, separators=(",", ":")) + "\n")
        n += 1
        if args.count and n >= args.count:
            return
        time.sleep(args.every)


if __name__ == "__main__":
    sys.exit(main())
