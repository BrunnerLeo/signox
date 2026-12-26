# API

JSON over HTTP below `/api`. Timestamps are Unix milliseconds. Errors have a
matching status and this body; `field` is present for invalid input:

```json
{"error": {"code": "invalid", "message": "Enter a name of up to 100 characters.", "field": "name"}}
```

`GET /healthz` answers `200 {"status": "ok", "version": "…"}` without
authentication if the database works.

## Management API

Authenticated by the session cookie. Every request that is not GET also needs
the header `X-Signox-Request: 1`, which protects against cross-site requests.

### Access

| Request | Body | Result |
| --- | --- | --- |
| `GET /api/setup` | – | `{"needed": true}` until an administrator exists (public) |
| `POST /api/setup` | `setup_code`, `username`, `password` | Creates the administrator, sets the cookie (public) |
| `POST /api/session` | `username`, `password` | Signs in, sets the cookie (public) |
| `GET /api/session` | – | `{"username"}` |
| `DELETE /api/session` | – | Signs out |
| `PUT /api/account/password` | `current_password`, `password` | Ends all other sessions |

Password endpoints allow 5 attempts per address, then one every 12 seconds
(`429` with `Retry-After`).

### Media

| Request | Meaning |
| --- | --- |
| `GET /api/media` | List, newest first |
| `POST /api/media?name=<file name>` | Upload; the request body is the file itself |
| `PATCH /api/media/{id}` | `{"name"}` |
| `DELETE /api/media/{id}` | `409 in_use` while a playlist contains it |
| `GET /api/media/{id}/content` | The file, supports `Range` |
| `GET`, `PUT /api/media/{id}/thumbnail` | JPEG, at most 1024×1024 and 256 KB |

Upload errors: `409 duplicate_media`, `413 too_large`, `422 unsupported_media`,
`507 storage_full`.

```sh
curl -b cookies -H 'X-Signox-Request: 1' --data-binary @promo.mp4 \
     'http://localhost:8080/api/media?name=promo.mp4'
```

### Playlists

| Request | Meaning |
| --- | --- |
| `GET /api/playlists` | List with `item_count`, `duration_ms`, `used_by` and `preview` (the first six media) |
| `POST /api/playlists` | Create |
| `GET`, `PUT`, `DELETE /api/playlists/{id}` | Read, replace, delete (`409 in_use`) |

```json
{"name": "Lobby", "items": [
  {"media_id": 1, "fit": "contain"},
  {"media_id": 2, "fit": "cover", "duration_ms": 8000}]}
```

`duration_ms` applies to images only (1 second to 24 hours, default 10 seconds).
`fit` is `contain` (default) or `cover`. At most 500 items.

### Schedules

`GET`, `POST /api/schedules`, `PUT`, `DELETE /api/schedules/{id}`

```json
{"name": "Lunch", "playlist_id": 3, "priority": 50, "enabled": true,
 "all_devices": false, "device_ids": [1, 4],
 "rule": {"kind": "weekly", "days": [1, 2, 3, 4, 5],
          "start_time": "11:30", "end_time": "14:00",
          "valid_from": "2026-01-01", "valid_until": null}}
```

```json
{"kind": "once", "start": "2026-12-24T18:00", "end": "2026-12-26T06:00"}
```

Weekdays are 1 (Monday) to 7 (Sunday). If `end_time` is not after `start_time`,
the window ends on the next day; equal times mean 24 hours. Priority is 0 to
100. [Overlaps](architecture.md#resolution-of-overlaps).

### Displays

| Request | Meaning |
| --- | --- |
| `GET /api/devices`, `GET /api/devices/{id}` | State, see below |
| `POST /api/devices/pair` | `{"code", "name"}`, or `{"code", "device_id"}` to replace the player of a display |
| `PUT /api/devices/{id}` | `name`, `timezone`, `default_playlist_id`, `rotation` (0, 90, 180, 270), `volume` (0–100); null means the global default |
| `DELETE /api/devices/{id}/credential` | Withdraws access, keeps the display |
| `DELETE /api/devices/{id}` | Deletes the display |
| `GET /api/devices/{id}/events` | The last 100 messages from the player |
| `GET /api/devices/{id}/timeline?from=&hours=` | Planned content, up to 31 days and 200 segments |

A display has, besides its settings: `online`, `last_seen_at`, `in_sync` (the
current content is active on it), `expected_playlist_id`,
`expected_schedule_id`, `clock_skew_ms` and `status`, its last report.

### Settings

`GET`, `PUT /api/settings`: `{"timezone", "default_playlist_id"}`.
`GET /api/overview`: version, number of files, storage.

## Device API

Authenticated by `Authorization: Bearer <secret>`. `401` with the code
`device_revoked` means that the credential is permanently invalid.

### Pairing

1. `POST /api/device/pairing` with `{"model"}` →
   `{"code": "K7MX2P", "secret": "…", "expires_in_ms": 600000}`
2. The device shows `code` and keeps `secret`.
3. `POST /api/device/pairing/poll` with `{"secret"}` →
   `{"status": "pending" | "paired" | "expired"}`
4. After `paired`, `secret` is the credential.

### Content

`GET /api/device/manifest?wait=<seconds, at most 55>` with `If-None-Match`.
Answers at once if the revision differs, otherwise when something changes or
with `304` after `wait`.

```json
{"device": {"id": 1, "name": "Lobby", "timezone": "Europe/Berlin", "rotation": 0, "volume": 100},
 "default_playlist": 1,
 "playlists": [{"id": 1, "name": "Loop", "items": [{"media_id": 1, "duration_ms": null, "fit": "contain"}]}],
 "schedules": [{"id": 1, "playlist_id": 1, "priority": 50, "rule": {"kind": "weekly", "…": "…"}}],
 "media": [{"id": 1, "name": "promo.mp4", "kind": "video", "mime": "video/mp4", "size": 61000, "sha256": "…"}]}
```

`GET /api/device/media/{id}` returns a file, supports `Range`, and answers `404`
for media outside the device's own manifest.

### Status

`POST /api/device/status` → `204`

```json
{"app_version": "0.1.0", "os_version": "14", "revision": "…", "playback": "playing",
 "playlist_id": 1, "schedule_id": null, "media_id": 1,
 "cache_bytes": 61000, "free_bytes": 9000000000, "pending_bytes": 0,
 "sync_error": null, "clock_ms": 1767225600000,
 "events": [{"at": 1767225600000, "code": "playback", "message": "…"}]}
```

`playback` is `playing`, `idle` (nothing assigned) or `error` (nothing of the
assigned content can be played).
