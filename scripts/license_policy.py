"""Reviewed distribution choices. Reject new expressions and modules for review."""
import re

# These expressions occur in the locked runtime graph. A new combination
# (even an OR) needs review with its accompanying copyright notices.
REVIEWED = {
    "Apache-2.0", "Apache-2.0 AND ISC", "Apache-2.0 OR BSL-1.0", "Apache-2.0 OR ISC OR MIT",
    "Apache-2.0 OR MIT", "Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT",
    "BSD-3-Clause", "CDLA-Permissive-2.0", "ISC", "MIT", "MIT AND BSD-3-Clause",
    "MIT OR Apache-2.0", "OFL-1.1", "Unlicense OR MIT", "Zlib",
}

# Group, notice title and exact runtime artifacts covered by the Apache text.
ANDROID = {
    "androidx.annotation": ("AndroidX Annotation", ("annotation", "annotation-jvm", "annotation-experimental")),
    "androidx.exifinterface": ("AndroidX ExifInterface", ("exifinterface",)),
    "androidx.media3": ("AndroidX Media3", (
        "media3-common", "media3-container", "media3-database", "media3-datasource",
        "media3-decoder", "media3-exoplayer", "media3-extractor",
    )),
    "com.google.guava": ("Guava", ("guava", "failureaccess", "listenablefuture")),
    "org.jetbrains": ("JetBrains Annotations", ("annotations",)),
    "org.jetbrains.kotlin": ("Kotlin standard library", ("kotlin-stdlib",)),
    "org.jspecify": ("JSpecify", ("jspecify",)),
}


def check_license(package, expression):
    normal = " ".join((expression or "").replace("/", " OR ").split())
    if normal not in REVIEWED:
        raise ValueError(f"{package}: review licence {expression!r} and its notices before distribution")


def android_notices(report):
    """Match Gradle's plain releaseRuntimeClasspath tree including transitive deps."""
    names = set()
    for line in report.splitlines():
        branch = re.match(r"^[ |]*(?:\+|\\)--- (.+)$", line)
        if not branch:
            continue
        dependency = branch.group(1)
        if "FAILED" in dependency or "(n)" in dependency:
            raise ValueError(f"Unresolved release dependency: {dependency}")
        parts = dependency.split(":")
        if len(parts) < 3 or parts[0] not in ANDROID or parts[1] not in ANDROID[parts[0]][1]:
            raise ValueError(f"Missing Android licence notice for {dependency}")
        names.add(ANDROID[parts[0]][0])
    if not names or "releaseRuntimeClasspath" not in report:
        raise ValueError("No Android release dependencies found")
    return sorted(names)
