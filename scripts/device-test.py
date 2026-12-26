#!/usr/bin/env python3
"""Tests the player on an Android device or emulator against a real CMS.

    python3 scripts/device-test.py [serial] [--apk path] [--upgrade-from older.apk] [--no-reboot] [--shots folder]
        [--large-image poster4k.png] [--video file ... --minutes 5]

Checks what is really on the screen. WARNING: removes an installed Signox
player with all its content from the device, and restarts the device.
Needs adb, target/release/signox-server, web/dist and the videos of testdata.
"""
import argparse, hashlib, http.client, json, os, re, socket, subprocess, sys, tempfile, time
from zipfile import BadZipFile, ZipFile
from device_frame import Frame

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
APP = "org.signox.player"
args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
args.add_argument("serial", nargs="?")
args.add_argument("--apk", default=f"{ROOT}/android/app/build/outputs/apk/release/app-release.apk")
args.add_argument("--no-reboot", action="store_true")
args.add_argument("--offline-schedule", action="store_true", help="also cross a real schedule boundary offline")
args.add_argument("--upgrade-from", help="pair on this older APK, then upgrade to --apk before playback tests")
args.add_argument("--offline-upgrade", action="store_true", help="install --apk over --upgrade-from with the CMS stopped")
args.add_argument("--update-apk", help="a newer build with the same signature; the display must install it from the CMS")
args.add_argument("--shots", help="folder for screenshots")
args.add_argument("--large-image", help="use a larger orange poster PNG from testdata/make-media.swift")
args.add_argument("--video", action="append", help="also measure with this file; can be repeated")
args.add_argument("--minutes", type=float, default=1, help="duration of the measurement")
args = args.parse_args()
if args.offline_upgrade and not args.upgrade_from:
    sys.exit("--offline-upgrade requires --upgrade-from")
# Check every input before starting a server or removing the existing player.
for apk in (args.apk, args.upgrade_from, args.update_apk):
    if apk is not None:
        try:
            with ZipFile(apk) as archive:
                if not all(archive.getinfo(name).file_size for name in ("AndroidManifest.xml", "classes.dex")):
                    raise BadZipFile()
        except (OSError, KeyError, BadZipFile):
            sys.exit(f"Missing or invalid player APK: {apk}")
with open(args.apk, "rb") as candidate:
    expected_hash = hashlib.sha256(candidate.read()).hexdigest()
if args.large_image and not os.path.isfile(args.large_image):
    sys.exit("--large-image needs a PNG file")
if args.video and (not 0 < args.minutes < float("inf") or any(not os.path.isfile(f) for f in args.video)):
    sys.exit("--video needs an existing file and a positive measurement duration")
sdk = os.environ.get("ANDROID_HOME", os.path.expanduser("~/Library/Android/sdk"))
ADB = [f"{sdk}/platform-tools/adb"] + (["-s", args.serial] if args.serial else [])
with socket.socket() as available:
    available.bind(("127.0.0.1", 0))
    PORT = available.getsockname()[1]
failures = 0


def adb(*command, check=True, raw=False, timeout=120):
    p = subprocess.run(ADB + list(command), capture_output=True, timeout=timeout)
    if check and p.returncode:
        raise RuntimeError(f"adb {' '.join(command)}: {p.stderr.decode()}{p.stdout.decode()}")
    return p.stdout if raw else p.stdout.decode(errors="replace").strip()


def sh(command, check=False):
    return adb("shell", command, check=check)


def Screen():
    return Frame(adb)

def shot(name):
    if args.shots:
        # A capture can show a pairing code. Never follow or overwrite a
        # previous capture in the operator's output directory.
        data = adb("exec-out", "screencap", "-p", raw=True)
        if not data:
            raise RuntimeError("adb returned an empty screenshot")
        os.makedirs(args.shots, mode=0o700, exist_ok=True)
        path = os.path.join(args.shots, name + ".png")
        try:
            fd = os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
        except FileExistsError:
            fd, _ = tempfile.mkstemp(prefix=name + "-", suffix=".png", dir=args.shots)
        with os.fdopen(fd, "wb") as f:
            f.write(data)


