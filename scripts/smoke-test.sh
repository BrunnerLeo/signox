#!/bin/sh
# Checks a deployment from the outside, using only curl.
#
#   scripts/smoke-test.sh native             starts the local release binary
#   scripts/smoke-test.sh docker             builds and starts an isolated Compose project
#
#   scripts/smoke-test.sh docker-ffmpeg      tests conversion and the rest of the same deployment
#
# Covers: health check, dashboard, first-run setup, upload, playlist, pairing,
# manifest, download with resume, restart with data, backup and restore.
set -eu
cd "$(dirname "$0")/.."
mode=${1:-native}
case $mode in native|docker|docker-ffmpeg) ;; *) echo "Use native, docker or docker-ffmpeg" >&2; exit 2 ;; esac
root=$PWD
work=$(mktemp -d)
port=${SMOKE_PORT:-18080}
base=http://127.0.0.1:$port
password=smoke-$(od -An -N8 -tx1 /dev/urandom | tr -d ' \n')
pid=

step() { printf '%-46s' "$1"; }
ok() { echo ok; }
fail() { echo "FAILED: $1"; [ -f "$work/log" ] && tail -20 "$work/log"; exit 1; }

compose() {
    if [ "$mode" = docker-ffmpeg ]; then set -- -f compose.secret.yaml "$@"; fi
    SIGNOX_ADMIN_PASSWORD=$env_password SIGNOX_ADMIN_PASSWORD_FILE="$work/admin-password" \
    SIGNOX_BIND=127.0.0.1 SIGNOX_PORT=$port SIGNOX_BACKUP_DIR=${SIGNOX_SMOKE_BIND:-archives} \
    SIGNOX_ADMIN_USERNAME=admin SIGNOX_SECURE_COOKIES=false SIGNOX_MEMORY=$memory \
    docker compose --env-file "$work/empty.env" -p "$project" -f compose.yaml -f "$work/test.yaml" "$@"; }
binary() { SIGNOX_LISTEN=127.0.0.1:$port SIGNOX_DATA_DIR=$data SIGNOX_WEB_DIR=${SIGNOX_SMOKE_WEB_DIR:-$root/web/dist} \
    SIGNOX_ADMIN_PASSWORD=$password exec "${SIGNOX_SERVER_BINARY:-$root/target/release/signox-server}" "$@"; }

if [ "$mode" != native ]; then
    # Default to disposable volumes. For a bind test pass a new empty
    # directory that container UID 10001 can write to on the Docker host.
    if [ -n "${SIGNOX_SMOKE_BIND:-}" ]; then
        case "$SIGNOX_SMOKE_BIND" in /*) ;; *) echo "Use an absolute test directory" >&2; exit 1 ;; esac
        [ "$mode" = docker ] && [ -d "$SIGNOX_SMOKE_BIND" ] && [ -z "$(ls -A "$SIGNOX_SMOKE_BIND")" ] || {
            echo "SIGNOX_SMOKE_BIND requires docker mode and an empty directory." >&2; exit 1;
        }
    fi
    project=signox-smoke-$(od -An -N6 -tx1 /dev/urandom | tr -d ' \n')
    memory=256m
    target=minimal
    env_password=$password
    if [ "$mode" = docker-ffmpeg ]; then
        target=with-ffmpeg
        memory=1g
        env_password=
        # Docker mounts this file directly. Its parent is private to the test.
        printf '%s\n' "$password" >"$work/admin-password"
        chmod 444 "$work/admin-password"
    fi
    : >"$work/empty.env"
    cat >"$work/test.yaml" <<EOF
services:
  cms:
    image: $project:local
    build:
      context: .
      target: $target
volumes:
  archives:
EOF
    start() { compose up -d --no-build --pull never --wait >"$work/log" 2>&1; }
    stop() { compose stop >"$work/log" 2>&1; }
    run() { compose run --rm cms "$@" >"$work/log" 2>&1; }
    health() { compose exec -T cms /signox-server healthcheck; }
    backups=/backups
    cleanup() {
        result=0
        compose down -v --rmi all >/dev/null || result=1
        rm -rf "$work"
        if [ "$result" = 1 ]; then echo "Check cleanup of $project" >&2; exit 1; fi
    }
else
    data=$work/data
    start() { binary serve >>"$work/log" 2>&1 & pid=$!; }
    stop() { kill "$pid"; wait "$pid" || true; pid=; }
    # Subshells, because binary() replaces the shell that calls it.
    run() { (binary "$@") >>"$work/log" 2>&1; }
    health() { (binary healthcheck); }
    backups=$work
    cleanup() { [ -z "$pid" ] || kill "$pid" 2>/dev/null || true; rm -rf "$work"; }
fi
trap cleanup EXIT
trap 'exit 1' INT TERM
if [ "$mode" != native ]; then
    step "build $target image"; compose build cms >"$work/log" 2>&1 || fail build; ok
fi

api() { method=$1 path=$2; shift 2
    curl -sS --fail-with-body -b "$work/cookies" -c "$work/cookies" -X "$method" -H 'x-signox-request: 1' "$base$path" "$@"; }
json() { api "$1" "$2" -H 'content-type: application/json' -d "$3"; }
field() { sed -n "s/.*\"$1\":\"\{0,1\}\([^\",}]*\).*/\1/p" | head -1; }
ready() { for _ in $(seq 100); do curl -sf "$base/healthz" >/dev/null 2>&1 && return; sleep 0.1; done; fail "no answer"; }

halt() { stop; ! curl -s -o /dev/null "$base/healthz" || fail "still running"; }

