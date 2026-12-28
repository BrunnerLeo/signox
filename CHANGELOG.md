# Changelog

This project follows [Semantic Versioning](https://semver.org). The device API
stays compatible with players that are already installed.

## Unreleased

- Show displays as a wall of large pictures with their state and their next
  24 hours. Displays with a problem come first. The timeline stays available
  as a second view.
- Follow the dark mode of the system. Show playlists as cards with their
  pictures.
- Make previews of new uploads sharper. Files that are already in the library
  keep their preview until they are uploaded again.
- Keep long error messages, upright displays and the dates of a schedule
  inside the page on phones.

## [0.2.1](docs/release-0.2.1.md) – 2026-12-27

- Protect cached playback across failed reads, interrupted upgrades and fatal
  clips. Retain the pairing code through temporary network failures.
- Wait for a usable video surface at startup and preserve the playback
  position when rotating the display. Retry when a surface never arrives.
- Keep saved positions and crash reports with their original pairing.
  Remove exception messages from crash reports and let operators retry
  a disconnect if the device cannot update its stored credentials.
- Validate media structure and archives, recover interrupted restores and
  limit backup rotation to verified snapshots.
- Batch the wall's schedule previews, preserve concurrent schedule edits,
  and keep actionable dashboard errors visible.
- Find the next weekly slot when a clock change removes an entire window.
  Keep settings drafts while another form saves and let slow polls finish.
- Recheck browser access to cached media and reject damaged file metadata.
  Prevent stale edits to playlists, groups, displays and settings.
- Leave a lost preview picture out of a backup instead of failing. Accept
  linked media folders. Replace a cached file that stays unreadable.
- Keep the only clip of a display on screen after a first crash. Name a wrong
  clock or an expired certificate when a confirmed server is refused.
- Verify compatibility with original players, migrations and schedule
  transitions. Rebuild and check signed packages against release metadata.

## [0.2.0](docs/release-0.2.0.md) – 2026-12-26

### Added

- Pilot a player update on one display and promote the installed build to
  the rest of the fleet. Track installed versions and stop pending offers.
- Manage individual administrators, sign out other sessions and review the
  latest 500 activity entries.
- Search media by filename or playlist, filter by type and usage, sort by
  size or name, and retry failed uploads.
- Verify backups before restore, rotate dated backups as the container user,
  and optionally load the initial password from a Compose secret.
- Exercise the built dashboard in Chrome, both Docker images, HTTPS, IPv6
  and Android upgrades with offline schedule changes in the test suite.

### Fixed

- The signed player uses version code 3 to update both earlier signed builds.
  Pairing survives a restart. The player checks cached files before activating
  new content and clears local state when the CMS confirms revocation.
- New content takes precedence over app updates. A menu PIN change applies
  immediately. Older clients saving settings preserve the PIN and alerts.
- Reject malformed APK archives, recheck access during long operations and
  invalidate stale app offers. The CMS wakes waiting players on media renames.
- Limit video conversion to recognised containers, bound disk usage and
  avoid enlarging low-resolution videos.
- Keep the dashboard navigation visible on a 320-pixel screen and show
  the displays covered by each group when editing a schedule.

Back up the CMS before upgrading. The server migrates SQLite to schema 4.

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
