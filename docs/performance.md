# Performance

Measured on 25 December 2026 with `python3 scripts/measure.py` and the release
binary, natively on macOS 27 (Apple M2, 8 cores, 24 GB). Repeat it with:

```sh
cd web && npm ci && npm run build && cd ..
cargo build --release
python3 scripts/measure.py
```

## CMS

Two runs in a row. The system was not idle: file synchronisation and indexing
of macOS used a third to a half of the processor. Memory and processor time
belong to the CMS process alone, but throughput and delays can be better on a
quiet system.

| Measurement | Run 1 | Run 2 |
| --- | --- | --- |
| First start until healthy, creating the administrator | 0.03 s | 0.03 s |
| Memory after the first start | 25.2 MB | 25.2 MB |
| Upload of 1 GB: throughput | 1112 MB/s | 1111 MB/s |
| Upload of 1 GB: processor time, peak memory | 1.32 s, 26.8 MB | 1.29 s, 26.3 MB |
| Download of 1 GB: throughput | 2577 MB/s | 2678 MB/s |
| Download of 1 GB: processor time, peak memory | 0.45 s, 27.1 MB | 0.43 s, 26.7 MB |
| 5 parallel downloads of 1 GB: throughput | 7113 MB/s | 8701 MB/s |
| 5 parallel downloads of 1 GB: processor time, peak memory | 2.12 s, 28.4 MB | 1.46 s, 28.5 MB |
| 50 waiting displays for 15 s: processor time, memory | 0.00 s, 30.0 MB | 0.01 s, 30.0 MB |
| A change reaches all 50 displays after | 17 ms | 12 ms |
| Display list, one request after the other | 4535/s | 4581/s |

- Memory is the resident size reported by `ps`, sampled every 50 ms.
- Most of the 25 MB comes from Argon2, which needs 19 MiB to hash a password.
  After a restart, without a login, the process used **6.1 MB** (one sample).
- Memory hardly depends on the file size, because uploads and downloads are
  streamed.
- All transfers used the loopback interface and files that were likely in the
  file cache. They show the cost of the software, not the speed of a network or
  disk.

## Player

Measured on 26 December 2026 with `scripts/device-test.py` in the Android
emulator (Android TV 14, 1080p, 2 GB, 4 cores) on the same Mac. The release APK
played 1080p videos and an image in a loop.

| Measurement | 5 minutes, 3 videos | 1 minute, 2 videos |
| --- | --- | --- |
| Highest memory (PSS) | 27 MB | 28 MB |
| Highest memory including shared pages (RSS) | 148 MB | 147 MB |
| Processor time of the app | 6.6 % of one core | 6.1 % of one core |

Memory stayed between 26 and 27 MB in all 20 samples of the longer run.

**These are not values for a real display.** The emulator decodes video on the
Mac, the decoder runs outside the measured process, and the test videos are
simple pictures with a very low bit rate. Expect more memory for buffers with
normal videos.

## Sizes

| File | Bytes |
| --- | --- |
| Server binary (macOS arm64, release) | 6,821,968 |
| Dashboard JavaScript, gzip | about 18,400 |
| Dashboard CSS, gzip | about 4,800 |
| Player APK, release | 615,415 |
| Player APK, debug | 3,955,089 |

## Not measured

- **The player on a real device**: memory, processor use, dropped frames and
  hardware decoding. The following removes an installed Signox player from the
  device, restarts the device and measures with your own videos:

  ```sh
  python3 scripts/device-test.py <serial> --video a.mp4 --video b.mp4 --minutes 5
  ```

- **The container** on Linux, including the image size. Use `docker stats` and
  `docker image ls signox/cms`.
- More than 50 displays, and operation over days.

## What keeps the use low

- Displays wait in one open request instead of asking every few seconds.
- The CMS never transcodes. The browser makes thumbnails during the upload.
- The player buffers at most 24 MB of media, uses the hardware decoder that
  Android offers, and shows unrotated video on a `SurfaceView`, which the
  display hardware can combine without the GPU.
