# Signox

Self-hosted digital signage: a central CMS and a native Android player.

- **CMS** — one Rust process with an embedded SQLite database serves the
  dashboard, the APIs and the media files.
- **Player** — a Kotlin app for Android TV, tablets and phones (Android 8 or
  newer) that keeps playing and following its schedules without a connection.

Upload videos and images, arrange them in playlists, and assign them to
displays by default or by schedule. No cloud service is involved.

![Six displays with their current picture, their state and a time axis of what each one plays in the next 24 hours](docs/images/displays.png)

| Schedules over a week | A playlist, drawn to scale |
| --- | --- |
| ![Five schedules on a week axis, sorted by priority](docs/images/schedules.png) | ![Three pictures whose width shows how long they stay](docs/images/playlist.png) |

The pictures show demo content.

## Signox 0.2.0 · Published release

[Download the signed Android APK](https://github.com/BrunnerLeo/signox/releases/download/v0.2.0/signox-player-0.2.0-release.apk)
· [Release notes and checksums](https://github.com/BrunnerLeo/signox/releases/tag/v0.2.0)

Try a player update on one display before offering it to the whole fleet.
Give each administrator a separate login, review recent changes and find
unused media. Both Docker builds ran in Linux CI. Playback and upgrades ran
on the Android TV 14 emulator. Check hardware decoding and automatic startup
on your own displays before rolling out.

The source on this branch builds the [0.2.1 candidate](docs/release-0.2.1.md).
See the [review findings and test results](docs/review-0.2.1.md) and
[installation instructions](docs/installation.md#player) for this checkout.

## Quick start

```sh
test -d backups || sudo install -d -m 700 -o 10001 -g 10001 backups
docker compose up -d --build
docker compose logs cms        # shows the setup code
```

Open `http://<server>:8080`, enter the setup code and create the administrator.
Then upload files, create a playlist, install the app on a display, enter the
address of the server there and type the code that it shows into the dashboard.

Details, HTTPS, backups and the APK: [docs/installation.md](docs/installation.md).

## Documentation

| Document | Content |
| --- | --- |
| [Installation](docs/installation.md) | Docker, configuration, HTTPS, backup, restore, player set-up |
| [Architecture](docs/architecture.md) | Structure, decisions and their reasons |
| [API](docs/api.md) | Management API and device API |
| [Security](docs/security.md) | Protections and known limitations |
| [Performance](docs/performance.md) | Measurements and how to repeat them |
| [Contributing](CONTRIBUTING.md) | Reporting problems and proposing changes |
| [Security policy](SECURITY.md) | Reporting a vulnerability in private |
| [Changelog](CHANGELOG.md) | Changes per version |
| [AGENTS.md](AGENTS.md) | Working on the code |
| [Benchmark report](BENCHMARK_REPORT.md) | Release checks, measurements and outstanding tests |

## License

[MIT](LICENSE). The dashboard includes the Overpass typeface under the
[SIL Open Font License 1.1](https://openfontlicense.org).
