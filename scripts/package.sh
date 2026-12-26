#!/bin/sh
# Rebuild the tracked commit in isolation and package the results. Requires
# apksigner and aapt from the SDK build-tools on PATH. Pass a parent
# directory to keep candidate and final packages separate.
set -eu
cd "$(dirname "$0")/.."
fail() { echo "$*" >&2; exit 1; }
case ${SIGNOX_FIRST_RELEASE:-0} in
    1)
        [ -z "${SIGNOX_PREVIOUS_APK:-}" ] || fail "Set only one of SIGNOX_FIRST_RELEASE and SIGNOX_PREVIOUS_APK."
        ;;
    0)
        [ -n "${SIGNOX_PREVIOUS_APK:-}" ] || fail "Set SIGNOX_PREVIOUS_APK to the last released APK. For a new signing lineage only, set SIGNOX_FIRST_RELEASE=1."
        [ -f "$SIGNOX_PREVIOUS_APK" ] && [ -r "$SIGNOX_PREVIOUS_APK" ] || fail "The previous APK must be a readable file."
        ;;
    *) fail "SIGNOX_FIRST_RELEASE must be 0 or 1." ;;
esac
[ -z "$(git status --porcelain)" ] || fail "Commit or set aside outstanding changes first."
commit=$(git rev-parse --verify HEAD)
version=$(node -p "require('./web/package.json').version")
grep -Fxq "    image: signox/cms:$version" compose.yaml || fail "Check the Compose image tag."
test -s "docs/release-$version.md" || fail "Write the release notes first."
python3 scripts/release_notes.py --guide docs/installation.md "$version"
signing=${SIGNOX_SIGNING_PROPERTIES:-"$PWD/android/keystore.properties"}
case "$signing" in /*) ;; *) signing="$PWD/android/$signing" ;; esac
[ -f "$signing" ] || fail "Configure release signing before packaging."
parent=${1:-dist}
mkdir -p "$parent"
parent=$(cd "$parent" && pwd -P)
out="$parent/signox-$version"
[ ! -e "$out" ] || fail "$out already exists."
work=$(mktemp -d "$parent/.pack.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir "$work/files"
archive="$work/files/signox-$version-source.tar.gz"
git archive --prefix="signox-$version/" --format=tar.gz -o "$archive" "$commit"
tar -xzf "$archive" -C "$work"
src="$work/signox-$version"

# Build what goes into the source archive. Ignored local files, generated
# assets and pre-existing target directories cannot enter the package.
# Gradle reads the original signing file without copying secrets into src.
echo "Building Signox $version from $commit"
(cd "$src" && python3 scripts/release_host.py build) >"$work/rust.log" 2>&1 &
rust=$!
(cd "$src/web" && npm ci --no-audit --no-fund && npm run build) >"$work/web.log" 2>&1 &
web=$!
(cd "$src/android" && SIGNOX_SIGNING_PROPERTIES="$signing" ./gradlew --no-configuration-cache --max-workers=2 \
    :app:assembleDebug :app:assembleRelease) >"$work/android.log" 2>&1 &
android=$!
failed=0
for part in rust web android; do
    eval "pid=\$$part"
    if wait "$pid"; then echo "$part built"; else tail -40 "$work/$part.log" >&2; failed=1; fi
done
[ "$failed" = 0 ] || fail "A release build failed."
[ "$("$src/target/release/signox-server" --version)" = "signox-server $version" ] || fail "Check the Cargo version."
test -s "$src/web/dist/index.html" || fail "Missing dashboard build."
python3 "$src/scripts/licenses.py" --check

certificate() {
    apksigner verify --print-certs "$1" >"$work/cert" || fail "Invalid signature on $1"
    [ "$(grep -c '^Signer #[0-9][0-9]* certificate SHA-256 digest:' "$work/cert")" = 1 ] || fail "Expected one signer on $1"
    digest=$(sed -n 's/^Signer #1 certificate SHA-256 digest: //p' "$work/cert")
    [ "${#digest}" -eq 64 ] || fail "Unable to identify signer of $1"
    printf '%s\n' "$digest"
}
version_code() { printf '%s\n' "$1" | sed -n "s/.*versionCode='\([0-9]*\)'.*/\1/p"; }

