#!/usr/bin/env python3
"""Abuse of radixd's public address, with normal clients asking at the same time.

Every client is an address of its own in X-Forwarded-For, which radixd believes from this machine
(or from a proxy it was told of). Prints, for each scene, what the normal clients got, and whether
that keeps to the limits: 99 % of right answers, and a p99 of at most twice the one without abuse
or 200 ms over it. With --node (the Core API), also that the node never stops for over 30 s while
the network goes on: when it is the network that stops, no versions wait for the node afterwards.
The 500 with which radixd says then that it is behind (as the Gateway does) are counted apart.
Ends with 1 if some scene does not.

    abuse.py --url 127.0.0.1:5209 --samples samples.json [--seconds 60] [--mixed-seconds 60]
             [--networks 256] [--pid PID] [--node HOST:PORT] [--only name,name]

Before a release: --seconds 1800 --mixed-seconds 7200, some seven hours in all.

samples.json: {"account": [...], "resource": [...], "submit": "<hex of a notarized transaction
that has expired, so that the node is never handed it>"}
"""
import argparse, asyncio, base64, collections, json, multiprocessing as mp, os, random, statistics, sys, time
import threading, urllib.request

TX = ("/stream/transactions", {"limit_per_page": 100, "kind_filter": "All", "opt_ins": {
    "affected_global_entities": True, "receipt_events": True, "detailed_events": True, "balance_changes": True}})
VALIDATORS = ("/state/validators/list", {})
PREVIEW = ("/transaction/preview", {
    "manifest": "DROP_ALL_PROOFS;\n" * 900, "start_epoch_inclusive": 1, "end_epoch_exclusive": 2,
    "tip_percentage": 0, "nonce": 1, "signer_public_keys": [],
    "flags": {"use_free_credit": True, "assume_all_signature_proofs": True, "skip_epoch_check": True}})


MIXED = "everything at once"


def normal_requests(samples, i):
    pick = lambda name: samples[name][i % len(samples[name])]
    return [
        ("/state/entity/details", {"addresses": [pick("account")], "aggregation_level": "Vault",
                                   "opt_ins": {"native_resource_details": True}}),
        ("/status/gateway-status", {}),
        ("/extensions/resource-holders/page", {"resource_address": pick("resource")}),
        ("/stream/transactions", {"limit_per_page": 20}),
        ("/transaction/preview", PREVIEW[1] | {"manifest": "DROP_ALL_PROOFS;"}),
        VALIDATORS,
    ]


def false_cursors(samples):
    out = []
    for i in range(16):
        cursor = os.urandom(24).hex()
        out.append(("/stream/transactions", {"cursor": cursor}))
        out.append(("/extensions/resource-holders/page",
                    {"resource_address": samples["resource"][0], "cursor": cursor}))
        out.append(("/state/validators/list", {"cursor": cursor}))
    return out


def asked(target, path, body):
    """An answer's bytes."""
    request = urllib.request.Request(f"http://{target[0]}:{target[1]}{path}", json.dumps(body).encode(),
                                     {"content-type": "application/json"})
    with urllib.request.urlopen(request, timeout=10) as answer:
        return answer.read()


def newest_page(target):
    """KiB of the page of the newest transactions: what they weigh changes from minute to minute, and
    what many of the scenes cost with it, so two runs only compare where it is alike."""
    try:
        return f"{len(asked(target, *TX)) >> 10} KiB"
    except OSError as e:
        return type(e).__name__


def old_cursors(target):
    """Pages of old transactions anywhere among the last 8 M versions: nothing of them is kept."""
    top = json.loads(asked(target, "/status/gateway-status", {}))["ledger_state"]["state_version"]
    versions = (random.randrange(max(1, top - 7_900_000), top) for _ in range(4096))
    return [(TX[0], {"cursor": base64.b64encode(b'{"v":%d}' % v).decode()}) for v in versions]


def head(host, path, body, client):
    return (f"POST {path} HTTP/1.1\r\nhost: {host}\r\ncontent-type: application/json\r\n"
            f"x-forwarded-for: {client}\r\ncontent-length: {len(body)}\r\n\r\n").encode()


