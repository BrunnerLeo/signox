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

    def test_remaps_only_the_build_inputs_and_preserves_a_locked_build(self):
        with TemporaryDirectory() as work, patch("release_host.subprocess.run") as run:
            root = Path(work)
            binary = root / "target/release/signox-server"
            binary.parent.mkdir(parents=True)
            source = root / "alias"
            source.symlink_to(root, target_is_directory=True)
            remapped = b"/build/source/src/main.rs\0/build/cargo/registry/src/lib.rs\0/build/home/files/data"
            with patch.object(Path, "cwd", return_value=source), \
                    patch.dict(os.environ, HOME="/home", CARGO_HOME="/cargo", CARGO_BUILD_JOBS="2"):
                binary.write_bytes(remapped)
                build()
                run.assert_called_once()
                args, options = run.call_args
                self.assertEqual(args[0], ["cargo", "build", "--locked", "--release", "-j", "2"])
                self.assertTrue(options["check"])
                self.assertEqual(options["env"]["CARGO_TARGET_DIR"], str(source / "target"))
                encoded = options["env"]["CARGO_ENCODED_RUSTFLAGS"].split("\x1f")
                for path, target in [(source, "source"), (source.resolve(), "source"),
                                     ("/home", "home"), ("/cargo", "cargo")]:
                    with self.subTest(path=path):
                        self.assertIn(f"--remap-path-prefix={path}=/build/{target}", encoded)
                        binary.write_bytes(remapped + b"\0" + os.fsencode(path) + b"/private/data")
                        with self.assertRaisesRegex(ValueError, "local build path"):
                            build()

    def test_a_home_named_build_does_not_hide_unmapped_siblings(self):
        with TemporaryDirectory() as work, patch("release_host.subprocess.run"):
            root = Path(work)
            binary = root / "target/release/signox-server"
            binary.parent.mkdir(parents=True)
            with patch.object(Path, "cwd", return_value=root), patch.dict(os.environ, HOME="/build"):
                binary.write_bytes(b"/build/home/project.rs\0/build/source/main.rs")
                build()
                binary.write_bytes(b"/build/home/project.rs\0/build/other/main.rs")
                with self.assertRaisesRegex(ValueError, "local build path"):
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
