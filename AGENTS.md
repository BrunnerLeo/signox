# Working on Signox

Read [docs/architecture.md](docs/architecture.md) first; it gives the reasons
for the structure.

## Commands

| Task | Command |
| --- | --- |
| Rust, dashboard and player suites | `scripts/check.sh` |
| Rust tests | `cargo test --locked --workspace` |
| Rust lint | `cargo clippy --locked --workspace --all-targets -- -D warnings` |
| Dashboard | `cd web && npm ci && npm test && npm run build` |
| Dashboard with live reload | `npm run dev` in `web`, with the CMS on port 8080 |
| Responsive dashboard in Chrome | `cd web && npm run test:browser` after building the debug server and dashboard. Uses installed Chrome or `CHROME_BIN` |
| Run the CMS | `cargo run -p signox-server` (reads `SIGNOX_*`) |
| Player tests, lint, APKs | `cd android && ./gradlew :core:test :app:testDebugUnitTest :app:lintRelease :app:assembleDebug :app:assembleRelease` |
| Deployment test | `scripts/smoke-test.sh native`, `docker` or `docker-ffmpeg` |
| HTTPS, first password file and IPv6 | `python3 scripts/test-transport.py` with the release server or `SIGNOX_SERVER_BINARY` |
| Player on a device or emulator (resets the player, restarts the device) | `python3 scripts/device-test.py <serial>` |
| License texts, after a change of dependencies | `python3 scripts/licenses.py` with the Android SDK and JDK configured |
| Measurements | `cargo build --release && python3 scripts/measure.py` |
| Reject an interrupted measurement | `SIGNOX_SERVER_BINARY=target/debug/signox-server python3 scripts/test-measure.py` |
| Generate and decode temporary fixture media on macOS | `scripts/test-make-media.sh` (also runs in `scripts/check.sh` on macOS) |
| Package a release | `SIGNOX_PREVIOUS_APK=path/to/previous.apk scripts/package.sh dist/releases` from a clean checkout |

`:core:test` starts `target/debug/signox-server`, so run `cargo build` before,
or set `SIGNOX_SERVER_BINARY`. Gradle needs `JAVA_HOME` (17 or newer; the JDK
of Android Studio works) and `ANDROID_HOME`.

## Rules

- **Scheduling exists twice**: `crates/signox-core/src/schedule.rs` and
  `android/core/.../Schedule.kt`. Change both, add a case to
  `testdata/schedule-vectors.json`, and regenerate the other vectors with
  `cargo run -p signox-core --example generate_vectors > testdata/schedule-vectors-generated.json`.
  Update the hand-written vector counts in both test suites when adding cases.
- **The device API must stay compatible** with players already installed. Add
  fields, do not change or remove them. The player ignores what it does not
  know.
- **Database changes** are new entries in `MIGRATIONS` in `db.rs`. Never edit a
  released one.
- **Management handlers** take `Admin`, device handlers take `Device`. Add new
  management endpoints to the list in
  `every_management_endpoint_needs_a_session`.
- Use `Db::change` for dashboard edits so a session revoked during an upload
  loses write access before publication. Activity labels must be static and
  contain no user data or secrets.
- **Changes that affect players** must call `app.changed()` after the commit.
- **Active content on the player** changes only through `Agent.synchronise`,
  after all files are verified.
- **Never** use user input in a path, log secrets, or commit keys, `.env` or
  keystores.
- The Content Security Policy forbids inline scripts, inline style attributes in
  HTML and foreign origins.
- **Design of the dashboard**: a quiet grey ground with content on sheets
  (`.sheet`), black only for screens and the name strip below them. The strip
  turns red when a display has a problem; only error messages share that red.
  The eight hues mean playlists and nothing else. A state has a word and a
  shape, not only a colour. Take colours from the variables at the top of
  `style.css` and check light, dark and high-contrast mode.
- Text in the interface: sentence case, active, says what to do next.
- A bug fix comes with a test that fails without it.
- Commits follow Conventional Commits.
- New dependencies need a reason that a few lines of code cannot replace.

## Test data

`testdata/make-media.swift` creates the MP4 videos and images on macOS. The
fixtures are committed. To recreate the WebM sample, run this from `testdata/media`.

```sh
ffmpeg -i red-2s.mp4 -an -map_metadata -1 -threads 1 -c:v libvpx -speed 4 -b:v 100k red-2s.webm
```