def check(name, passed, detail=""):
    global failures
    failures += not passed
    print(f"{name:<54}{'ok' if passed else 'FAILED'}{f'  ({detail})' if detail else ''}", flush=True)
    return passed


def blocking_dialog():
    # A system dialog can obscure the player even when MainActivity is the
    # focused app. Never print raw window titles or other installed app names.
    try:
        focus = adb("shell", "dumpsys window | grep mCurrentFocus=", timeout=4)
    except (RuntimeError, OSError, subprocess.SubprocessError):
        return ""
    match = re.search(r"mCurrentFocus=Window\{[^\n}]*Application Not Responding: ([\w.]+)\}", focus)
    if not match:
        return ""
    app = {APP: "Signox", "com.android.systemui": "Android System UI"}.get(match[1], "another app")
    return f", {app} is not responding"


def until(what, condition, seconds=30):
    start = time.monotonic()
    while time.monotonic() - start < seconds:
        try:
            value = condition()
        except (RuntimeError, OSError, subprocess.SubprocessError):
            value = None
        if value:
            check(what, True, f"{time.monotonic() - start:.1f} s")
            return value
        time.sleep(0.2)
    dialog = blocking_dialog()
    try:
        shot("failed-" + re.sub(r"\W+", "-", what))
        screen = Screen().colour()
    except (RuntimeError, OSError, subprocess.SubprocessError):
        screen = "unavailable"
    check(what, False, f"not within {seconds} s, screen: {screen}{dialog}")
    return None


def ui_dump():
    name = f"/data/local/tmp/signox-{os.urandom(8).hex()}.xml"
    return sh(f"uiautomator dump {name} >/dev/null && cat {name}; rm -f {name}")


def texts():
    """Visible texts by view id."""
    xml = ui_dump()
    return {i: t for t, i in re.findall(r'text="([^"]*)" resource-id="[^"]*:id/(\w+)"', xml)}


def running():
    return bool(sh(f"pidof {APP}"))


def start_app():
    sh(f"am start -W -n {APP}/.MainActivity", check=True)


def restart_offline():
    sh(f"am force-stop {APP}", check=True)
    start_app()


def induced_crash(messages):
    # New players send the exception type without the raw Android message.
    return len(messages) == 1 and ("android.app.RemoteServiceException" in messages[0] or
                                   "shell-induced crash" in messages[0])


class Cms:
    def __init__(self, folder):
        self.env = dict(SIGNOX_LISTEN=f"127.0.0.1:{PORT}", SIGNOX_DATA_DIR=f"{folder}/data",
                        SIGNOX_FFMPEG="off",
                        SIGNOX_ADMIN_PASSWORD=os.urandom(12).hex(), SIGNOX_WEB_DIR=f"{ROOT}/web/dist")
        self.log = open(f"{folder}/log", "w")
        self.cookie = ""
        self.start()
        body = {"username": "admin", "password": self.env["SIGNOX_ADMIN_PASSWORD"]}
        self.call("POST", "/api/session", body)

    def start(self):
        self.process = subprocess.Popen([f"{ROOT}/target/release/signox-server"], env=self.env, stdout=self.log, stderr=self.log)
        for _ in range(100):
            if self.process.poll() is not None:
                raise RuntimeError("The test CMS exited during startup")
            try:
                with socket.create_connection(("127.0.0.1", PORT), timeout=1):
                    pass
                break
            except OSError:
                time.sleep(0.05)
        else:
            self.stop()
            raise RuntimeError("The test CMS did not start")
        adb("reverse", f"tcp:{PORT}", f"tcp:{PORT}")

    def stop(self):
        """Server and connection are gone."""
        self.process.terminate()
        self.process.wait()
        adb("reverse", "--remove", f"tcp:{PORT}", check=False)

    def call(self, method, path, body=None):
        c = http.client.HTTPConnection("127.0.0.1", PORT)
        data = body if isinstance(body, bytes) else json.dumps(body).encode() if body is not None else None
        c.request(method, path, data, {"cookie": self.cookie, "x-signox-request": "1", "content-type": "application/json"})
        reply = c.getresponse()
        text = reply.read()
        if reply.status >= 300:
            raise RuntimeError(f"{method} {path}: {reply.status} {text.decode()}")
        if cookie := reply.getheader("set-cookie"):
            self.cookie = cookie.split(";")[0]
        return json.loads(text) if text else None

    def upload(self, name, data=None):
        data = data or open(f"{ROOT}/testdata/media/{name}", "rb").read()
        return self.call("POST", f"/api/media?name={name}", data)["id"]

    def playlist(self, name, *media, id=None):
        body = {"name": name, "items": [{"media_id": m, "duration_ms": 2000} if m in self.images else {"media_id": m} for m in media]}
        return self.call("PUT" if id else "POST", "/api/playlists" + (f"/{id}" if id else ""), body) if id else \
            self.call("POST", "/api/playlists", body)["id"]