step "start"; start || fail "start"; ready; ok
step "health check command"; health || fail "unhealthy"; ok
step "dashboard is served"
curl -sf "$base/" -o "$work/index.html" && grep -q '<title>Signox' "$work/index.html" || fail "no dashboard"
for ext in js css; do
    asset=$(sed -n "s|.*\"\(/assets/[A-Za-z0-9_-]*\.$ext\)\".*|\1|p" "$work/index.html" | head -1)
    [ -n "$asset" ] && curl -sf "$base$asset" -o "$work/$ext" && [ -s "$work/$ext" ] || fail "missing $ext"
    if grep -q '<title>Signox' "$work/$ext"; then fail "$ext returned HTML"; fi
done
ok
step "management needs a login"
[ "$(curl -s -o /dev/null -w '%{http_code}' "$base/api/media")" = 401 ] || fail "not protected"; ok
step "login"; json POST /api/session "{\"username\":\"admin\",\"password\":\"$password\"}" >/dev/null || fail login; ok
if [ "$mode" = docker-ffmpeg ]; then
    step "load first password from a mounted secret"
    compose exec -T cms sh -ec 'test -z "$SIGNOX_ADMIN_PASSWORD" && test -s "$SIGNOX_ADMIN_PASSWORD_FILE"' || fail "password file"
    ok
    step "convert a portrait AVI without enlarging"
    compose exec -T cms ffmpeg -nostdin -loglevel error -f lavfi -i color=blue:size=180x320:duration=1 \
        -c:v mpeg4 -f avi pipe:1 >"$work/small.avi" || fail "create AVI"
    converted=$(api POST '/api/media?name=small.avi' --data-binary @"$work/small.avi") || fail "upload AVI"
    for pair in '"converted":true' '"width":180' '"height":320' '"codec":"avc1"'; do
        echo "$converted" | grep -q "$pair" || fail "conversion result missing $pair"
    done
    ok
fi
step "upload two videos"
a=$(api POST '/api/media?name=red.mp4' --data-binary @testdata/media/red-2s.mp4 | field id)
b=$(api POST '/api/media?name=blue.mp4' --data-binary @testdata/media/blue-3s.mp4 | field id)
[ -n "$a" ] && [ -n "$b" ] || fail upload; ok
step "create and assign a playlist"
p=$(json POST /api/playlists "{\"name\":\"Loop\",\"items\":[{\"media_id\":$a},{\"media_id\":$b}]}" | field id)
json PUT /api/settings "{\"timezone\":\"Europe/Berlin\",\"default_playlist_id\":$p}" >/dev/null || fail settings; ok
step "pair a display"
offer=$(json POST /api/device/pairing '{"model":"smoke"}'); code=$(echo "$offer" | field code); token=$(echo "$offer" | field secret)
json POST /api/devices/pair "{\"code\":\"$code\",\"name\":\"Smoke\"}" >/dev/null || fail pairing; ok
device() { curl -sS -f -H "authorization: Bearer $token" "$@"; }
step "manifest contains both videos"
[ "$(device "$base/api/device/manifest" | grep -o '"sha256"' | wc -l | tr -d ' ')" = 2 ] || fail manifest; ok
step "download resumes and is identical"
device -r 0-4999 -o "$work/video" "$base/api/device/media/$a"
device -C - -o "$work/video" "$base/api/device/media/$a"
cmp "$work/video" testdata/media/red-2s.mp4 || fail different; ok
step "backup while running"
live() {
    if [ "$mode" != native ]; then
        compose exec -T cms /signox-server "$@" >/dev/null
    else
        run "$@"
    fi
}
live backup "$backups/one" || fail backup; ok
step "rotate only timestamped backups"
old="$backups/signox-20260101-000001"
latest="$backups/signox-20260101-000002"
live backup "$old" --keep 1 && live backup "$latest" --keep 1 || fail rotation
if live verify-backup "$old" 2>/dev/null; then fail "old backup is still present"; fi
live verify-backup "$latest" || fail "new backup missing"; ok
if [ "$mode" = docker ] && [ -n "${SIGNOX_SMOKE_BIND:-}" ]; then
    step "backup script and host bind mount"
    COMPOSE_PROJECT_NAME=$project COMPOSE_FILE="$root/compose.yaml:$work/test.yaml" COMPOSE_DISABLE_ENV_FILE=1 \
        SIGNOX_BACKUP_DIR=$SIGNOX_SMOKE_BIND SIGNOX_ADMIN_PASSWORD=$env_password SIGNOX_PORT=$port \
        scripts/backup.sh 1 >"$work/log" 2>&1 || fail "backup script"
    set -- "$SIGNOX_SMOKE_BIND"/signox-*
    [ "$#" = 1 ] && [ -d "$1" ] && [ "${1##*/}" != "${latest##*/}" ] || fail "rotation on host"
    live verify-backup "$backups/${1##*/}" || fail "verify host snapshot"
    ok
fi
step "verify backup before restore"
live verify-backup "$backups/one" || fail verify
ok
step "restart keeps the data"; halt; start; ready
device -o /dev/null "$base/api/device/manifest" || fail "pairing lost"; ok
step "restore brings back deleted content"
json PUT /api/settings '{"timezone":"UTC","default_playlist_id":null}' >/dev/null
api DELETE "/api/playlists/$p" >/dev/null
halt; run restore $backups/one --replace || fail restore; start; ready
[ "$(device "$base/api/device/manifest" | grep -o '"sha256"' | wc -l | tr -d ' ')" = 2 ] || fail "content missing"; ok
echo "All checks passed ($mode)."
