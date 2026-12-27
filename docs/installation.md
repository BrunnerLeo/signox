# Installation

## Requirements

- Docker Engine with Compose v2 (2.24 or newer) on Linux, amd64 or arm64
- About 256 MB of memory and enough disk space for your media
- Displays with Android 8.0 or newer that reach the server over the network

Building the image downloads the Rust and Node base images and packages. After
that, Signox needs no connection to the internet.

## CMS with Docker Compose

```sh
test -e .env || cp .env.example .env    # optional, see below
test -d backups || sudo install -d -m 700 -o 10001 -g 10001 backups
docker compose up -d --build
docker compose ps             # "healthy" after a few seconds
```

Without `SIGNOX_ADMIN_PASSWORD`, the log contains a setup code. Open the
dashboard, enter the code and choose a username and password:

```sh
docker compose logs cms | grep "setup code"
```

The database and media are in the volume `signox_data`. Backups go to
`./backups`. If this directory already exists, check that UID 10001 can write
to it. `docker compose down` keeps both. Adding `-v` deletes the volume.

### First password from a file

For unattended setup on Linux, put the initial password on one line in
`secrets/admin-password` or use an existing password file. Keep the parent
directory private. Docker Compose bind-mounts the file, so container user
10001 must be able to read it. For example, on a host without user namespace
remapping use owner 10001 and mode 0400. Before the first start, add these
lines to `.env` and leave `SIGNOX_ADMIN_PASSWORD` unset.

```dotenv
COMPOSE_FILE=compose.yaml:compose.secret.yaml
SIGNOX_ADMIN_PASSWORD_FILE=./secrets/admin-password
```

For built-in HTTPS add `:compose.tls.yaml` to `COMPOSE_FILE`. Use the same
file list for subsequent Compose commands. After creating the administrator,
remove the secret override and its setting and recreate the container with
`docker compose up -d`. The stored password hash remains in the database.

### Configuration

The Compose files pass the documented host settings to the server. With a
native installation, set the server variables directly in its environment.

