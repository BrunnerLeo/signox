#!/bin/sh
# Runs every check that needs neither Docker nor an Android device. The parts
# are independent and run at the same time.
set -eu
cd "$(dirname "$0")/.."
if [ "${SIGNOX_REQUIRE_ANDROID:-0}" = 1 ] && [ -z "${ANDROID_HOME:-}" ]; then
    echo "ANDROID_HOME is required for the player checks." >&2
    exit 1
fi
scripts/test-package.sh
python3 scripts/test-licenses.py
python3 scripts/test-device-frame.py
logs=$(mktemp -d)
trap 'rm -rf "$logs"' EXIT

# The player's end-to-end tests start this binary.
cargo build --locked -q -p signox-server

part() { name=$1; shift; ("$@") >"$logs/$name" 2>&1 & eval "pid_$name=$!"; }
web() { cd web; [ -d node_modules ] || npm ci --no-audit --no-fund; npm test && npm run build; }
android() { cd android; ./gradlew --continue :core:test :app:testDebugUnitTest :app:lintRelease :app:assembleDebug; }

parts="rust web"
part rust cargo test --locked --workspace
part web web
if [ "$(uname -s)" = Darwin ]; then
    parts="$parts fixtures"
    part fixtures scripts/test-make-media.sh
fi
if [ -n "${ANDROID_HOME:-}" ]; then parts="$parts android"; part android android; else echo "android: skipped, ANDROID_HOME is not set"; fi

failed=0
for name in $parts; do
    eval "pid=\$pid_$name"
    if wait "$pid"; then echo "$name: passed"; else echo "$name: FAILED"; cat "$logs/$name"; failed=1; fi
done
exit $failed
