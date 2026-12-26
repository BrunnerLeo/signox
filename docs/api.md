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

Playlist details, displays, groups, schedules and settings include a
`revision` for their editable fields. Include it in a PUT to reject stale
edits. The CMS checks it inside the write transaction and returns
`409 stale_edit` if another edit won. Keep the draft, fetch the current
record and reconcile the changes. A schedule switch changes its revision.
Display heartbeats and playlist usage do not. Omitting the revision keeps
the original unconditional PUT behavior for existing clients.

### Access

| Request | Body | Result |
| --- | --- | --- |
| `GET /api/setup` | – | `{"needed": true}` until an administrator exists (public) |
| `POST /api/setup` | `setup_code`, `username`, `password` | Creates the administrator, sets the cookie (public) |
| `POST /api/session` | `username`, `password` | Signs in, sets the cookie (public) |
| `GET /api/session` | – | Username and `other_sessions`, the count of other active sessions for this account |
| `DELETE /api/account/other-sessions` | – | Ends every other session for the current administrator (204) |
| `DELETE /api/session` | – | Signs out |
| `PUT /api/account/password` | `current_password`, `password` | Ends all other sessions |
| `GET /api/admins` | – | List of `{id, username, created_at, current}` |
| `POST /api/admins` | `username`, `password`, `current_password` | Creates another full administrator (201) |
| `DELETE /api/admins/{id}` | `username`, `created_at`, `current_password` | Removes another account and ends its sessions (204) |
| `GET /api/activity?before=<id>` | – | Up to 50 entries, newest first. Omit `before` for the latest page. |

Password endpoints allow 5 attempts per address, then one every 12 seconds
(`429` with `Retry-After`).

Use the signed-in operator's password for `current_password`. A removal must
match the listed username and creation time and cannot target the current
account. Activity entries contain `id`, `at`, `actor`, `action` and an optional
numeric `subject_id`. The CMS keeps the latest 500 entries.

### Media

| Request | Meaning |
| --- | --- |
| `GET /api/media` | List, newest first |
| `POST /api/media?name=<file name>` | Upload; the request body is the file itself |
| `PATCH /api/media/{id}` | `{"name"}` |
| `DELETE /api/media/{id}` | `409 in_use` while a playlist contains it |
| `GET /api/media/{id}/content` | The file, supports `Range` |
| `GET`, `PUT /api/media/{id}/thumbnail` | JPEG, at most 1024×1024 and 256 KB |

Media responses use `Cache-Control: private, no-cache` and an ETag based on
the content hash. Send the ETag in `If-None-Match` to revalidate. The CMS
checks access before returning 304. Thumbnail and APK responses use
`Cache-Control: no-store`. Android keeps its verified files in app storage
independently of HTTP caching.

Upload errors: `409 duplicate_media`, `413 too_large`, `422 unsupported_media`,
`507 storage_full`. The answer to an upload has `"converted": true` if the
server stored the file as H.264 because the original does not play. That
happens only with ffmpeg on the server, and the answer then comes when the
conversion is done. Re-uploading the original bytes of a missing or damaged
file repairs it in place with a 201 response. Its ID, name and playlist
references stay the same. A healthy duplicate still returns 409.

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

Send `PATCH /api/schedules/{id}` with only `{"enabled":true}` or
`{"enabled":false}` to toggle a schedule without replacing concurrent edits.
The response contains the current schedule. A schedule whose last target
was removed needs a display or group before it can be enabled again.

```json
{"name": "Lunch", "playlist_id": 3, "priority": 50, "enabled": true,
 "all_devices": false, "device_ids": [1, 4], "group_ids": [2],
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
| `GET /api/devices/timelines?from=&hours=` | All timelines keyed by display ID with one shared start time and the same limits |

A display has, besides its settings: `online`, `last_seen_at`, `in_sync` (the
current content is active on it), `expected_playlist_id`,
`expected_schedule_id`, `clock_skew_ms` and `status`, its last report.
The nullable `preview` holds the reported file's `id`, `kind` and
`has_thumbnail` so monitoring needs no media library download.

### Groups

`GET`, `POST /api/groups`, `PUT`, `DELETE /api/groups/{id}`:
`{"name", "device_ids"}`. A schedule with `group_ids` applies to all displays
of these groups, in addition to its `device_ids`. Deleting the last group or
display of a schedule switches the schedule off.

### Settings

`GET`, `PUT /api/settings`:

```json
{"timezone": "Europe/Berlin", "default_playlist_id": 1,
 "alert_webhook_url": "https://chat.example/hooks/…", "alert_after_minutes": 5,
 "menu_pin": "0420"}
```

`PUT` changes the fields that are sent and keeps the others; `null` removes
the default playlist, the webhook or the PIN. `POST /api/settings/alert-test` sends a test
message to the webhook (`502 webhook_failed` with the reason).
`GET /api/overview`: version, number of files, storage, `converts_videos`.

The webhook receives a POST with JSON when a display had no contact for
`alert_after_minutes` (2 to 1440), and again when it returns:

```json
{"event": "display_offline", "text": "Display “Lobby” has been offline for 5 minutes.",
 "display": {"id": 1, "name": "Lobby"}}
```

`event` is `display_offline`, `display_online` or `test`. Services that show
the field `text`, such as Slack and Mattermost, need nothing else. Redirects
are not followed. An alert that cannot be delivered is tried again every 30
seconds.

### App for the players

| Request | Meaning |
| --- | --- |
| `GET /api/player-app` | The offered APK, or `null` |
| `PUT /api/player-app?name=<file name>` | Upload an APK as the request body, up to 200 MiB. Add `&pilot_device_id=7` to offer it only to paired display 7. Omit for all displays. |
| `POST /api/player-app/promote` | Send `{"revision":"…"}` to offer the same APK to all displays after the pilot reports the matching hash. |
| `DELETE /api/player-app` | Stops offering it |

The offer includes `name`, `size`, `uploaded_at`, `sha256`, `revision`,
`pilot_device_id` (null for all), counts `installed` and `displays`, and
`targets` with `id`, `name`, reported `version` and `installed` per eligible
paired display. A missing pilot leaves the offer restricted to zero displays.
Use `expected=<revision>` on PUT and DELETE to avoid replacing a newer offer.
Use `expected=none` for the first upload. A conflict returns 409
`offer_changed` or `pilot_not_ready`. Fetch the offer again before retrying.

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

Optional parts of the manifest: `device.menu_pin`, the digits that the player
asks for before its menu opens, and `app` with `{"sha256", "size"}` of the APK
that the display should run. `GET /api/device/app` returns that file, with
`Range`, or 404 if this display has no offer. The player reports the hash of its installed APK as `app_sha256` in
its status.

### Status

`POST /api/device/status` → `204`

```json
{"app_version": "0.2.0", "os_version": "14", "revision": "…", "playback": "playing",
 "playlist_id": 1, "schedule_id": null, "media_id": 1,
 "cache_bytes": 61000, "free_bytes": 9000000000, "pending_bytes": 0,
 "sync_error": null, "clock_ms": 1767225600000,
 "events": [{"at": 1767225600000, "code": "playback", "message": "…"}]}
```

`playback` is `playing`, `idle` (nothing assigned) or `error` (nothing of the
assigned content can be played). New playback state names from later players
are accepted as `unknown`. Other fields and events still reach the dashboard.
