#!/usr/bin/env python3
"""Regression frames from the phone and TV emulator test paths."""
import gzip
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
                        shot=Mock(side_effect=OSError("no space"))):
            self.assertIsNone(until("offline", lambda: False, 0))
        report.assert_called_once()
        self.assertEqual(report.call_args.args[:2], ("offline", False))
        self.assertIn("unavailable", report.call_args.args[2])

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
