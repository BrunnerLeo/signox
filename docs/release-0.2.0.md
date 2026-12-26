# Signox 0.2.0

[Download the signed player for Android 8 and newer](https://github.com/BrunnerLeo/signox/releases/download/v0.2.0/signox-player-0.2.0-release.apk)
· [Checksums](https://github.com/BrunnerLeo/signox/releases/download/v0.2.0/SHA256SUMS)
· [Installation guide](https://github.com/BrunnerLeo/signox/blob/v0.2.0/docs/installation.md)

Signox runs a digital signage CMS on your own server. Android displays
download their playlists and schedules so they can keep playing offline.

## What's new

- **Test an update on one display.** Choose a pilot in **Settings → App on
  the displays**. Check its installed version and playback, then select
  **Offer to all**. The CMS distributes the same file to the remaining displays.
- **Give each operator a login.** Add and remove administrators, sign out
  other sessions and see who changed what in Recent activity. All
  administrators have full access.
- **Find unused media.** Search filenames and playlists, filter by media type
  or usage, sort by size and retry individual uploads.
- **Recover from interruptions.** A pending pairing survives an app restart.
  The player checks reused files before changing playlists and keeps the
  previous content active until the replacement is ready.
- **Check backups before restoring.** Verify the database, media and player
  APK with `verify-backup`. Retain a chosen number of dated snapshots and
  load the first administrator password from an optional Compose secret.
- **Run on smaller screens.** The dashboard keeps navigation visible at
  320 px and lists the displays in a group when editing a schedule.

## Install or upgrade

1. **Back up the CMS first.** On an existing Compose installation run
   `scripts/backup.sh`, keep a copy off the host and verify the snapshot.
   The server upgrades SQLite to schema 4 at startup. Rolling back requires
   the matching earlier backup and server version.
2. Use the source from **v0.2.0** and run `docker compose up -d --build`.
   On a new installation read the setup code with `docker compose logs cms`.
   Follow the [deployment guide](https://github.com/BrunnerLeo/signox/blob/v0.2.0/docs/installation.md)
   for backup permissions, HTTPS and optional video conversion.
3. Download all three attached files into one directory. Run
   `sha256sum -c SHA256SUMS` on Linux or `shasum -a 256 -c SHA256SUMS` on macOS.
   Install with `adb install -r signox-player-0.2.0-release.apk`, open the
   file on the device, or offer it from the dashboard.
4. For a new display, enter the CMS address on Android, then enter the code
   shown on screen under **Displays → Pair display**. Assign a default playlist.

## Signed Android application

| Property | Value |
| --- | --- |
| Package | `org.signox.player` |
| Version | 0.2.0, version code **3** |
| Size | 616,215 bytes |
| APK SHA-256 | `6c643198a35142f984a7c20b8a9b6461f6e18507b096a536f568c8789e5b3b4c` |
| Signing certificate SHA-256 | `f44674dafd789f1ba0b9d47878821cd142ce6f306cc93979a375cb5ed2a302d2` |

This APK updates builds 1 and 2 signed with the same key. If you distribute
your own builds, keep using your existing signing key. Android can require
approval on the display before installing or starting automatically.

## Verification and limits

A fresh installation and upgrades from both earlier builds passed on the
Android TV 14 emulator. Checks covered looping video and images, a schedule
expiring offline, interrupted playback, reboot, reconnection and revocation.
Linux CI exercised both Docker images. Test your own hardware decoder, startup
policy and sustained playback on a pilot display before deploying widely.

[Verification report](https://github.com/BrunnerLeo/signox/blob/v0.2.0/BENCHMARK_REPORT.md)
· [Security limitations](https://github.com/BrunnerLeo/signox/blob/v0.2.0/docs/security.md)
· [Changelog](https://github.com/BrunnerLeo/signox/blob/v0.2.0/CHANGELOG.md)
