"""Keep local paths and account names out of the native CMS package."""
import gzip
import mmap
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile


def build_paths(source, env):
    home = Path(env.get("HOME") or Path.home())
    cargo = Path(env.get("CARGO_HOME") or home / ".cargo")
    for path, target in ((home, "/build/home"), (cargo, "/build/cargo"), (source, "/build/source")):
        for directory in dict.fromkeys((path.absolute(), path.resolve())):
            if directory != directory.parent:
                yield str(directory), target


def flags(source, env):
    # Cargo separates encoded flags with ASCII unit separators. A build path
    # containing spaces must still reach rustc as a single option.
    previous = env.get("CARGO_ENCODED_RUSTFLAGS")
    values = previous.split("\x1f") if previous else env.get("RUSTFLAGS", "").split()
    values.extend(f"--remap-path-prefix={path}={target}" for path, target in build_paths(source, env))
    return "\x1f".join(values)


def build():
    source = Path.cwd()
    env = dict(os.environ, CARGO_ENCODED_RUSTFLAGS=flags(source, os.environ),
               CARGO_TARGET_DIR=str(source / "target"))
    subprocess.run(["cargo", "build", "--locked", "--release", "-j", env.get("CARGO_BUILD_JOBS") or "2"],
                   env=env, check=True)
    # Match the entire remapped prefix first. For example, /cargo/ inside
    # /build/cargo/ is safe even when the builder sets CARGO_HOME=/cargo.
    # Keep scanning for any original path elsewhere in the binary.
    paths = list(build_paths(source, env))
    aliases = {os.fsencode(target + "/") for _, target in paths}
    local = {os.fsencode(path + "/") for path, _ in paths} - aliases
    prefixes = sorted(aliases | local, key=len, reverse=True)
    pattern = re.compile(b"|".join(map(re.escape, prefixes)))
    with (source / "target/release/signox-server").open("rb") as binary:
        with mmap.mmap(binary.fileno(), 0, access=mmap.ACCESS_READ) as data:
            if any(match.group() in local for match in pattern.finditer(data)):
                raise ValueError("The CMS binary still contains a local build path")


def archive(folder, target, epoch):
    def metadata(entry):
        if not (entry.isfile() or entry.isdir()):
            raise ValueError("The CMS package accepts only regular files and directories")
        entry.uid = entry.gid = 0
        entry.uname = entry.gname = "root"
        entry.mtime = epoch
        entry.mode = 0o755 if entry.isdir() or entry.mode & 0o111 else 0o644
        return entry

    with target.open("xb") as file, gzip.GzipFile(filename="", mode="wb", fileobj=file, mtime=epoch) as stream:
        with tarfile.open(fileobj=stream, mode="w") as tar:
            tar.add(folder, arcname=folder.name, filter=metadata)


if __name__ == "__main__":
    if sys.argv[1:] == ["build"]:
        build()
    elif len(sys.argv) == 5 and sys.argv[1] == "archive":
        archive(Path(sys.argv[2]), Path(sys.argv[3]), int(sys.argv[4]))
    else:
        sys.exit("Use build or archive <folder> <output> <epoch>")
