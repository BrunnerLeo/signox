#!/usr/bin/env python3
"""Collects the licences of everything that Signox distributes.

    python3 scripts/licenses.py [--check]

Writes one file for the server with its dashboard and one for the APK. With
--check, it also fails if they are out of date. Requires cargo, npm ci in web,
JAVA_HOME and ANDROID_HOME for the release runtime dependency graph.
"""
import json, os, re, subprocess, sys
from license_policy import android_notices, check_license

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SERVER = "web/public/licenses.txt"
APP = "android/app/src/main/assets/licenses.txt"
TARGETS = ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl", "aarch64-apple-darwin"]


def run(*command):
    return subprocess.run(command, cwd=ROOT, check=True, capture_output=True, text=True).stdout


def texts(folder, licence):
    """The licence files of a package; with a choice, the MIT licence."""
    files = sorted(f for f in os.listdir(folder)
                   if re.match(r"(?i)(licen[cs]e|copying|notice|unlicense)", f) and os.path.isfile(f"{folder}/{f}"))
    mit = [f for f in files if "mit" in f.lower()]
    if mit and " AND " not in licence:
        files = mit
    if not files:
        sys.exit(f"No licence file in {folder}; add it by hand.")
    return [open(f"{folder}/{f}", encoding="utf-8").read().replace("\r\n", "\n").strip("\n") for f in files]


def render(intro, packages):
    """Packages with the same text share one section."""
    sections = {}
    for name, licence, parts in packages:
        for text in parts:
            sections.setdefault(re.sub(r"[ \t]+\n", "\n", text), []).append(f"{name} ({licence})")
    out = [intro.strip()]
    for text, names in sections.items():
        out.append("=" * 78 + "\n" + "\n".join(sorted(names)) + "\n" + "-" * 78 + "\n\n" + text)
    return "\n\n".join(out) + "\n"


crates = {}
for target in TARGETS:
    tree = run("cargo", "tree", "--locked", "-p", "signox-server", "-e", "normal,no-proc-macro", "--target", target,
               "--prefix", "none", "--format", "{p}")
    crates |= {tuple(line.split()[:2]): None for line in tree.splitlines() if line}
packages = []
for p in json.loads(run("cargo", "metadata", "--locked", "--format-version", "1"))["packages"]:
    if (p["name"], "v" + p["version"]) in crates and p["source"]:
        check_license(p["name"], p["license"])
        licence = (p["license"] or "see below").replace("/", " OR ")
        packages.append((p["name"], licence, texts(os.path.dirname(p["manifest_path"]), licence)))
        if p["name"] == "serde":
            apache = open(os.path.dirname(p["manifest_path"]) + "/LICENSE-APACHE").read().strip("\n")
packages.sort()
lock = json.load(open(f"{ROOT}/web/package-lock.json"))["packages"]
for path, p in lock.items():
    if path and not p.get("dev"):
        check_license(path, p.get("license"))
        packages.append((path.removeprefix("node_modules/"), p["license"], texts(f"{ROOT}/web/{path}", p["license"])))

android = android_notices(run("android/gradlew", "-p", "android", "--console=plain", "-q",
                              ":app:dependencies", "--configuration", "releaseRuntimeClasspath"))
own = open(f"{ROOT}/LICENSE").read().strip()
results = {
    SERVER: render(f"""Signox is distributed under the MIT license:

{own}

It contains the works below. SQLite, which is part of the server, is in the
public domain. The server also contains the Rust standard library (MIT OR
Apache-2.0, The Rust Project contributors) and, in the container, musl libc
(MIT, Copyright (c) 2005-2020 Rich Felker, et al.).""", packages),
    APP: render(f"""Signox is distributed under the MIT license:

{own}

It contains the works below.""", [(n, "Apache-2.0", [apache]) for n in android]),
}
stale = []
for path, content in results.items():
    full = f"{ROOT}/{path}"
    if not os.path.exists(full) or open(full, encoding="utf-8").read() != content:
        stale.append(path)
        if "--check" not in sys.argv:
            os.makedirs(os.path.dirname(full), exist_ok=True)
            open(full, "w", encoding="utf-8").write(content)
if stale and "--check" in sys.argv:
    sys.exit(f"Out of date, run scripts/licenses.py: {', '.join(stale)}")
print("Written:" if stale else "Up to date.", ", ".join(stale))
