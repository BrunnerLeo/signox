#!/bin/sh
# No binaries or signing keys required. Configuration failures must happen
# before packaging so a missing previous build cannot disable upgrade checks.
set -eu
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
reject() {
    expected=$1
    shift
    if "$@" scripts/package.sh "$work" >"$work/output" 2>&1 || ! grep -Fq "$expected" "$work/output"; then
        echo "Expected package rejection containing $expected" >&2
        cat "$work/output" >&2
        exit 1
    fi
}
unset SIGNOX_PREVIOUS_APK SIGNOX_FIRST_RELEASE
reject 'SIGNOX_PREVIOUS_APK' env
reject 'only one' env SIGNOX_FIRST_RELEASE=1 SIGNOX_PREVIOUS_APK=example.apk
reject 'readable' env SIGNOX_PREVIOUS_APK="$work/missing.apk"
reject 'SIGNOX_FIRST_RELEASE' env SIGNOX_FIRST_RELEASE=true
python3 scripts/test-release-notes.py
python3 scripts/test-release-host.py
version=$(python3 -c 'import json; print(json.load(open("web/package.json"))["version"])')
python3 scripts/release_notes.py --guide docs/installation.md "$version"
echo "Release packaging configuration checks passed."
