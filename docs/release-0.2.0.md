# Signox 0.2.0 release candidate

Local verification on 26 December 2026 on Apple silicon. The Docker and
physical display checks remain open. No tag or public release was created.

## Install and upgrade

1. Check the files with `shasum -a 256 -c SHA256SUMS`. The source archive
   includes Docker Compose. The Darwin arm64 archive includes the native server
   and built dashboard for Apple silicon. Extract it and follow its README.
2. Before updating a CMS, [back up its database and media](installation.md).
   Restoring the backup is the rollback path if the schema changes.
3. For Android, use `signox-player-0.2.0-release.apk` (615,355 bytes,
   package `org.signox.player`, version code 2). The debug APK has a separate
   application ID. Keep the existing signing key for future updates.
4. Test on one display with an isolated CMS before offering the APK to the
   fleet. [Installation instructions](installation.md#update-the-app-from-the-dashboard)
   cover Android permissions and possible confirmation prompts.

## Verification

- 50 distinct Rust tests passed including 32 API tests. The optional encoder
  test used FFmpeg 9.0 with libx264 and converted a generated 320 × 180 AVI to
  H.264 at the same size. The internet-dependent webhook test was excluded.
- 11 frontend tests passed. The TypeScript/Vite production build, Rust
  formatting, license checks and Android release lint passed. npm audit
  reported no known vulnerabilities in the web dependency tree at test time.
- 25 Kotlin core tests and 28 Android unit tests passed. Both APK signatures
  verified. The release certificate matched the previous local 0.1.0 APK.
- All 13 native deployment checks passed, including a run from extracted
  archives. Separately, a temporary local TLS certificate verified successfully
  and the server health command passed with HTTPS enabled.
- Android TV 14 emulator, ARM64. The CMS upgraded the local 0.1.0 player to
  0.2.0 without losing the playlist. Playback continued through schedule and
  rotation changes, skipped damaged video and resumed offline after a crash
  and reboot. The player received new content after reconnection and returned
  to pairing after revocation. The test granted overlay and install permissions.
- A separate fresh installation played through a real schedule expiry with
  the CMS disconnected. The player switched from scheduled video to the
  default loop, then restarted offline.

## Resource sample

One native run of `python3 scripts/measure.py` during emulator testing.
The CMS uploaded 1 GiB at 747 MiB/s on loopback with 1.32 CPU seconds and
26.7 MiB peak sampled RSS. With 50 waiting players, RSS was 30.8 MiB and
CPU time rounded to 0.00 seconds over 15 seconds. All 50 saw a change within
6 ms. The loopback results measure local throughput only.

## Before production

Build and smoke-test both Docker variants, test the target displays for
hardware decoding, boot policy, storage and sustained playback, and verify
the actual webhook destination. The native archive has no Apple notarization.
Protect the signing key and state backups, and deploy with HTTPS.
