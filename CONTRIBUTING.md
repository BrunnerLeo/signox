# Contributing

Bug reports, ideas and pull requests are welcome. For larger changes, please
open an issue first, so that nobody works in vain. Tests on real displays are
especially valuable: name the model, the Android version and what worked.

## Set up

You need Rust (stable), Node.js 26, Python 3 and OpenSSL; for the player also
JDK 17 or newer and the Android SDK with platform 36.

```sh
git clone https://github.com/BrunnerLeo/signox.git && cd signox
(cd web && npm ci && npm run build)
cargo run -p signox-server       # http://localhost:8080, the setup code is in the output
scripts/check.sh                 # core, API, dashboard and player
cd web && npm run test:browser && cd ..  # installed Chrome or CHROME_BIN
```

`check.sh` skips the player without `ANDROID_HOME`. Commands for single parts and
the rules for the code are in [AGENTS.md](AGENTS.md); they apply to people and
coding agents alike. [docs/architecture.md](docs/architecture.md) explains the
structure and the reasons for it.

With a device or emulator (**deletes the content of an installed Signox player
and restarts the device**):

```sh
cargo build --release
(cd android && ./gradlew :app:assembleRelease)   # needs a signing key, see docs/installation.md
python3 scripts/device-test.py <serial>
```

To exercise conversion with a real encoder, install ffmpeg with libx264 or
set `SIGNOX_FFMPEG` to its absolute path. Run
`cargo test --locked -p signox-server --test api -- --include-ignored`.
The default suite uses a stand-in so contributors can work without ffmpeg.

## Pull requests

- One topic per pull request, with commits in the style of
  [Conventional Commits](https://www.conventionalcommits.org).
- A bug fix comes with a test that fails without it.
- After changing dependencies, run `python3 scripts/licenses.py` with the SDK
  and JDK configured. Review new licence expressions, Android modules and
  copyright notices in `scripts/license_policy.py` before distribution.
- Your contribution is published under the [MIT license](LICENSE).

Be kind and stay on the subject. Maintainers may remove insulting or
discriminating contributions and exclude their authors.

## Releases (maintainers)

1. Raise the version in `Cargo.toml`, `web/package.json`, `compose.yaml` and
   `android/app/build.gradle.kts`. There, `versionCode` must grow, too.
2. Update `CHANGELOG.md` and `docs/release-<version>.md`. Run
   `cargo build --release --locked`, `scripts/check.sh`,
   `python3 scripts/test-transport.py` and both `scripts/smoke-test.sh docker`
   and `scripts/smoke-test.sh docker-ffmpeg`.
3. Build the APK with the release key. **Always use the same key**: Android
   refuses updates that are signed with another one. Never commit it.
4. Test an upgrade on a disposable device. This removes any installed player
   and reboots the device. Use an earlier APK that supports dashboard updates.

   ```sh
   python3 scripts/device-test.py <serial> --upgrade-from <previous-release.apk> --offline-schedule
   ```

5. From a clean checkout run
   `SIGNOX_PREVIOUS_APK=path/to/previous.apk scripts/package.sh`. It builds the
   tracked source archive in a fresh directory, reads the signing properties
   from the original Android directory and checks dependency notices. Use
   `SIGNOX_SIGNING_PROPERTIES` for an external file. A relative keystore path
   is resolved beside that file. Keep the table in the release notes current
   with the version, code, byte count, APK hash and certificate digest.
   The build checks the installation guide, rejects stale notes, a changed
   certificate or a reused code, and smoke tests the unpacked CMS and web
   assets on a temporary loopback port.
   The host package remaps Rust paths for the source, home and Cargo
   directories, checks the binary for those paths and records neutral
   archive owners and the commit timestamp. Only the release APK and its
   accompanying notes and checksums are intended for public download.
   The direct-install APK omits the optional encrypted
   [Play Console dependency report](https://developer.android.com/build/dependencies#dependency-info)
   because its bytes changed between builds of identical sources. Runtime
   notices remain in the APK. When changing Android tooling compare the APK
   you tested with the clean package using `cmp` and verify both signatures.
   For a new installation lineage only, use `SIGNOX_FIRST_RELEASE=1` instead.
   Existing players need the original signing key and a higher version code.
   Put
   `aapt` and `apksigner` from the SDK build-tools on PATH. The script packages
   the current host CMS binary and dashboard, both APKs, a Git source archive,
   the commit ID and checksums in `dist/signox-<version>/`. Run
   `shasum -a 256 -c SHA256SUMS` there to check the files. Keep the R8 mapping
   in the package's `private/` directory privately for crash reports.
   To keep packages separate, pass `dist/releases` as the script's first argument.
   Existing packages are never overwritten.
6. Tag the tested commit as `v<version>`. Publish the three files from the
   package's `github/` subdirectory. Use `RELEASE_NOTES.md` as the release
   description and verify the downloads against that directory's
   `SHA256SUMS`. Keep the debug build and signing material out of the release.
