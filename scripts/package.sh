#!/bin/sh
# Package freshly built, tested binaries from a clean checkout. Requires
# apksigner and aapt from the SDK build-tools on PATH.
set -eu
cd "$(dirname "$0")/.."
fail() { echo "$*" >&2; exit 1; }
[ -z "$(git status --porcelain)" ] || fail "Commit or set aside outstanding changes first."
version=$(node -p "require('./web/package.json').version")
[ "$(target/release/signox-server --version)" = "signox-server $version" ] || fail "Rebuild the release server."
grep -Fxq "    image: signox/cms:$version" compose.yaml || fail "Check the Compose image tag."
test -s web/dist/index.html || fail "Build the dashboard first."
out="dist/signox-$version"
mkdir -p dist
[ ! -e "$out" ] || fail "$out already exists."
work=$(mktemp -d dist/.pack.XXXXXX)
trap 'rm -rf "$work"' EXIT
mkdir "$work/files"

for variant in debug release; do
    apk="android/app/build/outputs/apk/$variant/app-$variant.apk"
    app=org.signox.player
    if [ "$variant" = debug ]; then app=$app.debug; fi
    apksigner verify "$apk"
    info=$(aapt dump badging "$apk" | head -1)
    case "$info" in
        "package: name='$app' versionCode="*" versionName='$version' "*) ;;
        *) fail "Wrong package or version in $apk" ;;
    esac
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
mv "$work/files" "$out"
echo "$out"
