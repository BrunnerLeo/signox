# Signox performance

## 0.2.1 candidate

### Server and scheduling

On 26 December 2026 two runs of `scripts/measure.py` used the standard
Cargo release build on an eight-core Apple M2 with 24 GiB of memory running
macOS 27.3.1. A private CMS served a padded MP4 on loopback with a warm
filesystem cache and conversion disabled. CPU is server process time.
Sampling RSS at about 50 ms intervals can miss peaks. An idle reading
of 0.00 s includes values below the clock's reporting resolution.

| Measurement | [Run 1](verification/0.2.1/cms-run-1.txt) | [Run 2](verification/0.2.1/cms-run-2.txt) |
| --- | ---: | ---: |
| Start through first healthy response | 0.03 s | 0.03 s |
| Initial RSS | 25.8 MiB | 25.8 MiB |
| 1 GiB upload | 1,396 MiB/s | 1,360 MiB/s |
| Upload CPU time / peak RSS | 1.02 s / 27.1 MiB | 1.03 s / 27.0 MiB |
| 1 GiB download | 3,695 MiB/s | 3,641 MiB/s |
| Download CPU time / peak RSS | 0.33 s / 27.4 MiB | 0.33 s / 27.5 MiB |
| Five concurrent 1 GiB downloads in aggregate | 8,146 MiB/s | 8,607 MiB/s |
| Concurrent CPU time / peak RSS | 2.13 s / 29.1 MiB | 1.75 s / 29.3 MiB |
| 50 long polls for 15 s, CPU time / initial RSS | 0.00 s / 31.2 MiB | 0.00 s / 31.3 MiB |
| Time for the update to reach all 50 connections | 15 ms | 13 ms |
| Requests per second for a five-display list | 2,948 | 3,012 |
| Final RSS | 32.9 MiB | 33.1 MiB |

Five device credentials were reused across 50 connections. The display
list used 5,000 sequential requests. These local rates do not predict LAN,
TLS, storage or conversion throughput. The compressed dashboard bundles
were 25.32 kB of JavaScript and 6.63 kB of CSS according to Vite.

A [separate debug test](verification/0.2.1/timeline-comparison.txt) put
one all-day winner above 500 overlapping weekly rules. The earlier preview
checked playlist eligibility 125,752 times in 2.79 s. The revised preview
made 501 checks in 11.53 ms on the same case. Timing varies by machine.
The regression test guards the count.
Run `cargo test -p signox-core hidden_boundaries -- --nocapture`.

To repeat the CMS measurements, allow at least 3 GiB of free space and run
`cargo build --locked --release && python3 scripts/measure.py` at the
repository root. The script starts its own temporary server.
The [review](review-0.2.1.md) includes artifact sizes and test conditions.

### Player measurements

