#!/usr/bin/env python3
"""Probe (kept from the third F1 review): N local clients trickle bytes into radixd's admin socket (never sending the
newline, reconnecting when dropped) while a well-behaved client asks `status`. Reports the worst
status latency and how long SIGTERM takes to stop radixd."""
import os, socket, subprocess, sys, tempfile, threading, time

radixd, n = sys.argv[1], int(sys.argv[2])
d = tempfile.mkdtemp()
os.makedirs(f"{d}/bin")
open(f"{d}/bin/core", "w").write("#!/bin/sh\nexec sleep 600 >/dev/null 2>&1\n")
os.chmod(f"{d}/bin/core", 0o755)
open(f"{d}/node.config", "w").write("")
open(f"{d}/radixd.toml", "w").write(
    f'schema_version = 1\nnetwork = "localnet"\nnode_type = "full"\n[java]\n'
    f'dist_dir = "{d}"\nconfig_file = "{d}/node.config"\n'
    f'health_url = "http://127.0.0.1:9/system/health"\nstop_grace_seconds = 1\n'
    f'[admin]\nsocket = "{d}/admin.sock"\naudit_log = "{d}/audit.jsonl"\n'
    f'[metrics]\nenabled = false\n')
p = subprocess.Popen([radixd, "run", f"{d}/radixd.toml"], env={**os.environ, "LANG": "C"},
                     stderr=subprocess.DEVNULL)
sock = f"{d}/admin.sock"
while not os.path.exists(sock):
    time.sleep(0.05)
stop = threading.Event()

def trickle():
    while not stop.is_set():
        try:
            s = socket.socket(socket.AF_UNIX); s.connect(sock)
            while not stop.is_set():
                s.send(b"x"); time.sleep(0.05)
        except OSError:
            pass

for _ in range(n):
    threading.Thread(target=trickle, daemon=True).start()
time.sleep(1.0)
worst = 0.0
lat = []
for _ in range(15):
    t = time.monotonic()
    s = socket.socket(socket.AF_UNIX); s.settimeout(30); s.connect(sock)
    s.sendall(b'{"method":"status"}\n')
    try:
        s.recv(4096)
    except OSError:
        pass
    took = time.monotonic() - t
    lat.append(took); worst = max(worst, took)
    s.close(); time.sleep(0.1)
t = time.monotonic()
p.terminate()
try:
    p.wait(timeout=60)
except subprocess.TimeoutExpired:
    p.kill()
term = time.monotonic() - t
stop.set()
lat.sort()
print(f"clients={n} status p50={lat[len(lat)//2]:.3f}s worst={worst:.3f}s sigterm_to_exit={term:.3f}s")
