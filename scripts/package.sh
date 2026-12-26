#!/bin/sh
# Package freshly built, tested binaries from a clean checkout. Requires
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
version=$(node -p "require('./web/package.json').version")
[ "$(target/release/signox-server --version)" = "signox-server $version" ] || fail "Rebuild the release server."
grep -Fxq "    image: signox/cms:$version" compose.yaml || fail "Check the Compose image tag."
test -s web/dist/index.html || fail "Build the dashboard first."
test -s "docs/release-$version.md" || fail "Write the release notes first."
parent=${1:-dist}
out="$parent/signox-$version"
mkdir -p "$parent"
[ ! -e "$out" ] || fail "$out already exists."
work=$(mktemp -d "$parent/.pack.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir "$work/files"

certificate() {
    apksigner verify --print-certs "$1" >"$work/cert" || fail "Invalid signature on $1"
    digest=$(sed -n 's/^Signer #1 certificate SHA-256 digest: //p' "$work/cert")
    [ "${#digest}" -eq 64 ] || fail "Unable to identify signer of $1"
    printf '%s\n' "$digest"
}
version_code() { printf '%s\n' "$1" | sed -n "s/.*versionCode='\([0-9]*\)'.*/\1/p"; }

for variant in debug release; do
    apk="android/app/build/outputs/apk/$variant/app-$variant.apk"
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
        echo "Release version code $code, signing certificate SHA-256 $signer"
    fi
    cp "$apk" "$work/files/signox-player-$version-$variant.apk"
done

git archive --prefix="signox-$version/" --format=tar.gz -o "$work/files/signox-$version-source.tar.gz" HEAD
cms="signox-cms-$version-$(uname -s)-$(uname -m)"
mkdir -p "$work/$cms/web"
cp target/release/signox-server LICENSE "$work/$cms/"
cp -R web/dist "$work/$cms/web/"
cat > "$work/$cms/README.txt" <<END
Signox $version
From this directory, run SIGNOX_LISTEN=127.0.0.1:8080 ./signox-server
Open http://127.0.0.1:8080 and enter the setup code printed in the terminal.
The data directory holds the database and media. Back it up before updating.
See docs/installation.md in the source archive for networking and TLS.
END
COPYFILE_DISABLE=1 tar -czf "$work/files/$cms.tar.gz" -C "$work" "$cms"
git rev-parse HEAD > "$work/files/COMMIT"
(cd "$work/files" && shasum -a 256 COMMIT *.apk *.tar.gz > SHA256SUMS && shasum -a 256 -c SHA256SUMS)
# Only these three files are intended for the public release.
publish="$work/files/github"
mkdir "$publish"
cp "$work/files/signox-player-$version-release.apk" "$publish/"
cp "docs/release-$version.md" "$publish/RELEASE_NOTES.md"
(cd "$publish" && shasum -a 256 *.apk RELEASE_NOTES.md > SHA256SUMS && shasum -a 256 -c SHA256SUMS)
mv "$work/files" "$out"
echo "$out"