| Variable | Default | Meaning |
| --- | --- | --- |
| `SIGNOX_BIND`, `SIGNOX_PORT` | `0.0.0.0`, `8080` | Address and port on the host (Compose only) |
| `SIGNOX_ADMIN_USERNAME` | `admin` | Name for the first administrator |
| `SIGNOX_ADMIN_PASSWORD` | – | Creates the administrator on the first start; ignored later |
| `SIGNOX_ADMIN_PASSWORD_FILE` | – | First password file, requires `compose.secret.yaml` with Compose |
| `SIGNOX_SECURE_COOKIES` | on with TLS | Must be `true` when browsers use HTTPS |
| `SIGNOX_TRUST_PROXY` | `false` | Take client addresses from `X-Forwarded-For` |
| `SIGNOX_MAX_UPLOAD_MB` | `4096` | Largest file |
| `SIGNOX_MIN_FREE_MB` | `512` | Uploads stop when less disk space would remain |
| `SIGNOX_TLS_CERT`, `SIGNOX_TLS_KEY` | – | PEM files; both turn HTTPS on |
| `SIGNOX_LISTEN` | `0.0.0.0:8080` | Native listen address. Compose publishes the internal port 8080. |
| `SIGNOX_DATA_DIR`, `SIGNOX_WEB_DIR` | `data`, `web/dist` | Native directories. The images use `/data` and `/web`. |
| `SIGNOX_HEALTH_PORT` | `8081` | Server loopback port for the HTTPS health check |
| `SIGNOX_FFMPEG` | found in `PATH` | Path of ffmpeg for [converting videos](#video-conversion); `off` turns it off |
| `SIGNOX_LOG` | `info` | `error`, `warn`, `info` or `debug` |

### Video conversion

Signox stores H.264, HEVC, VP8, VP9 and AV1 as they are. With ffmpeg on the
server, other videos are converted to H.264 (at most 1920×1080, or 1080×1920 for
upright videos, never enlarged, 30 frames per second) while they are uploaded,
instead of being refused. This applies to AVI, MOV, MKV, WMV, FLV, Ogg and
MPEG files; a file that is damaged or cut off is refused as before. One conversion runs
at a time, limited to an hour. Both the original and the converted file must
fit the upload limit. Allow disk space for both files plus the storage reserve.

The default image has no ffmpeg. Build the variant with it and give it more
memory, e.g. `SIGNOX_MEMORY=1g` in `.env`:

```yaml
# compose.override.yaml
services:
  cms:
    build:
      target: with-ffmpeg
```

Without Docker, install ffmpeg with libx264 so that it is in the `PATH` of the
server. The log says at the start whether it was found.

### Alerts

**Settings → Alerts** takes the address of an incoming webhook, e.g. of Slack,
Mattermost or ntfy. Signox posts there when a display had no contact for the
chosen time and when it returns. There is no e-mail; a webhook service can
forward to it.

### HTTPS

Use HTTPS whenever the network is not fully trusted. Without it, passwords and
device credentials cross the network readable.

**Built in.** Put `cert.pem` (with intermediate certificates) and `key.pem`
into `./tls`, readable for user 10001:

```sh
docker compose -f compose.yaml -f compose.tls.yaml up -d
```

Restart the container after replacing the certificate. For a self-signed
certificate, the player shows the SHA-256 fingerprint and asks once whether to
trust it. Compare it with:

```sh
openssl x509 -in tls/cert.pem -noout -fingerprint -sha256
```

Once confirmed, a display requires that exact, unexpired certificate.
Replacing it requires reconnecting the display and confirming the new
fingerprint. For unattended certificate renewal use a certificate trusted
by the device and a matching host name from the first connection.
The date and time of the display must be right as well. A TV without a battery
clock needs a time server that it can reach.

**Reverse proxy.** Set `SIGNOX_BIND=127.0.0.1`, `SIGNOX_SECURE_COOKIES=true`
and `SIGNOX_TRUST_PROXY=true`. The proxy has to set `X-Forwarded-For`, allow
large request bodies and wait at least 60 seconds for responses, because
players hold a request open until something changes. With nginx:

```nginx
location / {
    proxy_pass http://127.0.0.1:8080;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_read_timeout 90s;
    client_max_body_size 0;
    proxy_request_buffering off;
    proxy_buffering off;
}
```

## Backup and restore

A backup is a directory with a consistent copy of the database, all media and
the APK for the players, each file verified by its SHA-256. The CMS keeps running meanwhile.
If an administrator deletes a file or withdraws an APK between the database
snapshot and the file copy, the backup starts over once. A second such
change or a damaged file stops the backup and leaves previous snapshots
in place. Retry after the changes finish.

```sh
scripts/backup.sh             # writes backups/signox-<time>, keeps the last 14
```

Rotation runs as user 10001 in the container. Run the script from an account
with access to Docker. Pass a positive retention count as its first argument.
It flushes files and directories before pruning older timestamped snapshots.
Successful rotations also clear private, marked staging directories left by
interrupted rotations. Manual backups are never treated as abandoned staging.

To check a snapshot without stopping the server or restoring data, substitute
your backup name below. The command checks SQLite integrity, the expected
schema and references, and sizes and SHA-256 hashes for media and the APK.
A preview picture that is lost or damaged is left out; it does not make a
backup fail. Linked files are refused. Restore only trusted snapshots.

```sh
docker compose exec -T cms /signox-server verify-backup /backups/signox-20260101-030000
```

Backups contain password hashes, hashes of device credentials and all media.
Store them accordingly, and copy them to another machine.

Restore with the server stopped:

```sh
docker compose stop
docker compose run --rm cms restore /backups/signox-20260101-030000 --replace
docker compose start
```

Signox verifies and migrates a private copy first. Allow enough space for both
sets of files. With `--replace`, existing data moves to `before-restore-<time>`
in the data volume. Keep it until you have checked the restored system. Without
`--replace`, even leftover media without a database will stop the restore.
Displays stay paired if they were paired at the time of the backup. All users
have to sign in again.

On a native installation, `media`, `thumbs`, `app` and `tmp` in the data
directory may be links to directories on another disk. All four must be on one
file system, because finished uploads are moved into place. Backups contain
the files themselves. Restore refuses to replace links; restore into a new data
directory instead.

If a restore stops partway through the swap, leave `.signox-restore-pending`
in place. The next start or restore rolls back the incomplete swap before
opening SQLite. Inspect the discarded replacement in `aborted-restore-*`
before reclaiming its space. If recovery reports a conflict, keep the service
stopped and inspect the volume. Never edit the pending directory during a swap.

## Update

```sh
scripts/backup.sh
git pull
docker compose up -d --build
```

The database is migrated at the start. Going back to an older version needs the
backup.

## Administrators

Use **Settings → Administrators** to give trusted operators individual
sign-ins. Each has full access, including the ability to add and remove other
administrators. Enter your own password to confirm account changes. Removing
someone ends their browser sessions and keeps their content and displays.
You cannot remove your own account.

**Recent activity** shows sign-ins, sign-outs and dashboard changes.
**Sessions → Sign out other sessions** ends your other browser sessions without
affecting other administrators or paired players.

## Forgotten password

Use the running container's version of the command. Password recovery requires
an existing database with a matching schema. Only server startup can create or
upgrade that schema. Run this in Bash to keep the password out of shell history.

```sh
read -rs -p "New password: " password && printf '\n'
printf '%s\n' "$password" | docker compose exec -T cms /signox-server set-password admin
unset password
```

## Without Docker

```sh
(cd web && npm ci && npm run build)
cargo build --release
SIGNOX_DATA_DIR=/var/lib/signox target/release/signox-server
```

## Player

### Get the APK

The player runs on Android 8 or later. This checkout builds the
[0.2.1 candidate](release-0.2.1.md). Use the signed APK from the matching
package or build it with your own signing key.

The [published 0.2.0 release](https://github.com/BrunnerLeo/signox/releases/tag/v0.2.0)
has a [signed 0.2.0 APK](https://github.com/BrunnerLeo/signox/releases/download/v0.2.0/signox-player-0.2.0-release.apk).
To check a download, save that release's APK,
`RELEASE_NOTES.md` and `SHA256SUMS` in the same folder and run
`shasum -a 256 -c SHA256SUMS` or `sha256sum -c SHA256SUMS`.
Compare the signing certificate fingerprint in the corresponding release notes.

### Build your own APK

Use JDK 17 or newer and the Android SDK with platform 36.

```sh
cd android
./gradlew :app:assembleDebug      # app/build/outputs/apk/debug/app-debug.apk
./gradlew :app:assembleRelease    # app/build/outputs/apk/release/
```

Release builds are signed if `android/keystore.properties` exists:

```properties
storeFile=keystore/release.keystore
storePassword=...
keyAlias=signox
keyPassword=...
```

Create the keystore once with
`keytool -genkeypair -keystore keystore/release.keystore -alias signox -keyalg RSA -keysize 3072 -validity 10000`
and keep it safe. A build signed with your own key cannot update a player
installed from the public release. Keep a secure backup of your key and
passwords if you distribute your own builds.

### Install and pair

For the packaged 0.2.1 candidate, run this from the directory with the APK.

```sh
adb install -r signox-player-0.2.1-release.apk
```

Alternatively, open the APK on the device and allow the installation from
that source. For another version, use its downloaded filename. For a signed
local build, run `adb install -r android/app/build/outputs/apk/release/app-release.apk`
from the repository root.

1. Open Signox and enter the address of the server, e.g. `192.168.1.10`.
   Without a scheme and port, `http://` and `8080` are used.
2. The screen shows a code of six characters, valid for ten minutes.
3. In the dashboard choose **Displays → Pair display** and enter the code.

The menu opens with **Back** on a remote control or with a long press.

### Update the app from the dashboard

1. In **Settings → App on the displays** choose an APK and select one test
   display. Only that display can download the offer.
2. Check **Display versions** and verify playback on the test screen.
   The page checks progress every ten seconds while the tab is visible.
3. Once the test display reports the exact APK, choose **Offer to all** and
   confirm. The CMS reuses the same file. Newly paired displays also get it.
   You can also choose all displays directly on upload.
4. **Stop offering** stops new downloads. It cannot undo completed installs
   or cancel an update already handed to Android. Uploading a different APK
   replaces the previous offer.

Check these conditions on each display.

- The APK is signed with the same key as the installed app, has the same
  package name and no older version. A debug build cannot replace a release
  build. A refusal appears in the messages of the display.
- Android asks on the screen before it installs, at least the first time:
  someone has to allow Signox to install apps and confirm. Until then the
  question covers the content. To allow it in advance:
  `adb shell appops set org.signox.player REQUEST_INSTALL_PACKAGES allow`.
  From Android 12 on, later updates install without a question on most devices;
  some manufacturers always ask.
- The app restarts by itself only if it [starts automatically](#start-automatically).
- A display tries each build once, also across restarts. To have a refused or
  unconfirmed build tried again, remove it in the dashboard and upload it
  again. New content is fetched before the app, so an update that fails does
  not hold it up.

### PIN for the menu

**Settings** takes a PIN of 4 to 8 digits. Displays then ask for it before
their menu opens, also without a connection. After five wrong attempts the
question is blocked for a minute. A new PIN applies as soon as the display has
heard of it, before the files of new content are downloaded. A display that is
not paired has no PIN. If
the server is lost, such a display can only be reset by deleting the data of
the app in Android's settings.

### Start automatically

Android restricts apps that open themselves. Two ways work:

- **Home app** (most reliable): menu → *Offer Signox as home app*, then press
  Home and choose Signox. The system starts it after booting and after a crash.
  Many TVs with Google TV do not allow another home app.
- **Display over other apps**: menu → *Allow start after a restart*. If the
  device lacks this screen:
  `adb shell appops set org.signox.player SYSTEM_ALERT_WINDOW allow`

Also turn off battery optimisation, screen savers and automatic standby in the
settings of the device, and keep its clock on network time: schedules follow
the clock of the display. The dashboard warns if it is wrong.

## Check a deployment

```sh
scripts/smoke-test.sh docker    # isolated Compose project on port 18080
scripts/smoke-test.sh native    # the local release binary
python3 scripts/device-test.py <serial>   # the player; deletes its content and restarts the device
```

Only run the device test on a disposable device. It uninstalls the player,
grants test permissions and reboots. Add `--upgrade-from previous.apk` to
pair the older player and deliver the upgrade through the CMS. The test stops
the server, restarts the upgraded player and samples both cached videos.
Add `--offline-upgrade` to stop the server *before* installation and install
over USB with `adb install -r` instead. Use `--offline-schedule` to cross a
real schedule boundary while offline. The test also starts a poster-first
playlist and a rotated video with the CMS stopped. It samples playback after
two forced restarts, a deliberate crash and a reboot. Android can delay or
block automatic recovery. Frame samples report their rate and can miss brief
interruptions between samples.

Use `--shots <private-directory>` to save screen captures. They can contain a
pairing code, server address or other private information. On POSIX systems
new captures are readable only by the owner. Repeated runs give new files
unique names when a previous capture already exists. On a timeout,
the test checks whether Android has a foreground “not responding” dialog.
It reports a fixed description without the window title and leaves the
dialog in place. A dialog covering the player still fails the screen check.
Resolve the device problem and repeat the same test before using the results.

On macOS, make a 4K version of the orange test image with
`swift testdata/make-media.swift poster4k.png 230,170,30 3840x2160` in a
scratch checkout. Pass `--large-image poster4k.png` to exercise the larger
decoder input. Use `--video <video.mp4> --minutes 1` on a recent Android
emulator to sample the player process while it loops that video and poster.
