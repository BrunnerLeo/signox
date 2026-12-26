# Changelog

This project follows [Semantic Versioning](https://semver.org). The device API
stays compatible with players that are already installed.

## 0.2.0 – release candidate

- Android version code 2 supports upgrades from locally signed builds with
  version code 1. Keep the original signing key and back up the CMS before
  upgrading.
- Preserve the player PIN and alert settings when older clients save settings.
- Fetch content before app updates and apply menu PIN changes immediately.
- Only convert recognised video containers and avoid enlarging videos.
- Add a device test for upgrades and offline schedule changes and a packaging
  command for signed APKs, the native CMS, source and checksums.

## 0.1.0 – development builds

First version.

- CMS in one process: dashboard, media library, playlists, schedules with
  priorities and time zones, pairing and monitoring of displays, backup and
  restore, optional TLS
- Android player for Android 8 and newer: offline playback and scheduling,
  resumed and verified downloads, automatic start, portrait and landscape
- Container image definition and Compose files
- Groups of displays as targets of schedules
- Alerts through a webhook when a display goes offline and when it returns
- Optional PIN for the menu of the players
- Updates of the player app through the dashboard
- Optional conversion of unsupported videos with ffmpeg

Not yet tested on real displays; see [the report](docs/benchmark-report.md).
