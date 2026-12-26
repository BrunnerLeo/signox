#!/usr/bin/env python3
"""Exercise all four gates without any real signing material."""
from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from release_notes import verify


class ReleaseNotes(unittest.TestCase):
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
