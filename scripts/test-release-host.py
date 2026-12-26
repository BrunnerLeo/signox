#!/usr/bin/env python3
"""Check host package metadata without a release key or a full Rust build."""
import os
from pathlib import Path
import tarfile
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from release_host import archive, build, flags


class NativePackage(unittest.TestCase):
    def test_build_paths_with_spaces_and_existing_flags(self):
        env = {"HOME": "/home/build account", "CARGO_HOME": "/cache/registry", "RUSTFLAGS": "-C opt-level=s"}
        options = flags(Path("/project/build folder"), env).split("\x1f")
        self.assertEqual(options[:2], ["-C", "opt-level=s"])
        self.assertIn("--remap-path-prefix=/home/build account=/build/home", options)
        self.assertIn("--remap-path-prefix=/cache/registry=/build/cargo", options)
        self.assertIn("--remap-path-prefix=/project/build folder=/build/source", options)
        env["CARGO_ENCODED_RUSTFLAGS"] = "-C\x1flink-arg=with space"
        self.assertEqual(flags(Path("/src"), env).split("\x1f")[:2], ["-C", "link-arg=with space"])

    def test_rejects_an_embedded_build_directory(self):
        with TemporaryDirectory() as work, patch("release_host.subprocess.run"):
            root = Path(work)
            binary = root / "target/release/signox-server"
            binary.parent.mkdir(parents=True)
            with patch.object(Path, "cwd", return_value=root):
                binary.write_bytes(os.fsencode(root / "src/main.rs"))
                with self.assertRaisesRegex(ValueError, "local build path"):
                    build()
                binary.write_bytes(b"/build/source/src/main.rs")
                build()

    def test_archive_has_neutral_owners_and_a_stable_timestamp(self):
        with TemporaryDirectory() as work:
            folder = Path(work) / "signox-cms"
            folder.mkdir()
            binary = folder / "signox-server"
            binary.write_bytes(b"test")
            binary.chmod(0o700)
            first, second = Path(work, "first.tgz"), Path(work, "second.tgz")
            archive(folder, first, 12345)
            os.utime(binary, (90000, 90000))
            archive(folder, second, 12345)
            self.assertEqual(first.read_bytes(), second.read_bytes())
            with tarfile.open(first) as tar:
                self.assertEqual(tar.getnames(), ["signox-cms", "signox-cms/signox-server"])
                for member in tar:
                    self.assertEqual((member.uid, member.gid, member.uname, member.gname), (0, 0, "root", "root"))
                    self.assertEqual(member.mtime, 12345)
                    self.assertEqual(member.mode, 0o755)
            (folder / "link").symlink_to(binary)
            with self.assertRaisesRegex(ValueError, "regular files"):
                archive(folder, Path(work, "third.tgz"), 12345)


if __name__ == "__main__":
    unittest.main()
