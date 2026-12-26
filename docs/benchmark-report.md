# Benchmark report

This is the historical 0.1.0 report. See the [0.2.0 release checks](../BENCHMARK_REPORT.md)
for the current Docker, Android and performance results.

State of 26 December 2026, version 0.1.0. This report separates what was run
from what was not. It contains no self-assessment or score.

**The most important gaps:** the Android app ran only in an emulator, never on a
real device, and the container was never built, as Docker was not available.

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
| Player | Setup, messages, menu, images, rotation of the stage, skipping undecodable videos | Tested with Robolectric and in the emulator |
| Player | Video loops, start after boot and after a crash, control by remote | Tested in the emulator |
| Player | Decoding in the hardware of a display, home app mode | Written; **not tested** |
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

First part: 18:24:49 to 19:33:33 CET on 25 December 2026. The test in the
emulator followed on 26 December from about 02:10, including two attempts to
download it; the last commit (`git log -1 --format=%cd`) marks the end.

## Number of commits

19 when this report was first written. Later commits prepared the publication and
redesigned the dashboard; `git rev-list --count HEAD` gives the current number.
Nothing was pushed. The commits first used a neutral identity; the author was
set to the owner of the project before publication.

## Executed tests and results

| Test | Result |
| --- | --- |
| `cargo test --workspace` | 47 passed: 5 scheduling, 11 server units, 31 API and integration; 1 test that needs the internet runs on request and passed |
| `npm test` | 11 passed |
| `:core:test` (JVM) | 23 passed, with the real CMS as counterpart |
| `:app:testDebugUnitTest` (Robolectric, Android 9 and 14) | 26 passed: 13 tests on 2 versions |
| `:app:lintRelease`, warnings as errors | No findings |
| `scripts/device-test.py` with the release APK, Android TV 14 emulator | All checks passed, see below |
| The same with `--update-apk`: the display installs a newer build from the CMS | Passed in 2 of 3 runs on 26 December, see [Added later](#added-later) |
| `scripts/smoke-test.sh native` | 13 of 13 checks passed |
| `scripts/check.sh` in a fresh clone (25 December, before the last player fixes) | Rust, web and Android passed; the release APK was also built there, unsigned as intended without the key |
| Built-in TLS: HTTPS request, HSTS, `__Host-` cookie, health check, stop | Worked, by hand with `curl` |
| `scripts/backup.sh`: keeping the newest backups | Worked with a stand-in for the `docker` command |
| `npm audit` | 0 vulnerabilities |

The device test reads the real pixels of the screen. It covers setup, pairing,
order of videos and images, no black picture among 78 samples (about two per
second, so a shorter flash could be missed), schedules, rotation, a damaged
video, the menu, playback without the CMS, restart of the app, crash, restart of
the device without the CMS, later changes, and revocation. "Display over other
apps" was allowed as the installation guide describes.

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

`InterruptionTest` simulates its crash inside the test process. The restart by
Android after a crash was tested in the emulator.

### Added later

Groups, alerts, the menu PIN, app updates and video conversion were added on
26 December 2026, after the benchmark. What was run for them:

- The automated tests in the table above cover all five.
- `scripts/device-test.py --update-apk` on a fresh Android TV 14 emulator: a
  release build with version code 1 was installed and paired, a build with
  version code 2 was uploaded to the CMS, and the display installed it and
  played again. This passed in the second and third of three runs. In the
  first run the script did not yet allow Signox to install apps, so Android
  showed its settings instead; the script now does what a person does once on
  the screen. Android 14 asked “Update?” in every run, because each run starts
  with a newly installed app.
- In the first of those runs, the check “playback continues without the CMS”
  saw only one of the two videos for 12 seconds. It passed in the two runs
  after it and in all earlier ones. The cause is not known.
- The menu PIN was tried on the same emulator: no question without a PIN, the
  question with one, a wrong PIN refused, the right one accepted, and the
  question still asked after the CMS was stopped.
- The webhook client delivered to a local receiver in the tests and verified a
  real certificate in the test that needs the internet.

The 0.1.0 tests used a stand-in for ffmpeg. The [0.2.0 release checks](../BENCHMARK_REPORT.md)
include a conversion with the actual encoder. A real chat service, the
`with-ffmpeg` image and updates on physical televisions remain untested.

## Tests that were not executed

- Anything on a real Android device, above all hardware decoding, dropped
  frames, sound and videos with a normal bit rate.
- Android versions other than 14 as a running system, and phones or tablets.
- Home app mode, and TLS on Android (tested on the JVM only).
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

- The untested parts above. Tests of the player found four faults that are now
  fixed and covered by tests: images failed because ExoPlayer delivers them on
  another thread; videos without a decoder left the screen black; on TVs the
  keyboard stayed open over the pairing code and the content; crash reports were
  lost if the device restarted before the CMS was back. Real devices may show
  more.
- If the app crashes within a minute of starting, its return took 54 seconds in
  the emulator. The delay is intended, to avoid a fast loop of crashes. Later
  crashes took 5 seconds.
- Android may block the start after boot until "display over other apps" is
  allowed or the app is the home app. The menu offers both.

## Measured RAM and CPU

Details, conditions and method: [docs/performance.md](performance.md). The
machine was busy with system tasks during the measurement.

| CMS (macOS, Apple M2) | Value |
| --- | --- |
| Memory after a restart | 6.1 MB |
| Memory after the first start | 25.2 MB |
| Peak memory, 5 parallel downloads of 1 GB | 28.5 MB |
| 50 waiting displays | 30.0 MB, at most 0.01 s processor time in 15 s |
| Upload of 1 GB | about 1.3 s processor time |

| Player (emulator, Android TV 14) | Value |
| --- | --- |
| Highest memory in 5 minutes | 27 MB PSS, 148 MB RSS |
| Processor | 6.6 % of one core |

The values of the player do not represent real displays: the emulator decodes
video on the Mac, and the test videos have a very low bit rate.

## APK size

| APK | Bytes |
| --- | --- |
| Release | 615,415 (0.6 MB) |
| Debug | 3,955,089 (3.9 MB) |

Both are in `dist/` on the build machine, which is not part of the repository.
To build them: `cd android && ./gradlew :app:assembleDebug :app:assembleRelease`.

## Deployment instructions

```sh
cp .env.example .env
docker compose up -d --build
docker compose logs cms        # shows the setup code
```

Then open `http://<server>:8080`. HTTPS, backups, operation without Docker and
the player: [docs/installation.md](installation.md).

## Security findings

No independent audit took place. Protections and all limitations:
[docs/security.md](security.md).

- Fixed: the development tool `@preact/preset-vite` depended on packages with
  published vulnerabilities, up to severity high. It was removed; it never was
  part of the delivered dashboard.
- Open by design: HTTP is allowed and transfers passwords, credentials and media
  readable. Use HTTPS outside a trusted network.
- Open by design: whoever can use the display's remote control can open the menu
  of the player.
- The Rust and Android dependencies were checked once against the OSV
  database on 26 December 2026. One finding in Guava, not reachable in the
  app, was closed by an update. Nothing repeats this check automatically until
  Dependabot alerts are switched on in the published repository.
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
7. Switch on Dependabot alerts, and run `cargo clippy` regularly.