def colours(seconds, turned=False):
    """Colours in their order, and how many of the pictures were black."""
    seen, black, count, start = [], 0, 0, time.monotonic()
    while time.monotonic() - start < seconds:
        frame = Screen()
        c = frame.quarter_turn_colour() if turned else frame.colour()
        count += 1
        black += c == "black"
        if not seen or seen[-1] != c:
            seen.append(c)
    rate = count / (time.monotonic() - start)
    return seen, black, f"{black} black of {count} samples at {rate:.2f} samples/s"


def sample_recovery(what, both=True):
    seen, black, sample = colours(6)
    # A deliberate process crash quarantines the active clip temporarily.
    expected = {"red", "blue"}
    valid = set(seen) == expected if both else bool(seen) and set(seen) <= expected
    check(what, valid and not black, " ".join(seen) + ", " + sample)


def cpu_ticks(pid):
    fields = sh(f"cat /proc/{pid}/stat").rsplit(")", 1)[1].split()
    return int(fields[11]) + int(fields[12])


def measure(minutes):
    """Memory and processor time of the app while it plays."""
    pid = sh(f"pidof {APP}")
    hz = int(sh("getconf CLK_TCK") or 100)
    before, start, memory = cpu_ticks(pid), time.monotonic(), []
    while time.monotonic() - start < minutes * 60:
        time.sleep(15)
        info = sh(f"dumpsys meminfo {APP}")
        memory.append([int(re.search(rf"TOTAL {k}:\s+(\d+)", info)[1]) / 1024 for k in ("PSS", "RSS")])
    used = (cpu_ticks(pid) - before) / hz / (time.monotonic() - start) * 100
    print("  PSS in MiB every 15 s:", " ".join(f"{m[0]:.0f}" for m in memory))
    print(f"  highest PSS {max(m[0] for m in memory):.0f} MiB, highest RSS {max(m[1] for m in memory):.0f} MiB, "
          f"processor {used:.1f} % of one core")
    check("the same process played all the time", sh(f"pidof {APP}") == pid)


def version_code():
    return int(re.search(r"versionCode=(\d+)", sh(f"dumpsys package {APP}"))[1])


