#!/usr/bin/env python3
"""Measures the CMS release binary: memory, CPU time and throughput.

Starts its own server on a temporary directory. Needs only Python and ps.
    python3 scripts/measure.py [MiB to transfer, default 1024]
"""
from concurrent.futures import ThreadPoolExecutor
import http.client, json, os, socket, subprocess, sys, tempfile, threading, time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
MB = 1024 * 1024
SIZE = int(sys.argv[1]) if len(sys.argv) > 1 else 1024
if SIZE < 1:
    sys.exit("Use a positive number of MiB.")
DEVICES = 50
PASSWORD = os.urandom(12).hex()


def usage(pid):
    rss, cpu = subprocess.check_output(["ps", "-o", "rss=,time=", "-p", str(pid)], text=True).split()
    seconds = 0.0
    for part in cpu.replace("-", ":").split(":"):
        seconds = seconds * 60 + float(part)
    return int(rss) / 1024, seconds


class Peak(threading.Thread):
    """Highest resident memory while a block runs."""
    def __init__(self, pid):
        super().__init__(daemon=True)
        self.pid, self.peak, self.on = pid, 0, True

    def run(self):
        while self.on:
            self.peak = max(self.peak, usage(self.pid)[0])
            time.sleep(0.05)

    def __enter__(self):
        self.start()
        self.wall, self.cpu = time.time(), usage(self.pid)[1]
        return self

    def __exit__(self, *_):
        self.wall, self.cpu = time.time() - self.wall, usage(self.pid)[1] - self.cpu
        self.on = False
        self.join()


with socket.socket() as s:
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
temp = tempfile.TemporaryDirectory()
env = dict(SIGNOX_LISTEN=f"127.0.0.1:{port}", SIGNOX_DATA_DIR=temp.name, SIGNOX_ADMIN_PASSWORD=PASSWORD,
           SIGNOX_WEB_DIR=f"{ROOT}/web/dist", SIGNOX_LOG="warn", SIGNOX_FFMPEG="off")
begun = time.time()
server = subprocess.Popen([os.environ.get("SIGNOX_SERVER_BINARY", f"{ROOT}/target/release/signox-server")], env=env)
cookie = ""


def call(method, path, body=None, headers=None, connection=None):
    c = connection or http.client.HTTPConnection("127.0.0.1", port, timeout=60)
    h = {"x-signox-request": "1", "cookie": cookie, **(headers or {})}
    if isinstance(body, dict):
        body, h["content-type"] = json.dumps(body), "application/json"
    c.request(method, path, body, h)
    r = c.getresponse()
    data = r.read()
    assert r.status < 400, (method, path, r.status, data)
    return r, json.loads(data) if data and "json" in r.headers.get("content-type", "") else data


try:
    while True:
        try:
            call("GET", "/healthz")
            break
        except OSError:
            if server.poll() is not None or time.time() - begun > 15:
                raise RuntimeError("The test server did not start.")
            time.sleep(0.005)
    print(f"start until healthy (with admin creation)  {time.time() - begun:7.2f} s")
    time.sleep(1)
    print(f"memory after start                         {usage(server.pid)[0]:7.1f} MiB")
    r, _ = call("POST", "/api/session", {"username": "admin", "password": PASSWORD})
    cookie = r.headers["set-cookie"].split(";")[0]

    # A valid video followed by a large free box.
    video = open(f"{ROOT}/testdata/media/red-2s.mp4", "rb").read()
    padding = SIZE * MB
    big = f"{temp.name}/source.mp4"
    with open(big, "wb") as f:
        f.write(video + b"\0\0\0\1free" + (padding + 16).to_bytes(8, "big"))
        block = os.urandom(MB)
        for i in range(SIZE):
            f.write(i.to_bytes(8, "big") + block[8:])
    with Peak(server.pid) as p, open(big, "rb") as f:
        _, media = call("POST", "/api/media?name=big.mp4", f, {"content-length": str(os.path.getsize(big))})
    print(f"upload of {SIZE} MiB                         {SIZE / p.wall:7.0f} MiB/s, {p.cpu:.2f} s CPU, peak {p.peak:.1f} MiB")

    _, playlist = call("POST", "/api/playlists", {"name": "P", "items": [{"media_id": media["id"]}]})
    call("PUT", "/api/settings", {"timezone": "UTC", "default_playlist_id": playlist["id"]})
    tokens = []
    for n in range(5):
        _, offer = call("POST", "/api/device/pairing", {"model": "m"})
        call("POST", "/api/devices/pair", {"code": offer["code"], "name": f"D{n}"})
        tokens.append(offer["secret"])

    def download(token):
        c = http.client.HTTPConnection("127.0.0.1", port, timeout=60)
        c.request("GET", f"/api/device/media/{media['id']}", headers={"authorization": f"Bearer {token}"})
        r, n, buffer = c.getresponse(), 0, bytearray(MB)
        with r:
            while got := r.readinto(buffer):
                n += got
        if r.status != 200 or n != media["size"]:
            raise RuntimeError(f"Bad download, HTTP {r.status} and {n} bytes")

    for count in (1, 5):
        with ThreadPoolExecutor(count) as pool, Peak(server.pid) as p:
            list(pool.map(download, tokens[:count]))
        total = SIZE * count
        print(f"{count} parallel downloads of {SIZE} MiB           {total / p.wall:7.0f} MiB/s, {p.cpu:.2f} s CPU, peak {p.peak:.1f} MiB")

    # Waiting players: connections are reused, as Android does.
    def wait_for_change(token):
        c = http.client.HTTPConnection("127.0.0.1", port, timeout=60)
        r, _ = call("GET", "/api/device/manifest", headers={"authorization": f"Bearer {token}"}, connection=c)
        etag = r.headers["etag"]
        ready.wait()
        r, _ = call("GET", "/api/device/manifest?wait=50", headers={"authorization": f"Bearer {token}", "if-none-match": etag}, connection=c)
        if r.status != 200:
            raise RuntimeError(f"Missed change, HTTP {r.status}")
        return time.time()

    ready = threading.Barrier(DEVICES + 1, timeout=15)
    with ThreadPoolExecutor(DEVICES) as pool:
        waiting = [pool.submit(wait_for_change, tokens[i % len(tokens)]) for i in range(DEVICES)]
        ready.wait()
        time.sleep(1)
        rss, cpu = usage(server.pid)
        time.sleep(15)
        print(f"{DEVICES} open requests for 15 s                  {usage(server.pid)[1] - cpu:7.2f} s CPU, {rss:.1f} MiB")
        changed = time.time()
        call("PUT", "/api/settings", {"timezone": "Europe/Berlin", "default_playlist_id": playlist["id"]})
        received = [job.result() for job in waiting]
    if min(received) < changed:
        raise RuntimeError("Manifest returned before the change")
    print(f"change reaches all {DEVICES} connections after    {(max(received) - changed) * 1000:7.0f} ms")

    c = http.client.HTTPConnection("127.0.0.1", port)
    n, begun, cpu = 5000, time.time(), usage(server.pid)[1]
    for _ in range(n):
        call("GET", "/api/devices", connection=c)
    wall = time.time() - begun
    print(f"display list, sequential                   {n / wall:7.0f} requests/s, {(usage(server.pid)[1] - cpu) / n * 1e6:.0f} µs CPU each")
    print(f"memory at the end                          {usage(server.pid)[0]:7.1f} MiB")
finally:
    server.terminate()
    server.wait()
    temp.cleanup()
