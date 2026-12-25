# Benchmark report

State of 25 December 2026, version 0.1.0. This report separates what was run
from what was not. It contains no self-assessment or score.

**The most important gap:** the Android app was built and tested on the JVM,
but never ran on an Android device or emulator, and the container was never
built. Neither Docker, an emulator nor a device was available on the machine.

## Completed functionality

"Tested" means covered by the executed tests below; "browser" means checked by
hand in a browser against the real server.

| Area | Functionality | Evidence |
| --- | --- | --- |
| CMS | Administrator login, first setup with a code, password change | Tested, browser |
| CMS | Upload of videos (MP4, MOV, WebM) and images (JPEG, PNG, WebP), media library | Tested, browser |
| CMS | Playlists with order, image duration and fit | Tested, browser |
| CMS | Pairing, revoking, status and events of displays | Tested, browser |
| CMS | Default playlists, one-time and weekly schedules, priorities, time zone per display, timeline | Tested, browser |
| CMS | Responsive dashboard (desktop and 375 px) | Browser |
| CMS | Backup while running, restore, health check, built-in TLS | Tested, smoke test |
| Player | Pairing, synchronisation, resumed downloads, verification, switch only when complete | Tested against the real CMS |
| Player | Offline schedules, reconnecting, restart from stored content | Tested against the real CMS |
| Player | HTTPS with a confirmed certificate fingerprint | Tested on the JVM |
| Player | Setup, messages, menu, images, rotation of the stage, skipping undecodable videos | Tested with Robolectric |
| Player | Video through ExoPlayer, hardware decoding, start after boot, home app mode | Written and built; **video never seen on a screen** |
| Deployment | Dockerfile, Compose files, backup script | Written; **container never run** |

## Incomplete functionality

- One administrator role; no user management in the dashboard, no second
  factor, no audit log.
- No transcoding. Videos must suit the display; the player skips and reports
  those it cannot decode.
- No groups of displays, no split screens, no synchronised playback across
  displays.
- No PIN for the menu of the player.
- No updates of the app through the CMS.
- Text only in English.

## Time spent

Start: 18:24:49 CET on 25 December 2026. The time of the last commit
(`git log -1 --format=%cd`) marks the end.

## Number of commits

16 at the time of this report, including the one that adds it. Check with
`git rev-list --count HEAD`. Nothing was pushed. No Git identity was configured
on the machine, so the commits use the neutral `Signox Developer`, set only in
this repository.

## Executed tests and results

| Test | Result |
| --- | --- |
| `cargo test --workspace` | 37 passed: 5 scheduling, 7 server units, 25 API and integration |
| `npm test` | 7 passed |
| `:core:test` (JVM) | 21 passed, with the real CMS as counterpart |
| `:app:testDebugUnitTest` (Robolectric, Android 9 and 14) | 18 passed: 9 tests on 2 versions |
| `:app:lintRelease`, warnings as errors | No findings |
| `scripts/smoke-test.sh native` | 13 of 13 checks passed |
| `scripts/check.sh` in a fresh clone | Rust, web and Android passed; the release APK was also built there, unsigned as intended without the key |
| Built-in TLS: HTTPS request, HSTS, `__Host-` cookie, health check, stop | Worked, by hand with `curl` |
| `scripts/backup.sh`: keeping the newest backups | Worked with a stand-in for the `docker` command |
| `npm audit` | 0 vulnerabilities |

Both schedulers (Rust and Kotlin) pass the same 624 cases, including daylight
saving changes and overlaps. 600 of them come from the Rust implementation, so
they prove agreement; the 24 written by hand prove the expected behaviour.

Reliability cases from the task:

| Case | Test |
| --- | --- |
| Network interruption | `InterruptionTest`: network loss and return |
| Server restart | `AcceptanceTest`, `data_survives_a_restart_and_only_one_server_may_run`, smoke test |
| Corrupted media | `InterruptionTest`: damaged files are replaced; `StoresTest`; upload checks |
| Interrupted download | `InterruptionTest`: old content plays until the new is verified; smoke test |
| Crash of the player | `InterruptionTest`: crash during a download |
| Invalid schedules | `invalid_schedules_are_rejected_with_the_field` |
| Overlapping schedules | Shared cases, `timeline_shows_overlaps_by_priority_in_the_display_timezone` |
| Storage limits | `LimitsTest`, `StoresTest`, `uploads_respect_the_storage_reserve` |