for variant in debug release; do
    apk="$src/android/app/build/outputs/apk/$variant/app-$variant.apk"
    app=org.signox.player
    if [ "$variant" = debug ]; then app=$app.debug; fi
    signer=$(certificate "$apk")
    info=$(aapt dump badging "$apk" | head -1)
    case "$info" in
        "package: name='$app' versionCode="*" versionName='$version' "*) ;;
        *) fail "Wrong package or version in $apk" ;;
    esac
    code=$(version_code "$info")
    [ -n "$code" ] || fail "Missing Android version code."
    if [ "$variant" = debug ]; then
        debug_signer=$signer
        debug_code=$code
    else
        [ "$signer" != "$debug_signer" ] || fail "Release uses the debug key."
        [ "$code" = "$debug_code" ] || fail "APK version codes differ."
        if [ -n "${SIGNOX_PREVIOUS_APK:-}" ]; then
            previous=$(certificate "$SIGNOX_PREVIOUS_APK")
            [ "$previous" = "$signer" ] || fail "The signing certificate changed."
            old=$(aapt dump badging "$SIGNOX_PREVIOUS_APK" | head -1)
            case "$old" in "package: name='$app' "*) ;; *) fail "Wrong previous package." ;; esac
            old_code=$(version_code "$old")
            [ -n "$old_code" ] && [ "$code" -gt "$old_code" ] || fail "The version code did not increase."
        fi
        python3 "$src/scripts/release_notes.py" "$src/docs/release-$version.md" "$apk" "$version" "$code" "$signer"
        echo "Release version code $code, signing certificate SHA-256 $signer"
    fi
    cp "$apk" "$work/files/signox-player-$version-$variant.apk"
done

cms="signox-cms-$version-$(uname -s)-$(uname -m)"
mkdir -p "$work/$cms/web"
cp "$src/target/release/signox-server" "$src/LICENSE" "$work/$cms/"
cp -R "$src/web/dist" "$work/$cms/web/"
cat > "$work/$cms/README.txt" <<END
Signox $version
From this directory, run SIGNOX_LISTEN=127.0.0.1:8080 ./signox-server
Open http://127.0.0.1:8080 and enter the setup code printed in the terminal.
The data directory holds the database and media. Back it up before updating.
See docs/installation.md in the source archive for networking and TLS.
END
python3 "$src/scripts/release_host.py" archive "$work/$cms" "$work/files/$cms.tar.gz" "$(git show -s --format=%ct "$commit")"
# Exercise the exact CMS archive and the dashboard it contains. The smoke
# test chooses a disposable data directory. Ignore deployment variables from
# the caller and use a temporary loopback port.
mkdir "$work/installed"
tar -xzf "$work/files/$cms.tar.gz" -C "$work/installed"
installed="$work/installed/$cms"
port=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
env -i PATH="$PATH" SMOKE_PORT="$port" SIGNOX_SERVER_BINARY="$installed/signox-server" \
    SIGNOX_SMOKE_WEB_DIR="$installed/web/dist" SIGNOX_FFMPEG=off "$src/scripts/smoke-test.sh" native
mkdir -m 700 "$work/files/private"
cp "$src/android/app/build/outputs/mapping/release/mapping.txt" "$work/files/private/"
printf '%s\n' "$commit" > "$work/files/COMMIT"
(cd "$work/files" && shasum -a 256 COMMIT *.apk *.tar.gz private/mapping.txt > SHA256SUMS && shasum -a 256 -c SHA256SUMS)
# Only these three files are intended for the public release.
publish="$work/files/github"
mkdir "$publish"
cp "$work/files/signox-player-$version-release.apk" "$publish/"
cp "$src/docs/release-$version.md" "$publish/RELEASE_NOTES.md"
(cd "$publish" && shasum -a 256 *.apk RELEASE_NOTES.md > SHA256SUMS && shasum -a 256 -c SHA256SUMS)
[ "$(git rev-parse HEAD)" = "$commit" ] || fail "HEAD moved during the build. Run again from the desired commit."
[ ! -e "$out" ] || fail "$out appeared during the build."
mv "$work/files" "$out"
echo "$out"
