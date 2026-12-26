#!/usr/bin/env python3
"""Regression frames from the phone and TV emulator test paths."""
import gzip
import os
from pathlib import Path
import runpy
import struct
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch
from zipfile import ZipFile
from device_frame import Frame, classify


def screen(width, height, rgb, start=0, stop=1, *, vertical=False):
    raw = struct.pack("<IIII", width, height, 1, 1)
    size = width if vertical else height
    pixels = [bytes((*rgb, 255) if start <= i / size < stop else (0, 0, 0, 255)) for i in range(size)]
    raw += b"".join(pixels) * height if vertical else b"".join(pixel * width for pixel in pixels)
    return gzip.compress(raw)


class Capture(unittest.TestCase):
    def device_helpers(self):
        test = str(Path(__file__).with_name("device-test.py"))
        with tempfile.TemporaryDirectory() as directory:
            apk = str(Path(directory, "app.apk"))
            with ZipFile(apk, "w") as archive:
                archive.writestr("AndroidManifest.xml", b"manifest")
                archive.writestr("classes.dex", b"code")
            with patch.object(sys, "argv", [test, "--apk", apk]), \
                    patch("subprocess.Popen", side_effect=AssertionError("unexpected process")):
                return runpy.run_path(test)

    def test_a_failed_screen_capture_still_reports_the_timeout(self):
        until = self.device_helpers()["until"]
        report = Mock()
        with patch.dict(until.__globals__, check=report, Screen=Mock(side_effect=RuntimeError("short frame")),
                        adb=Mock(side_effect=OSError("unreachable")),
                        shot=Mock(side_effect=OSError("no space"))):
            self.assertIsNone(until("offline", lambda: False, 0))
        report.assert_called_once()
        self.assertEqual(report.call_args.args[:2], ("offline", False))
        self.assertIn("unavailable", report.call_args.args[2])

    def test_timeout_identifies_a_blocking_dialog_without_printing_window_titles(self):
        until = self.device_helpers()["until"]
        for owner, expected in (("com.android.systemui", "Android System UI"),
                                ("org.signox.player", "Signox"),
                                ("private.example", "another app")):
            with self.subTest(owner=owner):
                focus = ("  mCurrentFocus=Window{5dccc13 u0 Application Not Responding: " + owner + "}\n"
                         "  mFocusedApp=ActivityRecord{75f298c u0 org.signox.player/.MainActivity t51}\n"
                         "  private title")
                report = Mock()
                device = Mock(return_value=focus)
                with patch.dict(until.__globals__, check=report, Screen=Mock(side_effect=RuntimeError()),
                                adb=device):
                    self.assertIsNone(until("offline", lambda: False, 0))
                # The "windows" subcommand omits mCurrentFocus on Android 15.
                device.assert_called_once_with("shell", "dumpsys window | grep mCurrentFocus=", timeout=4)
                report.assert_called_once()
                self.assertEqual(report.call_args.args[:2], ("offline", False))
                self.assertIn(expected + " is not responding", report.call_args.args[2])
                self.assertNotIn("private", report.call_args.args[2])

    def test_an_unrelated_window_is_never_reported_as_a_blocker(self):
        classify_dialog = self.device_helpers()["blocking_dialog"]
        with patch.dict(classify_dialog.__globals__, adb=Mock(return_value=(
            "  mCurrentFocus=Window{fedcb u0 private title}\n"
            "  some other Window{5dccc13 u0 Application Not Responding: com.android.systemui}"))):
            self.assertEqual(classify_dialog(), "")

    def test_device_waits_and_cpu_samples_use_elapsed_time(self):
        helpers = self.device_helpers()
        clock = Mock()
        clock.time.side_effect = AssertionError("wall clock read during elapsed time measurement")
        clock.monotonic.side_effect = [20, 20.25, 20.5, 50, 50, 65, 65]
        report = Mock()
        shell = Mock(side_effect=["42", "100", "TOTAL PSS: 1024  TOTAL RSS: 2048", "42"])
        with patch.dict(helpers["until"].__globals__, time=clock, check=report, sh=shell,
                        cpu_ticks=Mock(side_effect=[300, 450])), patch("builtins.print") as output:
            self.assertTrue(helpers["until"]("ready", lambda: True, 5))
            report.assert_called_once_with("ready", True, "0.5 s")
            helpers["measure"](0.25)
            self.assertIn("processor 10.0 % of one core", output.call_args.args[0])

    def test_pairing_captures_are_private_and_never_replace_previous_files(self):
        helpers = self.device_helpers()
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory, "shots")
            helpers["args"].shots = str(target)
            with patch.dict(helpers["shot"].__globals__, adb=Mock(side_effect=[b"first", b"second"])):
                helpers["shot"]("2-pairing")
                helpers["shot"]("2-pairing")
            self.assertEqual((target / "2-pairing.png").read_bytes(), b"first")
            captures = list(target.glob("*.png"))
            self.assertEqual(sorted(f.read_bytes() for f in captures), [b"first", b"second"])
            if os.name == "posix":
                for path in [target, *captures]:
                    self.assertEqual(path.stat().st_mode & 0o077, 0)

    def test_failed_screenshot_leaves_no_empty_file(self):
        helpers = self.device_helpers()
        with tempfile.TemporaryDirectory() as directory:
            helpers["args"].shots = directory
            for adb in [Mock(side_effect=RuntimeError()), Mock(return_value=b"")]:
                with patch.dict(helpers["shot"].__globals__, adb=adb), self.assertRaises(RuntimeError):
                    helpers["shot"]("2-pairing")
            self.assertEqual(list(Path(directory).iterdir()), [])

    def test_crash_check_accepts_one_induced_error_only(self):
        induced = self.device_helpers()["induced_crash"]
        current = "The app restarted after android.app.RemoteServiceException at ActivityThread:1."
        self.assertTrue(induced([current]))
        self.assertTrue(induced(["The app restarted after an error: shell-induced crash"]))
        self.assertFalse(induced([current, current]))
        self.assertFalse(induced(["The app restarted after a native crash."]))
        self.assertFalse(induced([]))

    def test_device_reset_never_starts_with_a_missing_or_malformed_apk(self):
        test = str(Path(__file__).with_name("device-test.py"))
        with tempfile.TemporaryDirectory() as directory:
            apk = str(Path(directory, "app.apk"))
            with ZipFile(apk, "w") as archive:
                archive.writestr("AndroidManifest.xml", b"manifest")
                archive.writestr("classes.dex", b"code")
            broken = Path(directory, "empty.apk")
            broken.write_bytes(b"")
            for arguments in (
                ["--apk", apk + ".absent"], ["--apk", str(broken)],
                ["--apk", apk, "--upgrade-from", str(broken)],
                ["--apk", apk, "--update-apk", str(broken)],
            ):
                with self.subTest(arguments=arguments), patch.object(sys, "argv", [test, *arguments]), \
                        patch("subprocess.Popen", side_effect=AssertionError("unexpected process")):
                    with self.assertRaisesRegex(SystemExit, "APK"):
                        runpy.run_path(test)

    def test_device_colours_and_distinct_overlays(self):
        for rgb, name in [
            ((30, 60, 200), "blue"), ((76, 92, 208), "blue"),
            ((80, 186, 108), "green"), ((20, 140, 60), "green"),
            ((200, 30, 30), "red"), ((233, 180, 57), "poster"), ((8, 8, 8), "black"),
        ]:
            self.assertEqual(classify(rgb), name)
        for rgb in [(255, 254, 255), (90, 90, 90), (200, 15, 200)]:
            self.assertEqual(classify(rgb), str(rgb))

    def test_truncation_and_orientation(self):
        movie = screen(90, 160, (76, 92, 208), 0.35, 0.65)
        phone = Frame(Mock(side_effect=[movie[:-10], movie]))
        self.assertEqual(phone.colour(), "blue")
        self.assertEqual(phone.colour(0.1, 0.1), "black")
        self.assertEqual(Frame(Mock(return_value=screen(90, 160, (80, 186, 108), 0.13, 0.22))).colour(), "green")
        self.assertEqual(Frame(Mock(return_value=screen(160, 90, (200, 30, 30)))).colour(), "red")
        with self.assertRaises(RuntimeError):
            Frame(Mock(return_value=b""))

    def test_quarter_turn_uses_the_coloured_band_with_and_without_side_bars(self):
        for width, height in ((160, 90), (90, 160), (120, 120)):
            with self.subTest(width=width, height=height):
                fraction = min(width, height * 9 / 16) / width
                # Only the band just inside the right edge of the turned
                # video is red. Its centre may be covered by the moving square.
                data = screen(width, height, (200, 30, 30), 0.5 + 0.27 * fraction,
                              0.5 + 0.38 * fraction, vertical=True)
                frame = Frame(Mock(return_value=data))
                self.assertEqual(frame.quarter_turn_colour(), "red")


if __name__ == "__main__":
    unittest.main()