async def ask(reader, writer, host, path, body, client):
    writer.write(head(host, path, body, client) + body)
    status = int((await reader.readline()).split()[1])
    length, chunked = 0, False
    while (line := (await reader.readline()).strip().lower()):
        if line.startswith(b"content-length:"):
            length = int(line[15:])
        chunked |= line.startswith(b"transfer-encoding:")
    if chunked:
        while size := int(await reader.readline(), 16):
            await reader.readexactly(size + 2)
        await reader.readline()
    else:
        await reader.readexactly(length)
    return status


class Tally:
    """What the abusers got: millions of answers, so they are counted and only some times kept."""

    def __init__(self, most=20_000):
        self.codes, self.right, self.times, self.most = collections.Counter(), 0, [], most

    def append(self, answer):
        _, got, ms, _ = answer
        self.codes[str(got)] += 1
        if got != 200:
            return
        self.right += 1
        if len(self.times) < self.most:
            self.times.append(ms)
        elif (at := random.randrange(self.right)) < self.most:
            self.times[at] = ms


async def client(target, address, requests, until, pause, out):
    host = f"{target[0]}:{target[1]}"
    requests = [(path, json.dumps(body).encode()) for path, body in requests]
    i, writer = random.randrange(len(requests)), None
    if pause:
        await asyncio.sleep(random.random() * pause)
    while time.time() < until:
        path, body = requests[i % len(requests)]
        i += 1
        started = time.time()
        try:
            if writer is None:
                reader, writer = await asyncio.open_connection(*target)
            got = await asyncio.wait_for(ask(reader, writer, host, path, body, address), 60)
        except (OSError, EOFError, asyncio.TimeoutError, IndexError, ValueError) as e:
            got = type(e).__name__
            if writer:
                writer.close()
            writer = None
            await asyncio.sleep(0.05)
        out.append((path, got, (time.time() - started) * 1000, started))
        if pause:
            await asyncio.sleep(pause)
        elif got in (429, 503):
            await asyncio.sleep(0.02)
    if writer:
        writer.close()


async def unread(target, address, until, out):
    """Asks for a long answer and never reads it."""
    try:
        reader, writer = await asyncio.open_connection(*target, limit=1024)
        writer.write(head("x", VALIDATORS[0], b"{}", address) + b"{}")
        await asyncio.sleep(max(0, until - time.time()))
        writer.close()
    except OSError as e:
        out.append(("unread", type(e).__name__, 0, time.time()))


async def slow_head(target, address, until, out):
    """Slowloris: a byte of its head now and then, and again when it is closed."""
    while time.time() < until:
        try:
            _, writer = await asyncio.open_connection(*target)
            writer.write(b"POST /state/validators/list HTTP/1.1\r\n")
            while time.time() < until:
                writer.write(b"x-a: b\r\n")
                await writer.drain()
                await asyncio.sleep(1)
            writer.close()
        except OSError as e:
            out.append(("slow", type(e).__name__, 0, time.time()))
            await asyncio.sleep(0.2)


def crowd(target, jobs, until, queue, nice, kept):
    os.nice(nice)

    async def run():
        out = kept()
        kinds = {"unread": unread, "slow": slow_head}
        await asyncio.gather(*(
            kinds[what](target, address, until, out) if isinstance(what, str)
            else client(target, address, what, until, pause, out)
            for address, what, pause in jobs))
        return out

    queue.put(asyncio.run(run()))


def percentile(times, q):
    times = sorted(times)
    return times[int(q * (len(times) - 1))] if times else float("nan")


def summary(answers):
    codes = dict(collections.Counter(str(got) for _, got, *_ in answers))
    right = [ms for _, got, ms, _ in answers if got == 200]
    return codes, percentile(right, .5), percentile(right, .99), max(right, default=float("nan"))


