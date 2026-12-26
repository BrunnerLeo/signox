# Signox 0.2.1

This patch improves offline playback, restoration and display scheduling.
It uses the same database schema as 0.2.0 and accepts existing paired players.

## What changes

- The player retains its pairing code through a failed poll. A crash while
  playing a file temporarily skips that file, so the remaining clips can run.
  A storage read error pauses synchronization and preserves local media.
- The display overview uses a single request for schedule previews. Changing
  an enabled switch preserves other operators' edits to a schedule. Upload
  errors stay visible until dismissed.
- The server checks video structure with bounded parsing and can repair
  damaged stored media when the same original is uploaded again.
- Restore validates the archive and can recover an interrupted replacement.
  Rotation checks new snapshots before removing older ones.
- Release packaging builds an isolated copy of the selected commit and checks
  the signing certificate, version code and release notes.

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

## Signed Android application

| Property | Value |
| --- | --- |
| Package | `org.signox.player` |
| Version | 0.2.1, version code **4** |
| Size | 617,711 bytes |
| APK SHA-256 | `e794f326340b9ccf85852a51a570099325fb7e8755769da92a7c4a18a38ee1a0` |
| Signing certificate SHA-256 | `f44674dafd789f1ba0b9d47878821cd142ce6f306cc93979a375cb5ed2a302d2` |

Android determines whether the app can start automatically after a crash,
an update or a reboot. Watch a full loop and test recovery on the actual
display model before a fleet rollout. Emulators cannot verify physical
hardware decoding or manufacturer-specific startup policies.
