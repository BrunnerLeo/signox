# Changelog

This project follows [Semantic Versioning](https://semver.org). The device API
stays compatible with players that are already installed.

## 0.1.0 – unreleased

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