class Process:
    def __init__(self, pid):
        self.pid = pid

    def cpu(self):
        with open(f"/proc/{self.pid}/stat") as f:
            fields = f.read().rsplit(")", 1)[1].split()
        return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")

    def rss(self):
        with open(f"/proc/{self.pid}/status") as f:
            return next(int(line.split()[1]) // 1024 for line in f if line.startswith("VmRSS"))


class Node:
    """Watches that the node goes on: the longest it stays at the same version, and of whom it was."""

    AFTER = 10  # seconds in which a node that was stuck takes what it missed

    def __init__(self, target):
        self.target, self.seen, self.done = target, [], threading.Event()
        self.thread = threading.Thread(target=self.watch, daemon=True)
        self.thread.start()

    def version(self):
        request = urllib.request.Request(
            f"http://{self.target}/core/status/network-status", b'{"network":"mainnet"}',
            {"content-type": "application/json"})
        with urllib.request.urlopen(request, timeout=10) as answer:
            return json.load(answer)["current_state_identifier"]["state_version"]

    def watch(self):
        while not self.done.wait(1):
            try:
                self.seen.append((time.time(), self.version()))
            except (OSError, ValueError, KeyError):
                pass

    def end(self):
        """The longest stop of the node alone, and the stops of the network: (from, to)."""
        self.done.set()
        self.thread.join()
        return stops(self.seen, self.AFTER)


def stops(seen, after):
    if len(seen) < 2:
        return 0, []
    pace = (seen[-1][1] - seen[0][1]) / (seen[-1][0] - seen[0][0])
    alone, network, since = 0, [], seen[0]
    for i, (at, version) in enumerate(seen[1:], 1):
        ended = version != since[1]
        if ended or i == len(seen) - 1:
            still = at - since[0]
            later = [v for t, v in seen[i:] if t <= at + after]
            # What came in the seconds after it: those of these seconds, or also what it missed.
            missed = later[-1] - since[1] > pace * (after + still / 2) + 2
            if still > 15 and ended and not missed:
                network.append((since[0], at))
            else:
                alone = max(alone, still)
            since = (at, version)
    return alone, network


def scene(args, samples, name, bad, seconds=None):
    page = newest_page(args.target)
    began = time.time()
    until = began + (seconds or args.seconds)
    normal = [(f"198.51.{i}.7", normal_requests(samples, i), .4) for i in range(args.normal)]
    good_queue, bad_queue = mp.Queue(), mp.Queue()
    workers = [mp.Process(target=crowd, args=(args.target, normal, until, good_queue, 0, list))]
    parts = [part for part in (bad[k::args.attackers] for k in range(args.attackers)) if part]
    workers += [mp.Process(target=crowd, args=(args.target, p, until, bad_queue, 19, Tally)) for p in parts]
    process = Process(args.pid) if args.pid else None
    node = Node(args.node) if args.node else None
    cpu, started, peak = process.cpu() if process else 0, time.time(), 0
    for w in workers:
        w.start()
    while time.time() < until:
        peak = max(peak, process.rss() if process else 0)
        time.sleep(min(.2, max(.01, until - time.time())))
    cores = (process.cpu() - cpu) / (time.time() - started) if process else 0
    good = good_queue.get()
    attack = [bad_queue.get() for _ in parts]
    for w in workers:
        w.join()
    stopped, network = node.end() if node else (0, [])
    behind = lambda got, at: got == 500 and any(a + 15 < at < b + Node.AFTER for a, b in network)
    excused = sum(behind(got, at) for _, got, _, at in good)
    good = [answer for answer in good if not behind(answer[1], answer[3])]
    codes, p50, p99, worst = summary(good)
    late = collections.Counter(int(at - began) for _, got, ms, at in good if got != 200 or ms > args.limit)
    print(f"== {name}: normal {codes} p50 {p50:.0f} p99 {p99:.0f} max {worst:.0f} ms"
          + (f"; radixd {cores:.2f} cores, peak {peak} MiB" if process else "")
          + (f"; node still for {stopped:.0f} s at most" if node else "")
          + (f"; the network, for {', '.join(f'{b - a:.0f}' for a, b in network)} s ({excused} answers of 500)" if network else "")
          + f"; newest page {page} before, {newest_page(args.target)} after")
    if args.routes:
        for path in sorted({a[0] for a in good}):
            print(f"     {path}: p50 %.0f p99 %.0f max %.0f" % summary([a for a in good if a[0] == path])[1:])
    if late:
        print("     late or refused, by the second they were asked in:", dict(sorted(late.items())))
    if bad:
        codes = dict(sum((tally.codes for tally in attack), collections.Counter()))
        times = [ms for tally in attack for ms in tally.times]
        bad50, bad99 = percentile(times, .5), percentile(times, .99)
        print(f"     abuse {codes} p50 {bad50:.0f} p99 {bad99:.0f} ms", flush=True)
    right = sum(got == 200 for _, got, *_ in good) / max(1, len(good))
    return right, p99, stopped


def scenes(args, samples):
    networks = [f"100.{64 + i // 256}.{i % 256}.1" for i in range(args.networks)]
    same = [f"203.0.113.{i}" for i in range(1, 255)]
    each = lambda addresses, what, times=1: [(a, what, 0) for a in addresses for _ in range(times)]
    costly = [VALIDATORS, TX]
    false, old = false_cursors(samples), old_cursors(args.target)
    preview, submit = [PREVIEW], [("/transaction/submit", {"notarized_transaction_hex": samples.get("submit", "00")})]
    return {
        "one address, 64 connections": each(["203.0.113.9"], costly, 64),
        "one /24, 254 addresses": each(same, costly),
        "networks, costly pages": each(networks, costly, args.each),
        "networks, transactions": each(networks, [TX], args.each),
        "networks, false cursors": each(networks, false, args.each),
        "networks, old cursors": each(networks, old, args.each),
        "networks, previews": each(networks, preview, args.each),
        "networks, the same submission": each(networks, submit, args.each),
        "networks that do not read": [(a, "unread", 0) for a in networks for _ in range(args.each)],
        "slow heads": [(a, "slow", 0) for a in networks],
        MIXED: [(a, w, 0) for i, a in enumerate(networks) for w in [
            [costly, false, old, preview, submit, "unread", "slow"][i % 7]] * args.each],
    }


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--url", default="127.0.0.1:5209")
    p.add_argument("--samples", required=True)
    p.add_argument("--seconds", type=float, default=60)
    p.add_argument("--mixed-seconds", type=float, help="of everything at once; else --seconds")
    p.add_argument("--networks", type=int, default=256)
    p.add_argument("--each", type=int, default=3, help="connections of each network")
    p.add_argument("--normal", type=int, default=12)
    p.add_argument("--attackers", type=int, default=3, help="processes")
    p.add_argument("--pid", type=int, help="of radixd, for its CPU and memory")
    p.add_argument("--node", help="host:port of the node's Core API, to watch that it goes on")
    p.add_argument("--only", default="")
    p.add_argument("--routes", action="store_true", help="the normal clients' times by route")
    args = p.parse_args()
    host, port = args.url.rsplit(":", 1)
    args.target = (host, int(port))
    with open(args.samples) as f:
        samples = json.load(f)
    args.limit = float("inf")
    base = [scene(args, samples, f"no abuse, {i + 1} of 3", []) for i in range(3)]
    base = statistics.median(p99 for _, p99, _ in base)
    limit = args.limit = max(2 * base, base + 200)
    print(f"-- p99 without abuse {base:.0f} ms: the limit is {limit:.0f} ms", flush=True)
    failed = []
    for name, bad in scenes(args, samples).items():
        if args.only and not any(o in name for o in args.only.split(",")):
            continue
        right, p99, stopped = scene(args, samples, name, bad, args.mixed_seconds if name == MIXED else None)
        if not (right >= .99 and p99 <= limit and stopped <= 30):
            failed.append(name)
            print(f"     MISSES: {right:.2%} right, p99 {p99:.0f} ms", flush=True)
    right, _, _ = scene(args, samples, "afterwards, no abuse", [])
    if right < .99:
        failed.append("afterwards")
    print("FAILED: " + "; ".join(failed) if failed else "ALL WITHIN THE LIMITS")
    sys.exit(bool(failed))


if __name__ == "__main__":
    main()
