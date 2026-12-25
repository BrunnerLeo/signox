# Signox

Self-hosted digital signage: a central CMS and a native Android player.

- **CMS** — one Rust process with an embedded SQLite database serves the
  dashboard, the APIs and the media files.
- **Player** — a Kotlin app for Android TV, tablets and phones (Android 8 or
  newer) that keeps playing and following its schedules without a connection.

Upload videos and images, arrange them in playlists, and assign them to
displays by default or by schedule. No cloud service is involved.

## Quick start

```sh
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
| [AGENTS.md](AGENTS.md) | Working on the code |
| [BENCHMARK_REPORT.md](BENCHMARK_REPORT.md) | What was built, tested and not tested |

## License

[MIT](LICENSE). The dashboard includes the Overpass typeface under the
[SIL Open Font License 1.1](https://openfontlicense.org).
