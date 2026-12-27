# Signox 0.2.1

This patch improves offline playback, restoration and display scheduling.
It uses the same database schema as 0.2.0 and accepts existing paired players.

## What changes

- The player retains its pairing code through a failed poll. A crash while
  playing a file temporarily skips that file, so the remaining clips can run.
  A display whose only clip was on screen keeps showing it after the first
  crash. A storage read error preserves local media. If a file stays
  unreadable, the player downloads a new copy and replaces it.
  Slow downloads and checksums run independently of recovery from failed
  clips. Players can retry a failed setup without restarting. Revocation
  stops playback even when storage cannot immediately save the pairing
  change. A failed server change preserves the current offline program.
  Screen readers announce connection changes and pairing codes.
- Videos wait for a usable display surface after a cold start or rotation.
  This fixes intermittent black frames observed on Android 15. When a
  surface never arrives, the player retries and can advance to another clip.
- Offline upgrades release the installer file after the running APK matches.
  The player redacts old crash messages and keeps playback errors and saved
  positions from crossing into a new pairing. A failed disconnect shows a
  storage warning and lets the operator retry from the menu.
- The display overview uses a single request for schedule previews. Changing
  an enabled switch preserves other operators' edits to a schedule.
  The dashboard warns about conflicting changes to schedules, groups,
  playlists, displays and settings. It checks file sizes before decoding or
  uploading media and announces failed uploads. Slow requests can finish
  before the next refresh. A stalled read times out after 30 seconds.
  Saving alerts preserves edits to display defaults and vice versa, even
  if the connection drops after the save. The schedule editor announces
  each validation error once.
- A busy calendar processes each boundary in order without rechecking every
  schedule at each change. The player avoids building lists of time windows.
  When a spring clock change skips an entire weekly slot, the CMS and
  offline player now identify the next valid week.
- The server checks video structure with bounded parsing and can repair
  damaged stored media when the same original is uploaded again. Browser
  previews require a valid session before reuse. Clear old browser caches on
  shared computers after upgrading from 0.2.0.
- Restore validates the archive and can recover an interrupted replacement.
  Backup retries once if content is removed during a copy. Rotation checks
  new snapshots before removing older ones. A lost or damaged preview
  picture is left out and no longer stops a backup or restore.
- The `media`, `thumbs`, `app` and `tmp` folders can be links to directories
  on a larger disk. Keep `tmp` on the same file system as the others.
- Release packaging builds an isolated copy of the selected commit and checks
  the signing certificate, version code and release notes. The native
  deployment test runs against the unpacked CMS and dashboard.

## Upgrade

1. Back up the current CMS using `scripts/backup.sh` and check the snapshot
   with `docker compose exec -T cms /signox-server verify-backup /backups/NAME`.
2. Build the new checkout with `docker compose up -d --build`. Keep the existing
   data volume. Test the dashboard and one paired display.
3. For the official player, check the package and SHA-256 below. Test the APK
   on one display using the pilot option, then promote the offer after checking
   playback. Privately signed installations need their original signing key.
4. Displays with a manually confirmed certificate require that exact, valid
   leaf certificate. Reconnect and verify the new fingerprint after renewal.
   The display names an expired certificate or a wrong clock as the reason.

## Signed Android application

| Property | Value |
| --- | --- |
| Package | `org.signox.player` |
| Version | 0.2.1, version code **4** |
| Size | 621,767 bytes |
| APK SHA-256 | `847ff033040f76cdb030da1f8f3ea4193cf2a5d96340ed7841d94c242f1fd4a2` |
| Signing certificate SHA-256 | `f44674dafd789f1ba0b9d47878821cd142ce6f306cc93979a375cb5ed2a302d2` |

Android determines whether the app can start automatically after a crash,
an update or a reboot. Watch a full loop and test recovery on the actual
display model before a fleet rollout. Emulators cannot verify physical
hardware decoding or manufacturer-specific startup policies.