The crash is simulated inside the test process. The Android restart after a
crash was not run.

## Tests that were not executed

- Playback on an Android device or emulator, including hardware decoding, loops
  without gaps, start after boot, remote control and TLS on Android.
- The release APK as a running app. It is reduced by R8, which can cause faults
  that debug builds do not have.
- `docker build`, `docker compose up`, `scripts/smoke-test.sh docker`, and
  `scripts/backup.sh` with real Docker.
- Any run on Linux. All results are from macOS on arm64.
- `cargo clippy` (not installed), fuzzing, browsers other than the one built
  into the development tool, screen readers, operation over days.

## Build results

| Build | Result |
| --- | --- |
| Server, release | Succeeded, 6,821,968 bytes |
| Dashboard with type check | Succeeded, 54.6 KB JavaScript (18.4 KB gzip) |
| Android debug APK | Succeeded |
| Android release APK | Succeeded, signature scheme v2 verified with `apksigner` |
| Container image | **Not built** |

## Known bugs

No reproducible bug is open. Known risks:

- The untested parts above. Tests on the JVM found two severe faults in
  playback shortly before the end: images failed because ExoPlayer delivers
  them on another thread, and videos without a decoder left the screen black.
  Both are fixed and tested. More faults of this kind may appear on a device.
- Android may block the start after boot until "display over other apps" is
  allowed or the app is the home app. The menu offers both.

## Measured RAM and CPU

Details, conditions and method: [docs/performance.md](docs/performance.md). The
machine was busy with system tasks during the measurement.

| CMS (macOS, Apple M2) | Value |
| --- | --- |
| Memory after a restart | 6.1 MB |
| Memory after the first start | 25.2 MB |
| Peak memory, 5 parallel downloads of 1 GB | 28.5 MB |
| 50 waiting displays | 30.0 MB, at most 0.01 s processor time in 15 s |
| Upload of 1 GB | about 1.3 s processor time |

Memory and processor use of the **player were not measured**.

## APK size

| APK | Bytes |
| --- | --- |
| Release | 608,078 (0.6 MB) |
| Debug | 3,873,015 (3.9 MB) |

Both are in `dist/` on the build machine, which is not part of the repository.
To build them: `cd android && ./gradlew :app:assembleDebug :app:assembleRelease`.

## Deployment instructions

```sh
cp .env.example .env
docker compose up -d --build
docker compose logs cms        # shows the setup code
```

Then open `http://<server>:8080`. HTTPS, backups, operation without Docker and
the player: [docs/installation.md](docs/installation.md).

## Security findings

No independent audit took place. Protections and all limitations:
[docs/security.md](docs/security.md).

- Fixed: the development tool `@preact/preset-vite` depended on packages with
  published vulnerabilities, up to severity high. It was removed; it never was
  part of the delivered dashboard.
- Open by design: HTTP is allowed and transfers passwords, credentials and media
  readable. Use HTTPS outside a trusted network.
- Open by design: whoever can use the display's remote control can open the menu
  of the player.
- Rust dependencies were not checked against an advisory database, as
  `cargo audit` was not installed.
- The release key was created on the build machine and is ignored by Git
  (`android/keystore`). Keep a copy: updates need the same key.

## Remaining production requirements

1. Test on the actual display models: video formats, loops, start after boot,
   power loss, several days of operation. Measure memory and processor use.
2. Build and test the container on the target Linux system with
   `scripts/smoke-test.sh docker`.
3. Set up HTTPS with a certificate and plan its renewal.
4. Schedule `scripts/backup.sh`, copy backups to another machine and practise a
   restore.
5. Store the release key safely.
6. Watch the health check and the state of the displays; the CMS sends no
   notifications.
7. Run `cargo audit`, `cargo clippy` and `npm audit` regularly, ideally in CI.
