# Signox 0.2.0 performance

Measured on 26 December 2026 on an Apple M2 with 8 CPU cores and 24 GiB of
memory, running macOS 27.3.1. These measurements cover the native release
binary and the signed Android release APK, version code 3.

## CMS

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

## Android player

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

## Artifact sizes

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