The [device test](installation.md#check-a-deployment) waited for the player
to report the test video, allowed ten seconds for startup, then measured
one minute of an eight-second, 1080p H.264 High Profile video at 30 fps
alternating with a two-second 4K poster. It read CPU ticks from the app
process and sampled Android memory counters every 15 seconds. The
process ID stayed the same throughout each sample. PSS apportions shared
pages among processes. RSS counts shared pages in full.

| Emulator and log | Highest PSS | Highest RSS | CPU as a share of one emulated core |
| --- | ---: | ---: | ---: |
| [TV, Android 14 (API 34)](verification/0.2.1/android-34-tv.txt) | 52 MiB | 173 MiB | 10.1% |
| [Phone, Android 15 (API 35)](verification/0.2.1/android-35-phone.txt) | 48 MiB | 180 MiB | 11.4% |
| [TV, Android 16 (API 36)](verification/0.2.1/android-36-tv.txt) | 50 MiB | 186 MiB | 11.3% |

Each test used a separate ARM64 Android emulator on the same Mac. The three
measured emulators used two virtual CPUs each. Tests ran one at a time
at reduced scheduling priority while other work was active.
The percentages describe the guest app process. They exclude work performed
by the host renderer, system media processes and other services. Treat them
as short samples under load. They do not predict resource needs on a TV.
Android 8 ran the functional tests with a 48-megapixel image without the
one-minute resource sample.

An additional [Android 15 phone run with software graphics](verification/0.2.1/android-35-software.txt)
used two virtual CPUs, 2560 MiB of guest RAM and a 1080 × 1920 display.
The app reached 49 MiB PSS and 181 MiB RSS and used 7.3% of one emulated
core. It alternated an eight-second 1080p H.264 test pattern at 30 fps
and 7.18 Mbit/s with the 4K poster. Host load, graphics configuration and
the video input differed from the earlier runs. These results cannot
establish which renderer is faster.

For each run, the [verification report](../BENCHMARK_REPORT.md) lists the
screen checks and links to the original measurements. Testing a real device
erases its existing Signox data and restarts it. Use a disposable device.

## Signox 0.2.0 performance

Measured on 26 December 2026 on an Apple M2 with 8 CPU cores and 24 GiB of
memory, running macOS 27.3.1. These measurements cover the native release
binary and the signed Android release APK, version code 3.

### CMS

Run these commands from the repository root. The script starts a private
server with its own temporary database and a random administrator password.
Allow at least 3 GiB of free space for the default sample.

```sh
(cd web && npm ci && npm run build)
cargo build --locked --release
python3 scripts/measure.py
```

| Measurement | Run 1 | Run 2 |
| --- | ---: | ---: |
| First start through health check, including administrator creation | 0.03 s | 0.03 s |
| Resident memory after startup | 25.8 MiB | 25.8 MiB |
| 1 GiB upload | 1,014 MiB/s | 866 MiB/s |
| Upload CPU time / peak sampled RSS | 1.30 s / 27.0 MiB | 1.18 s / 27.0 MiB |
| 1 GiB download | 3,409 MiB/s | 3,050 MiB/s |
| Download CPU time / peak sampled RSS | 0.32 s / 26.2 MiB | 0.34 s / 27.5 MiB |
| Five concurrent 1 GiB downloads in aggregate | 4,249 MiB/s | 4,937 MiB/s |
| Five downloads, CPU time / peak sampled RSS | 2.21 s / 28.1 MiB | 1.92 s / 29.6 MiB |
| 50 long polls over 15 s, CPU time / RSS at start | 0.00 s / 30.2 MiB | 0.01 s / 31.6 MiB |
| Time for all 50 connections to receive a change | 9 ms | 7 ms |
| Sequential requests for the display list | 2,861/s | 2,709/s |
| Mean CPU time per display list request | 256 µs | 268 µs |
| Resident memory at the end | 30.8 MiB | 32.7 MiB |

- The test pads a valid MP4 with a 1 GiB free box. All HTTP transfers run on
  loopback with a warm filesystem cache and conversion disabled. Disk, LAN,
  HTTPS and encoder performance can differ substantially.
- The script samples the server process with `ps` about every 50 ms during
  transfers. CPU time is rounded to hundredths of a second. A zero reading
  can include work below that resolution. RSS excludes the client process.
- Fifty separate HTTP connections reuse five paired device credentials.
  The last measurement requests the five-display list 5,000 times on one
  connection. The script now checks every worker result and aborts on a
  missing response or an incomplete transfer.
- Uploads and downloads are streamed. Long polling keeps idle traffic low.
  The optional FFmpeg variant serialises conversions and requires additional
  CPU, memory and temporary storage outside the server process.

### Android player

The Android TV 14 ARM64 emulator used a 1920 × 1080 display, 2 GiB of memory
and four virtual CPUs. After a CMS upgrade from build 2 to build 3 the app
looped two 1080p H.264 test videos and an image for one minute. The same
process stayed alive for the entire sample.

| Measurement | Result |
| --- | ---: |
| Proportional set size (PSS), sampled every 15 seconds | 37, 36, 37, 37 MiB |
| Peak sampled resident memory (RSS) | 157 MiB |
| App CPU time as a fraction of one emulated core | 4.6% |

The script reads `dumpsys meminfo` and the application's CPU ticks from
`/proc`. Decoder work outside the process is excluded. Synthetic patterns
exercise a narrower range of bitrates than a real content library. The
emulator cannot establish hardware decoding, thermals or performance on a TV.

To repeat on a dedicated test device, substitute your serial and videos.
**This removes the installed player and its data and reboots the device.**

```sh
python3 scripts/device-test.py SERIAL --offline-schedule --video a.mp4 --video b.mp4 --minutes 1
```

### Artifact sizes

| Artifact | Size |
| --- | ---: |
| Native CMS, macOS arm64, release | 7,767,712 bytes |
| Dashboard JavaScript, Vite gzip estimate | 24.47 kB |
| Dashboard CSS, Vite gzip estimate | 6.56 kB |
| Signed player APK | 616,215 bytes |
| Debug player APK | 3,898,769 bytes |

Linux container resource use, fleets beyond 50 concurrent connections,
extended operation, dropped frames and physical player resource use remain
unmeasured.