def update(cms, apk, device):
    """Test a single-display offer and promote the installed build."""
    before = version_code()
    # On a real display a person allows this on the screen, once.
    sh(f"appops set {APP} REQUEST_INSTALL_PACKAGES allow")
    offer = cms.call("PUT", f"/api/player-app?name=update.apk&pilot_device_id={device}", open(apk, "rb").read())
    check("only the test display is targeted", offer["pilot_device_id"] == device and offer["displays"] == 1)
    asked = []

    def installed():
        if cms.call("GET", "/api/player-app")["installed"] == 1:
            return True
        # Android asks on the screen, at least the first time. A person
        # confirms there; here the test presses the button.
        xml = ui_dump()
        if "packageinstaller" not in xml and "permissioncontroller" not in xml:
            return False
        for label in ("Update", "Install", "Allow from this source", "Continue", "Settings"):
            if found := re.search(rf'text="{label}"[^>]*bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"', xml, re.I):
                x1, y1, x2, y2 = map(int, found.groups())
                asked.append(label)
                shot(f"8-update-question-{len(asked)}")
                sh(f"input tap {(x1 + x2) // 2} {(y1 + y2) // 2}")
                if label in ("Allow from this source", "Settings"):
                    time.sleep(1)
                    sh("input keyevent BACK")
                break
        return False

    if until("the display installs the app that the CMS offers", installed, 240):
        promoted = cms.call("POST", "/api/player-app/promote", {"revision": offer["revision"]})
        check("promoting the pilot keeps the verified APK",
              promoted["pilot_device_id"] is None and promoted["sha256"] == offer["sha256"])
    after = version_code()
    check("the installed version is newer", after > before, f"{before} -> {after}")
    check("questions that Android asked on the screen", True, ", ".join(asked) or "none")


