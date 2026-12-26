#!/usr/bin/env python3
"""Exercise all four gates without any real signing material."""
from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from release_notes import verify, verify_guide


class ReleaseNotes(unittest.TestCase):
    def test_guide_installs_the_current_artifact(self):
        guide = "More in [notes](release-1.2.3.md).\nadb install -r signox-player-1.2.3-release.apk\n"
        verify_guide(guide, "1.2.3")
        for stale in (guide.replace("1.2.3", "1.2.2", 1), guide.replace("1.2.3-release", "1.1.9-release"),
                      guide + "adb install -r signox-player-1.0.0-release.apk\n"):
            with self.assertRaises(ValueError):
                verify_guide(stale, "1.2.3")

    def test_artifacts_match_notes(self):
        with TemporaryDirectory() as work:
            apk = Path(work) / "build.apk"
            apk.write_bytes(b"x" * 1234)
            digest = sha256(apk.read_bytes()).hexdigest()
            cert = "b" * 64
            rows = [
                "| Version | 1.2.3, version code **4** |",
                "| Size | 1,234 bytes |",
                f"| APK SHA-256 | `{digest}` |",
                f"| Signing certificate SHA-256 | `{cert}` |",
            ]
            notes = "\n".join(rows)
            verify(notes, apk, "1.2.3", "4", cert)
            for original in ("1.2.3", "**4**", "1,234", digest, cert):
                with self.assertRaises(ValueError):
                    verify(notes.replace(original, "stale"), apk, "1.2.3", "4", cert)
            for row in rows:
                with self.assertRaises(ValueError):
                    verify(notes + "\n" + row, apk, "1.2.3", "4", cert)
            apk.write_bytes(b"y" * 1234)
            with self.assertRaisesRegex(ValueError, "APK SHA-256"):
                verify(notes, apk, "1.2.3", "4", cert)


if __name__ == "__main__":
    unittest.main()
