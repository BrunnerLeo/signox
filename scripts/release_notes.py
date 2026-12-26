#!/usr/bin/env python3
"""Check the published release table against the bytes and signer being shipped."""
from hashlib import sha256
from pathlib import Path
import re
import sys


def verify_guide(guide, version):
    instructions = re.findall(r"^adb install -r (signox-player-\S+\.apk)$", guide, re.MULTILINE)
    if instructions != [f"signox-player-{version}-release.apk"] or f"](release-{version}.md)" not in guide:
        raise ValueError(f"Update the player install command and release notes link in docs/installation.md for {version}")


def verify(notes, apk, version, code, certificate):
    digest = sha256()
    with apk.open("rb") as binary:
        for chunk in iter(lambda: binary.read(128 * 1024), b""):
            digest.update(chunk)
    fields = {
        "Version": f"{version}, version code **{code}**",
        "Size": f"{apk.stat().st_size:,} bytes",
        "APK SHA-256": f"`{digest.hexdigest()}`",
        "Signing certificate SHA-256": f"`{certificate}`",
    }
    for field, expected in fields.items():
        values = re.findall(rf"^\| *{re.escape(field)} *\| *([^|\n]+?) *\| *$", notes, re.MULTILINE)
        if values != [expected]:
            raise ValueError(f"Release notes need exactly one {field} row containing {expected}")


if __name__ == "__main__":
    try:
        if sys.argv[1] == "--guide":
            _, _, guide, version = sys.argv
            verify_guide(Path(guide).read_text(encoding="utf-8"), version)
        else:
            notes, apk, version, code, certificate = sys.argv[1:]
            verify(Path(notes).read_text(encoding="utf-8"), Path(apk), version, code, certificate)
    except ValueError as error:
        sys.exit(str(error))