def test(cms):
    print("Device:", sh("getprop ro.product.model"), "with Android", sh("getprop ro.build.version.release"))
    adb("uninstall", APP, check=False)
    adb("install", args.upgrade_from or args.apk)
    # As described in the installation guide; without it, Android blocks the
    # start after booting and after a crash.
    sh(f"appops set {APP} SYSTEM_ALERT_WINDOW allow; appops write-settings")
    start_app()
    until("the app asks for the server", lambda: "address" in texts())
    shot("1-setup")
    sh(f"input text localhost:{PORT}")
    sh("input keyevent ENTER")
    if "code" not in texts():
        # The keyboard may cover the screen, or Enter may only have closed it.
        sh("input keyevent DPAD_DOWN; input keyevent DPAD_CENTER")
    code = until("a pairing code appears", lambda: re.sub(r"\s", "", texts().get("code", "")))
    if not code:
        return
    shot("2-pairing")
    check("no keyboard covers the code", "mInputShown=true" not in sh("dumpsys input_method"))
    device = cms.call("POST", "/api/devices/pair", {"code": code, "name": "Test TV"})["id"]

    red, blue = cms.upload("red-2s.mp4"), cms.upload("blue-3s.mp4")
    green = cms.upload("green-2s.mp4")
    if args.large_image:
        with open(args.large_image, "rb") as poster:
            image = cms.upload("large-poster.png", poster.read())
    else:
        image = cms.upload("poster.png")
    cms.images = {image}
    loop = cms.playlist("Loop", red, blue)
    cms.call("PUT", "/api/settings", {"timezone": "UTC", "default_playlist_id": loop})
    until("a video is on the screen", lambda: Screen().colour() in ("red", "blue"))
    if args.upgrade_from:
        if args.offline_upgrade:
            cms.stop()
            before = version_code()
            adb("install", "-r", args.apk)
            after = version_code()
            check("the offline install upgraded the player", after > before, f"{before} -> {after}")
        else:
            update(cms, args.apk, device)
            cms.stop()
        restart_offline()
        until("the upgraded player starts offline", lambda: Screen().colour() in ("red", "blue"), 90)
        seen, black, sample = colours(12)
        check("both cached videos survive the upgrade offline", set(seen) == {"red", "blue"} and not black,
              " ".join(seen) + ", " + sample)
        cms.start()
    shot("3-video")
    seen, black, sample = colours(16)
    check("both videos repeat in order", len(seen) >= 5 and set(seen) == {"red", "blue"}, " ".join(seen))
    check("no black frames in sampled video transitions", black == 0, sample)
    until("the CMS shows the display playing", lambda: cms.call("GET", f"/api/devices/{device}")["in_sync"])
    def installed_hash():
        return (cms.call("GET", f"/api/devices/{device}")["status"] or {}).get("app_sha256")
    if until("the installed player reports the tested APK hash", lambda: installed_hash() == expected_hash, 70):
        print("  APK SHA-256:", expected_hash)

    cms.playlist("Loop", red, image, blue, id=loop)
    until("an image is on the screen", lambda: Screen().colour() == "poster")
    shot("4-image")
    seen, black, sample = colours(16)
    check("videos and an image alternate", set(seen) == {"red", "blue", "poster"}, " ".join(seen))
    check("no black frames in sampled image transitions", black == 0, sample)

    image_first = cms.playlist("Poster first", image, red, blue)
    cms.call("PUT", "/api/settings", {"timezone": "UTC", "default_playlist_id": image_first})
    until("the poster-first playlist is cached", lambda: cms.call("GET", f"/api/devices/{device}")["in_sync"]
          and Screen().colour() == "poster")
    cms.stop()
    restart_offline()
    def first_visible_clip():
        colour = Screen().colour()
        return colour if colour in ("poster", "red", "blue") else None
    first = until("the mixed playlist starts offline", first_visible_clip)
    check("the poster is the first visible clip", first == "poster", first)
    seen, black, sample = colours(9)
    check("both videos follow the poster offline", set(seen) == {"poster", "red", "blue"} and not black,
          " ".join(seen) + ", " + sample)
    cms.start()
    cms.call("PUT", "/api/settings", {"timezone": "UTC", "default_playlist_id": loop})

    now = time.time()
    local = lambda s: time.strftime("%Y-%m-%dT%H:%M", time.gmtime(s))
    special = cms.playlist("Special", green)
    schedule = cms.call("POST", "/api/schedules", {
        "name": "Now", "playlist_id": special, "priority": 50, "enabled": True, "all_devices": True,
        "rule": {"kind": "once", "start": local(now - 120), "end": local(now + 3600)}})["id"]
    until("a schedule takes over", lambda: Screen().colour() == "green")
    cms.call("DELETE", f"/api/schedules/{schedule}")
    until("the default playlist returns", lambda: Screen().colour() == "red")

    for degrees in (90, 0):
        settings = {"name": "Test TV", "timezone": None, "default_playlist_id": None, "rotation": degrees, "volume": 100}
        cms.playlist("Loop", red, id=loop)
        cms.call("PUT", f"/api/devices/{device}", settings)
        if degrees:
            def turned():
                s = Screen()
                if s.width < s.height:
                    return s.colour(0.85, 0.15) == "red"
                return s.colour(0.5, 0.5) != "black" and s.colour(0.05, 0.15) == "black"
            until("the picture is turned", turned)
            shot("5-turned")
            cms.stop()
            restart_offline()
            until("the turned video starts offline", turned)
            seen, black, sample = colours(6, turned=True)
            check("the turned video loops offline", seen == ["red"] and not black, sample)
            cms.start()
        else:
            until("the picture is straight again", lambda: (s := Screen()).colour(0.05) == "red" and
                  (s.width >= s.height or s.colour(0.85, 0.15) == "black"))
        seen, black, sample = colours(4, turned=degrees == 90)
        check(f"video stays visible at {degrees} degrees", seen == ["red"] and not black, sample)

    # Valid structure, damaged pictures: the CMS cannot notice this.
    data = bytearray(open(f"{ROOT}/testdata/media/blue-3s.mp4", "rb").read())
    start = data.index(b"mdat")
    # Skips the length and header of the first picture, which the CMS checks.
    size = int.from_bytes(data[start - 4:start], "big")
    if size == 1:
        size = int.from_bytes(data[start + 4:start + 12], "big")
    for i in range(start + 40, start - 4 + size):
        data[i] = (data[i] * 7 + i) & 0xFF
    broken = cms.upload("broken.mp4", bytes(data))
    cms.playlist("Loop", broken, green, id=loop)
    until("playback goes on past a broken video", lambda: Screen().colour() == "green", 60)
    until("the CMS is told about the broken video",
          lambda: "broken.mp4" in json.dumps(cms.call("GET", f"/api/devices/{device}/events")), 70)

    cms.playlist("Loop", red, blue, id=loop)
    until("the new playlist plays", lambda: Screen().colour() in ("red", "blue"))
    until("the display is up to date", lambda: cms.call("GET", f"/api/devices/{device}")["in_sync"])

    sh("input keyevent BACK")
    until("the back key opens the menu", lambda: f"localhost:{PORT}" in texts().get("info", ""))
    shot("6-menu")
    sh("input keyevent DPAD_CENTER")
    until("the menu closes with the remote control", lambda: "info" not in texts())

    if args.offline_schedule:
        # Schedules have minute precision. Leave time to receive the new rule.
        now = time.time()
        end = (int(now + 15) // 60 + 1) * 60
        cms.call("POST", "/api/schedules", {
            "name": "Offline", "playlist_id": special, "priority": 50, "enabled": True, "all_devices": True,
            "rule": {"kind": "once", "start": local(now - 120), "end": local(end)}})
        until("the scheduled video plays before disconnect", lambda: Screen().colour() == "green", 12)
    cms.stop()
    if args.offline_schedule:
        check("the schedule is still active offline", Screen().colour() == "green" and time.time() < end)
        time.sleep(max(0, end - time.time() - 3))
        check("scheduled playback lasts until the boundary", Screen().colour() == "green")
        until("the default returns on time offline", lambda: Screen().colour() in ("red", "blue"), 12)
    seen, black, sample = colours(12)
    check("playback continues without the CMS", set(seen) == {"red", "blue"} and not black, " ".join(seen) + ", " + sample)
    for attempt in (1, 2):
        restart_offline()
        until(f"the app plays offline after restart {attempt}", lambda: Screen().colour() in ("red", "blue"))
        sample_recovery(f"both videos stay visible after restart {attempt}")

    pid = sh(f"pidof {APP}", check=True)
    sh(f"am crash {APP}", check=True)
    until("the app ends in a crash", lambda: sh(f"pidof {APP}") != pid, 10)
    until("the app returns after a crash", lambda: running() and sh(f"pidof {APP}") != pid and Screen().colour() in ("red", "blue"), 90)
    sample_recovery("playback stays visible after the crash", both=False)

    if not args.no_reboot:
        boot = "cat /proc/sys/kernel/random/boot_id"
        old = sh(boot)
        adb("reboot")
        until("the device restarts", lambda: sh(boot) not in ("", old) or None, 120)
        until("Android is ready", lambda: sh("getprop sys.boot_completed") == "1", 180)
        until("the app starts by itself and plays offline", lambda: Screen().colour() in ("red", "blue"), 90)
        sample_recovery("playback stays visible after reboot", both=False)
        shot("7-after-boot")

    cms.start()
    cms.playlist("Loop", green, id=loop)
    until("changes arrive when the CMS is back", lambda: Screen().colour() == "green", 90)
    # The app reports its own crashes, so the one from above must arrive.
    crashes = lambda: [e["message"] for e in cms.call("GET", f"/api/devices/{device}/events") if e["code"] == "crash"]
    reported = until("the crash is reported to the CMS", crashes, 70) or []
    check("no other crash happened", induced_crash(reported), f"{len(reported)} reported")

    if args.update_apk:
        update(cms, args.update_apk, device)
        until("the updated app plays", lambda: Screen().colour() == "green", 90)

    if args.video:
        media = [cms.upload(os.path.basename(f), open(f, "rb").read()) for f in args.video]
        cms.playlist("Loop", *media, image, id=loop)
        until("the videos for the measurement arrive", lambda: cms.call("GET", f"/api/devices/{device}")["in_sync"], 300)
        def playing_video():
            status = cms.call("GET", f"/api/devices/{device}")["status"] or {}
            return status.get("playback") == "playing" and status.get("media_id") in media
        until("the player reports a measurement video", playing_video, 60)
        time.sleep(10)
        measure(args.minutes)
    cms.call("DELETE", f"/api/devices/{device}/credential")
    until("a revoked display shows a pairing code", lambda: texts().get("code"), 60)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        cms = Cms(folder)
        try:
            test(cms)
        finally:
            cms.stop()
    print("All checks passed." if not failures else f"{failures} checks failed.")
    sys.exit(bool(failures))
