# Signox 0.2.1 review and verification

**26 December 2026 · Build 4 · Published 27 December 2026**

Version 0.2.1 is the [published release](https://github.com/BrunnerLeo/signox/releases/tag/v0.2.1).
The [release notes](release-0.2.1.md) list the APK digest, its signing certificate and the upgrade procedure. The CMS uses the
same database schema as 0.2.0. An existing player can stay paired while
the server is upgraded.

## Scope

The review covered the Rust CMS, SQLite, both schedulers, the dashboard,
Android playback and synchronization, deployment, tests, release packaging
and operator instructions. A second, automated review used tracked source
snapshots in six read-only passes. The first two covered the product, its
tests and its tools. Four follow-ups checked corrections, including Android
lifecycle and storage failures. The snapshots excluded signing files and
production data. Builds and tests ran separately.

The results refer to [the reviewed source](https://github.com/BrunnerLeo/signox/commit/b9f3f2e4cb4bb94b1dedb8f7537bdf5f8d20276d4abbf3223f0c62083602dfc2)
and [its CI run](https://github.com/BrunnerLeo/signox/actions/runs/51965475139).
That revision contains 126 commits. Three subsequent commits improved
device diagnostics, screenshot privacy and instructions. The
[device test revision](https://github.com/BrunnerLeo/signox/commit/e821ffc47e3c7d8e2916e5e0a2152f551c723aa94f1aa8d92ba33d6b491451b5)
has 129 commits, 60 added during this review. It builds the same player
and CMS. [CI for the device test revision](https://github.com/BrunnerLeo/signox/actions/runs/51967396040)
passed with no annotations.

[CI for the primary report](https://github.com/BrunnerLeo/signox/actions/runs/51988858878)
also passed both jobs with zero annotations. A subsequent macOS fixture
test and a software-graphics run exercised the same application code.

## Results

| Check | Result |
| --- | --- |
| Rust | 8 scheduling tests, 26 server unit tests and 55 API tests passed. The one optional test passed separately using FFmpeg with libx264. Formatting and Clippy with warnings denied passed. |
| Dashboard | 22 unit tests and 6 Chromium scenarios passed against a fresh CMS. TypeScript and the production build passed. npm reported zero known vulnerabilities at the time of the check. |
| Accessibility | Browser tests checked computed control names, validation errors and Escape handling. A separate axe-core 4.14.1 run reported no violations on 12 views using WCAG 2.0 and 2.1 A/AA tags and best practices. Human assistive technology testing remains necessary. |
| Android | 46 JVM tests and 98 Robolectric cases passed. Release lint, debug assembly and optimized release assembly passed. The Android lint task includes the Kotlin core sources. |
| Packaging | Signature, aligned APK entries, certificate continuity with 0.2.0, version code, release notes, license notices and checksums passed. Packaging a clean source archive reproduced the exact signed APK. |
| macOS test media | The generator compiled with warnings denied. The regression test decoded the replacement MP4, PNG and JPEG, checked cleanup and verified that failed writes preserved a file and a directory. |
| Deployment | All 15 native checks passed, including a real restart, backup and restore. The unpacked native package also passed. Local IPv6, HTTPS, secure cookies, health-only port, HSTS and bind failure checks passed. |
| Linux CI | Both jobs passed with zero annotations. Native smoke tests, both Compose images, a host-mounted backup and the FFmpeg conversion path ran on Linux x86-64. The CI release assembly used no signing key. |

[Automated checks](verification/0.2.1/automated-checks.txt) ·
[Linux CI output](verification/0.2.1/linux-ci.txt) ·
[Native deployment log](verification/0.2.1/native-deployment.txt) ·
[Commands for contributors](../AGENTS.md)

The package contains a 620,343-byte signed release APK, a 3,929,393-byte
debug APK and an 8,049,024-byte native CMS executable for macOS arm64.
The release APK targets SDK 36 and supports SDK 26 and later. Both package
checksum lists verified. Checks of the native executable and archive headers
found no local account paths or owner names.

## Findings and fixes

| Area | Finding and remedy | Regression evidence |
| --- | --- | --- |
| Video and image input | Enforce the expected MP4 track hierarchy and bounded parsing work. Check WebM video tracks and reject malformed lengths before accepting uploads. | Nested boxes, PNG chunk limits, incomplete WebM, header corruption and every truncated prefix of the fixtures. |
| Stored media | Re-uploading the same original repairs lost or damaged bytes while preserving references. Check metadata and file types on reads. | API coverage for repair, traversal, redirects and ranges. |
| Browser access | Cached previews could outlive a session. Reauthorize media on reuse, disable thumbnail caching and isolate queued uploads by login. Only fingerprinted static assets get long-lived caching. | A second browser tab reads a video or image and its thumbnail, then loses access when the first tab signs out. |
| Storage and recovery | Sync a snapshot before pruning. Retry one inconsistent online copy. Stage replacements and roll back interrupted moves before opening the database. Leave unrelated files alone. | Fault injection at each restore step, repeated recovery, damaged backups, online removal, rotation and schema upgrades. |
| Administrative writes | Preserve concurrent changes through revision checks and a dedicated enable switch. Password reset refuses an absent or outdated database. | Concurrent edits to playlists, groups, displays, settings and schedules, plus session invalidation during requests. |
| Display status | Send targeted previews and batch the display timeline. Let a slow poll finish, cancel a stalled read after 30 seconds, and label stale data. | API counting tests and Chrome tests covering delayed, hung and failed requests with recovery. |
| Management UI | Keep independent settings drafts, take the new revision from the write response, match activity cursors to their page and keep actionable errors visible. | A failed follow-up read cannot undo a save. Tests include duplicate navigation, field announcements, an upload over the limit and navigation from 320 to 1,280 pixels. |
| Scheduling | Resolve a preview by processing ordered boundaries in batches. Search one extra week if a clock change removes a whole weekly slot. Respect the final valid date. | Rust and Kotlin agree on 627 shared cases. Rust preview comparisons cover 11 days for generated cases and 31 days for hand-written ones. |
| Device protocol | Preserve the original player contract and tolerate new status fields. Keep a pending code through an outage and avoid rate-limit collisions behind one router. | Original protocol fixture, long polls, ten polling clients on one address and strict parsing of the original manifest. |
| Android sync | Reject incomplete replacements. Keep the active program through transfer failure, disk pressure and failed server changes. Hash outside the publication lock and recheck file identity before acting on the result. | Cut connections, partial downloads after process death, unreadable files, same-size damage and stale verification racing with replacement. |
| Pairing | Stop playback on confirmed revocation even when the connection file cannot be updated. Retry the local write offline and keep the previous pairing on a failed manual disconnect. Finish interrupted server changes before exposing any previous content to a new pairing. | Forced storage failures, offline restarts, invalid credentials and stale progress or events from a previous pairing. |
| Android lifecycle | Skip a crash-inducing clip temporarily, limit restart attempts, guard late dialogs and make pairing changes accessible. Opt in to the supported restart path on newer Android versions. | Robolectric activity and installer tests, emulator restarts, forced crashes, rotation and pairing. |
| Playback | Wait for a usable surface, preserve playback position on rotation and recover if the display never becomes ready. | Surface callbacks, image-first transitions, missing-surface timeout, cold offline starts and reboot. |
| Crash reports and updates | Save the exception type and location. Discard old messages that may contain private data. Clear the installed APK staging file before network work. | Old and new reports, offline process replacement, matching and mismatched installed hashes. |
| Alerts | Reject invalid ports. Exercise certificate and request handling on loopback. | HTTP and HTTPS integration tests run without contacting an external recipient. |
| Operations and builds | Check schema history, offline HTTPS fixtures, license coverage, signed APK identity, version increments and archive contents. Pin CI actions and image inputs. Remove local Rust paths and file ownership from native packages. | Release rejection tests, license checks, clean archive rebuild, package extraction and a new deployment against the unpacked files. |

### macOS fixture generator

The original generator produced four deprecation warnings on macOS 27
and deleted the previous video before encoding. The updated tool uses the
asynchronous writer on macOS 26 and later when built with Swift 6.2 or
newer. It writes in a private directory beside the destination, then
renames the completed file. The directory also contains any temporary
copies created by the encoder during optimization. A direct run exposed
a leftover `.mp4.sb-*` file. The expanded cleanup check reproduced it,
then passed with the private directory. An unrelated file with the same
suffix survived a separate test.
The [regression test](../scripts/test-make-media.sh) failed on the original
warnings and passed on macOS 27.3.1 with Swift 6.4.4. The fallback writer
also passed when selected in a temporary test copy on the same Mac.
The unmodified source passed type checking with a macOS 14 deployment
target. No older Mac was available for a runtime test.

## Playback investigations

The signed build passed all 225 checks across the four host-graphics
emulator runs below. Each log includes the exact APK digest, screen sample
counts and timings. The two TV tests used a CMS pilot and promotion.
The phone tests installed the update while the CMS was stopped.

| Test device | Checks passed | Screens sampled | Black samples |
| --- | ---: | ---: | ---: |
| [Android 8 phone](verification/0.2.1/android-26-phone.txt) | 52 | 502 | 0 |
| [Android TV 14](verification/0.2.1/android-34-tv.txt) | 59 | 219 | 0 |
| [Android 15 phone](verification/0.2.1/android-35-phone.txt) | 55 | 235 | 0 |
| [Android TV 16](verification/0.2.1/android-36-tv.txt) | 59 | 181 | 0 |

### Intermittent black output on Android 15

Three runs of a superseded candidate failed during the offline upgrade
and the following video loop. Each log records the old APK hash and
three failed checks. See [host graphics](verification/0.2.1/android-35-host-failed.txt),
[repeat](verification/0.2.1/android-35-host-repeat-failed.txt) and
[software graphics](verification/0.2.1/android-35-software-failed.txt).

A separately signed diagnostic build compared the two startup paths on
the same emulator and decoder. Starting before the display surface was
ready produced 17 black samples in 347 across four launches. Each launch
used two decoder surfaces. Waiting for nonzero surface dimensions produced
zero black samples in 513 across six launches. Each used a single surface.
Both paths used `c2.goldfish.h264.decoder`. The [comparison data](verification/0.2.1/surface-comparison.txt)
cover normal and rotated output. The diagnostic switch is absent from the
candidate.

The [repeat with software graphics](verification/0.2.1/android-35-software.txt)
used the candidate on a fresh Android 15 phone emulator with SwiftShader.
It passed all 55 checks, including the offline upgrade and the loop that
failed on the previous build. All 394 screen samples across 12 intervals
showed content. The emulator process printed 66 H.264 `no frame!`
messages during the run, which included a deliberately broken clip.
The messages do not identify their source clip. FFmpeg decoded each of
the three valid test clips and the 1080p measurement video with errors
treated as fatal. The screen test does not measure individual dropped frames.

The player now waits for an output surface before preparing video and
preserves the position when it replaces a surface. A 15-second watchdog
handles a missing surface. The device test checks the first visible clip
on an image-first start, rotated playback and multiple samples after
each restart. Screen captures can miss short interruptions. They cannot
establish frame-perfect playback or physical decoder performance.

### Android system dialog

During [one run of this signed APK](verification/0.2.1/android-35-system-ui-failed.txt)
the Android phone service and System UI became unresponsive after reboot.
Android launched the player. A foreground System UI dialog obscured the
screen. The test recorded four failures covering automatic startup, visible
playback, the new playlist and the pairing code after revocation. The crash
report and new media status reached the CMS. The [system logs](verification/0.2.1/android-35-system-ui.txt)
explain why the playback and resource figures from that run are excluded.
The host was under heavy load. That observation alone does not establish
the cause. A repeat with the same signed APK and the original timeouts
passed all 55 checks, including visible playback after a reboot.

The test now reports a blocking dialog without printing window titles. The
screen check still fails when the content is hidden. On POSIX, new captures
are private, and repeated runs preserve previous files.
[All 11 tests](verification/0.2.1/device-checks.txt) for the updated tool
passed under both normal and permissive file creation settings.

## Follow-up on 27 December

A further review found five problems, which are fixed in the current APK:

- One lost preview picture stopped every backup, and also verify and restore.
- A cached file that stayed unreadable held up all new content on a display.
- The CMS did not start if a media folder was a link to another disk.
- A single crash could leave a display with one clip dark for ten minutes.
- A display with a confirmed certificate gave no usable reason when its clock
  was wrong or the certificate had expired. It still refuses the connection.

Rust passed 8 scheduling, 26 unit and 58 API tests. The player passed 48 JVM
tests, 103 Robolectric cases and release lint. The 22 dashboard unit tests and
the HTTPS and IPv6 checks passed.

The device results above belong to the previous APK
(`ba684445…`). The current APK ran on [Android TV 14](verification/0.2.1/android-34-tv-final.txt),
including the upgrade from the published 0.2.0. One of 56 checks failed: the
poster was not the first clip seen after an offline start. The host was busy
and a capture took about as long as the poster was shown. With a longer poster
it came first in 8 of 8 starts. The other Android versions were not repeated.

## Before deployment

Clear browser caches on shared workstations when upgrading from 0.2.0.
Old responses can survive until their original expiry. The new headers
apply when clients retrieve updated responses.

Use the [pilot procedure](installation.md#update-the-app-from-the-dashboard)
on the target hardware. Test automatic startup, real media, offline schedule
changes and recovery after a reboot before promoting the APK. System dialogs
and background launch policies can prevent an unattended restart. See the
[security limitations](security.md) and [candidate upgrade notes](release-0.2.1.md#upgrade).
