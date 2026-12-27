# Signox verification report

## 0.2.1 candidate

**Build 4 · Signed locally · [Candidate notes and SHA-256](docs/release-0.2.1.md)**

The latest published release remains [0.2.0](https://github.com/BrunnerLeo/signox/releases/tag/v0.2.0).
The candidate uses the same signing certificate and database schema.
The primary review and verification ran from 11:56 to 18:18 UTC on
26 December 2026. The additional Android 15 playback run finished at
19:42 UTC. Elapsed time includes parallel jobs and waits for the test
machine. The primary report covered 133 commits. This update brings the
repository to 136 commits, 67 in this review cycle. Use
`git rev-list --count HEAD` at this revision.

The figures below describe the candidate of 26 December. Five later fixes
changed the player and the CMS. See the
[follow-up](docs/review-0.2.1.md#follow-up-on-27-december) for their tests.

### What changed

Signox runs as one Rust service with SQLite and a TypeScript dashboard.
The Kotlin player uses Media3 and keeps a local schedule and verified cache.
The patch addresses restore interruptions, damaged or missing files,
concurrent edits, polling and accessibility. Scheduling covers skipped
weekly windows at clock changes. The player keeps working content on
failed downloads and failed server changes, handles interrupted updates,
and waits for the video surface before preparing playback.

The [engineering review](docs/review-0.2.1.md) connects findings to tests.
It includes the earlier Android 15 black frames, a controlled comparison
and a separate run where Android System UI obscured the screen. The
[architecture](docs/architecture.md) and [API](docs/api.md) describe the
current design and compatibility rules.

### Automated results and builds

- Rust passed 89 tests in the default suite and the optional FFmpeg case
  in a separate run. Rust and Kotlin share 627 schedule cases.
- The production dashboard built and passed 22 unit tests and six Chromium
  scenarios. An accessibility scan found no violations in 12 views.
- Gradle passed 46 JVM tests, 98 Robolectric cases and release lint.
  The packaged debug APK measured 3,929,393 bytes. The release APK measured
  620,343 bytes. The isolated package build reproduced its SHA-256.
- The native deployment test passed all 15 checks. [Linux CI](https://github.com/BrunnerLeo/signox/actions/runs/51967396040)
  passed the native and Docker tests, including host-mounted backups, restore
  and conversion with FFmpeg. Both jobs had zero annotations.
- [Two CMS runs](docs/performance.md#021-candidate) measured 1.02 and
  1.03 seconds of server CPU time for 1 GiB uploads. Peak sampled upload
  RSS was 27.1 and 27.0 MiB. Measurements used loopback on an Apple M2.

### Signed APK on Android

**All 280 checks passed in the five completed runs below.** Each player
reported the expected SHA-256 for build 4. The four host-graphics runs
covered 225 checks and 1,137 screen samples. The software-graphics run
added 55 checks and 394 samples. None of the 1,531 samples in 60 playback
intervals showed black output. Capture rates varied from 0.93 to 6.39
samples per second. Sampling can miss brief interruptions.

| Emulator and log | Checks passed | Black samples / total | After crash | After boot | After reconnect |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Phone, Android 8 (API 26)](docs/verification/0.2.1/android-26-phone.txt) | 52 | 0 / 502 | 39.5 s | 4.2 s | 9.8 s |
| [TV, Android 14 (API 34)](docs/verification/0.2.1/android-34-tv.txt) | 59 | 0 / 219 | 55.0 s | 13.4 s | 4.7 s |
| [Phone, Android 15 (API 35)](docs/verification/0.2.1/android-35-phone.txt) | 55 | 0 / 235 | 54.9 s | 21.7 s | 6.8 s |
| [TV, Android 16 (API 36)](docs/verification/0.2.1/android-36-tv.txt) | 59 | 0 / 181 | 56.1 s | 26.2 s | 5.6 s |
| [Phone, Android 15 (API 35), software graphics](docs/verification/0.2.1/android-35-software.txt) | 55 | 0 / 394 | 54.1 s | 6.6 s | 8.2 s |

The three time columns are elapsed times to visible playback after the
process stopped, after Android declared itself ready and after the CMS
changed the playlist following reconnection. These are individual runs.
New launches may take longer or require user action.

Each test paired version 0.2.0 with a private release CMS and assigned two
videos. The phones upgraded with the CMS offline. The TV tests installed
the pilot offer from the CMS and promoted the same APK. They then stopped
the CMS before restarting the app to verify that both cached videos
survived. The test pre-granted display and installation permissions as
needed and accepted any installer prompt on the test device.

Tests covered a cold start with a poster first, rotation, a damaged clip,
a real schedule ending offline, two forced restarts, a deliberate crash and
an offline reboot. Each display received a new playlist after reconnection,
reported one deliberate crash and returned to pairing after revocation.

[One-minute player measurements](docs/performance.md#player-measurements)
recorded 48–52 MiB peak PSS, 173–186 MiB peak RSS and 10.1–11.4% of one
emulated core on Android 14 through 16 with host graphics. The separate
software-graphics run recorded 49 MiB peak PSS, 181 MiB peak RSS and 7.3%
of one emulated core. These figures cover the app process only.
The [failed runs and investigation](docs/review-0.2.1.md#playback-investigations)
are recorded separately. One Android 15 run on this APK had four screen
checks obscured by a System UI dialog. A repeat on the same APK passed with
the original timeouts.

An earlier [software graphics startup](docs/verification/0.2.1/android-35-software-startup.txt)
showed the same system dialog over the Android launcher. It contributed no
playback measurements. A fresh emulator completed the last row of the table
after a host restart. The signed APK and test timeouts stayed the same.

### Deployment

1. Follow the [installation guide](docs/installation.md) for a new server. For an
   upgrade, make and verify a backup using the current release and retain the
   matching restore tools. Keep the existing data volume.
2. Run `docker compose up -d --build` from the reviewed checkout. Check
   container health, sign in, and verify a paired display and its schedule.
   Configure HTTPS before exposing credentials or media on an untrusted
   network.
3. Check the [APK identity and digest](docs/release-0.2.1.md#signed-android-application).
   Use the pilot offer on one display, watch full loops online and offline
   and test a reboot before promoting. Withdrawing an offer does not undo
   an installation already accepted by Android.
4. To roll back the CMS, stop it and restore the pre-upgrade backup with the
   matching earlier version. Keep backups, the signing key, alert credentials
   and any local configuration files private.

### Known limits and remaining checks

- No physical phone or TV was tested. Validate decoder support, startup
  policies, installer confirmation, extended playback, heat, power loss and
  unattended recovery on the intended hardware. Android can delay or block
  background launches. A crash can interrupt playback for about a minute.
- Linux arm64 containers, a live external alert destination, multi-day
  operation, and load at production fleet scale remain unverified. Local
  HTTPS and webhook tests used controlled endpoints.
- All administrators have full rights. Signox accepts any nonempty
  password and has no second factor. Use long unique passwords, limit
  administrator access and protect host logs and snapshots.
  The recent activity list holds 500 entries and provides no tamper protection.
  Restrict webhook destinations and trusted proxies. Enable server-side
  conversion only when needed.
- Clear browser caches on shared workstations when upgrading from 0.2.0.
  Old cached responses can survive until their original expiry. The new
  headers apply when clients retrieve updated responses.
- These tests cover the workflows and failure cases described here. They
  do not certify every codec, device, network or time-zone database version.
  Review [security limitations](docs/security.md) and [architecture](docs/architecture.md)
  before deployment.

---

## 0.2.0 published release

**26 December 2026** · [Release](https://github.com/BrunnerLeo/signox/releases/tag/v0.2.0)
· [Reproduction commands](AGENTS.md) · [Earlier 0.1.0 report](docs/benchmark-report.md)

The release history contains **58 commits** through the release documentation.
Count them with `git rev-list --count v0.2.0`. The 0.2.0 review and local
verification window lasted roughly 50 minutes, starting at 10:05 UTC on
26 December. It excludes the original development work, the final CI wait
and publication. Concurrent jobs make it unsuitable as a measure of labour.

### What works

- The Rust CMS serves the TypeScript dashboard, media and APIs from one
  process. SQLite stores accounts, revocable credentials, playlist order,
  display settings, schedules and recent activity. Media files are streamed
  and addressed by their SHA-256.
- Administrators can upload video and images, retry individual failures,
  search by file or playlist, find unused media and build playlists. They
  can pair displays, set defaults, group displays, monitor playback and
  schedule one-time or weekly content with priorities and local time zones.
- Operators can share responsibility using separate administrator accounts,
  revoke sessions, review recent changes and configure offline alerts,
  a player menu PIN and staged APK updates.
- The Kotlin and Media3 player supports Android TV and standard Android.
  Its local schedule and verified cache remain usable during outages. It
  resumes downloads, handles failed clips and activates a pending manifest
  only after verification. [Architecture and decisions](docs/architecture.md)
  describe the player and the shared Rust/Kotlin schedule cases.
- Compose provides persistent storage, health checks, optional TLS, a
  first-password file and an optional FFmpeg image. The CMS can rotate and
  verify backups and restore a validated snapshot while stopped.

### Review findings and fixes

| Finding | Change and regression coverage |
| --- | --- |
| A slow operation could finish with credentials that had been revoked | Recheck credentials at the write boundary. Tests sign out during upload, revoke a player during status reporting and reset a password during login. |
| An invalid update could displace an existing APK | Check ZIP structure, preserve the last valid file and restrict pilot downloads. Test malformed archives, a second device, stale offers and promotion of the exact installed hash. |
| Lost pairing responses and cached damage could interrupt unattended playback | Persist pending approvals and check reused media. JVM tests cover restart, interrupted downloads, corrupt files and insufficient storage. |
| An incomplete restore could affect unrelated files | Verify integrity, references, hashes and supported schema before replacement. Tests include damaged snapshots, unrelated directories, rotation and schema migration. |
| Conversion could exceed the upload or disk budget | Limit encoding, check free space and bound the output. Exercise a real AVI input as well as over-limit cases. |
| Small screens could clip navigation and one bad upload response could stall the queue | Check navigation at four widths in Chrome and test failed or malformed responses and retry. |
| Container smoke tests could leave root-owned files | Use per-run named volumes and a unique project. Run both image variants on Linux. |
| The health command failed with an IPv6-only listener | Probe the configured address and test HTTPS, the health port and a port conflict. |
| Parallel benchmark workers could fail without failing the run | Collect every result. An injected disconnect now aborts measurement before reporting throughput. |
| The rate-limit test intermittently received 401 after the 12-second refill interval | Exercise six simultaneous logins and check exactly one 429 response. The production rate limit is unchanged. |

### Executed tests

| Check | Result |
| --- | --- |
| `cargo test --locked --workspace` | 63 passed, 0 failed, 2 optional cases skipped. Includes 5 scheduling tests, 17 server unit tests and 41 API tests. |
| Real FFmpeg test, run separately | 1 additional pass with FFmpeg 9.0 and libx264. **64 distinct Rust passes** in total. The external HTTPS webhook test remained skipped. |
| Scheduling | Both implementations passed the same 624 cases covering weekly rules, boundaries, time zones and daylight saving changes. API tests covered invalid input and overlapping priorities. |
| Web | 15 Vitest passes. TypeScript, Vite and the Chrome workflow passed. Browser checks included upload, search, administrator actions and navigation at 320, 375, 768 and 1280 px. Pilot status in the interactive two-display browser check was simulated through the API. |
| Player | 27 Kotlin/JVM tests and 28 Robolectric tests passed. The JVM suite starts a real CMS for network and offline scenarios. Android release lint passed. |
| Native deployment | [15 smoke checks and transport probes](docs/verification/0.2.0/native-deployment.txt) passed. Coverage includes resumable downloads, a real restart, backup rotation, verification, destructive-change recovery, IPv6 and TLS. |
| Linux deployment | [GitHub Actions](https://github.com/BrunnerLeo/signox/actions/runs/51937022568) exercised the minimal and FFmpeg builds. Docker was unavailable on the macOS host. |
| Other checks | Rust formatting and Clippy with warnings denied, generated license texts, injected benchmark failure and package checks passed. npm audit reported zero known web dependency vulnerabilities at test time. |

#### Playback on Android TV 14

A dedicated ARM64 emulator ran against disposable CMS instances. The device
test checks screen pixels, API status and version codes. Its three runs
share cases. The counts below are checks per run, not distinct unit tests.

| Scenario | Passed | Evidence |
| --- | ---: | --- |
| Fresh installation of build 3 | 35 | [Output](docs/verification/0.2.0/android-fresh.txt) |
| CMS pilot upgrade from 0.1.0, build 1 | 41 | [Output](docs/verification/0.2.0/android-upgrade-code-1.txt) |
| CMS pilot upgrade from the earlier 0.2.0 build 2, including resource sampling | 43 | [Output](docs/verification/0.2.0/android-upgrade-code-2.txt) |

The test paired a display, uploaded two videos, assigned a playlist and saw
the clips repeat. It added an image, changed schedules, rotated playback and
verified that a damaged video was skipped and reported. With the CMS stopped
the schedule expired and the default loop resumed. The player recovered
from a forced crash and reboot while offline, then received new content on
reconnection. Revocation returned the app to pairing. The upgrade tests
retained the playlist and promoted the installed pilot file. The emulator
had installation and overlay permissions granted for the test.

To repeat on a dedicated test device, build the release server and web app,
connect the device and use the following command. **The script removes the
installed player and its data and reboots the device.** For an upgrade run,
append `--upgrade-from /path/to/older-signed.apk`.

```sh
python3 scripts/device-test.py SERIAL --apk signox-player-0.2.0-release.apk --offline-schedule
```

### Builds and resource use

| Artifact | Result |
| --- | --- |
| CMS | Native macOS arm64 release built, 7,767,712 bytes. Linux images built in CI. |
| Dashboard | Production build passed. Vite estimated 24.47 kB of gzipped JavaScript and 6.56 kB of gzipped CSS. |
| Android debug | Built and signature checked locally, 3,898,769 bytes, separate package and key. |
| Android release | Signed `org.signox.player` 0.2.0, code 3, min SDK 26, target 36, 616,215 bytes. APK v2 signature verified. The certificate matches both earlier builds. |

The [release notes](docs/release-0.2.0.md) contain the certificate fingerprint
and APK hash. The packaging check rejected a previous APK of equal version
code. The public assets contain the signed release, notes and SHA-256 sums.
The signing key stays outside version control and CI.

Two native 1 GiB uploads peaked at 27.0 MiB RSS and used 1.30 and 1.18
CPU seconds. Fifty idle HTTP connections used 30.2 and 31.6 MiB RSS with
0.00 and 0.01 CPU seconds over 15 seconds. The emulated player peaked at
37 MiB PSS and 157 MiB RSS and averaged 4.6% of one emulated CPU core during
a one-minute 1080p sample. See the [method and limits](docs/performance.md)
and [run 1](docs/verification/0.2.0/cms-run-1.txt) and
[run 2](docs/verification/0.2.0/cms-run-2.txt) for the raw server results.

### Deployment and rollback

1. Check out `v0.2.0`. Back up existing installations before migration to
   schema 4. Verify the backup and retain it off-host.
2. Follow the [installation guide](docs/installation.md) to prepare backup
   permissions, HTTPS and networking. Run `docker compose up -d --build` and
   check `docker compose ps`. Use the setup code from `docker compose logs cms`
   on a fresh install without a configured password.
3. Check the release assets with `sha256sum -c SHA256SUMS`. Pair a test
   display and confirm playback and controls before offering the build widely.
4. To roll back the CMS, stop it and restore the pre-upgrade snapshot with
   the matching earlier version. Stopping an APK offer cannot uninstall an
   update already installed by Android.

### Known issues and remaining production checks

- No physical TV or phone was tested. Validate hardware decoding, device
  storage, boot and launcher policies, confirmation prompts, heat, dropped
  frames and extended operation on target hardware. In the clean emulator run
  a deliberate crash left a 56-second gap before recovery.
- Linux arm64 containers, very large fleets, multi-day operation and the
  actual alert destination remain unverified. Local webhook integration was
  tested. No external webhook messages were sent during these checks.
- Every administrator has full rights. There is no MFA or minimum password
  length beyond rejecting empty passwords. The 500-entry activity list is
  best effort. Use strong passwords, restrict access to trusted staff and
  protect backups, the signing key and any webhook credentials.
- HTTP remains available for local installations. Use HTTPS for deployed
  displays, restrict trusted proxies and webhook destinations, and enable
  conversion only if needed. No independent audit or fuzzing was performed.
  Read [the security limitations](docs/security.md) before deployment.
