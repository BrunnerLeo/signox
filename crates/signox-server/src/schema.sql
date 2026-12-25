-- All timestamps are Unix milliseconds. Secrets are stored as SHA-256 hashes.

CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT, WITHOUT ROWID;

CREATE TABLE users (
    id            INTEGER PRIMARY KEY,
    username      TEXT NOT NULL COLLATE NOCASE UNIQUE,
    password_hash TEXT NOT NULL,
    created_at    INTEGER NOT NULL
) STRICT;

CREATE TABLE sessions (
    token_hash   TEXT PRIMARY KEY,
    user_id      INTEGER NOT NULL REFERENCES users ON DELETE CASCADE,
    created_at   INTEGER NOT NULL,
    last_used_at INTEGER NOT NULL
) STRICT, WITHOUT ROWID;

CREATE TABLE media (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    name        TEXT NOT NULL,
    kind        TEXT NOT NULL CHECK (kind IN ('video', 'image')),
    mime        TEXT NOT NULL,
    size        INTEGER NOT NULL,
    sha256      TEXT NOT NULL UNIQUE,
    width       INTEGER,
    height      INTEGER,
    duration_ms INTEGER,
    codec       TEXT,
    has_thumb   INTEGER NOT NULL DEFAULT 0,
    created_at  INTEGER NOT NULL
) STRICT;

CREATE TABLE playlists (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    name       TEXT NOT NULL COLLATE NOCASE UNIQUE,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

CREATE TABLE playlist_items (
    playlist_id INTEGER NOT NULL REFERENCES playlists ON DELETE CASCADE,
    position    INTEGER NOT NULL,
    media_id    INTEGER NOT NULL REFERENCES media ON DELETE RESTRICT,
    duration_ms INTEGER,
    fit         TEXT NOT NULL CHECK (fit IN ('contain', 'cover')),
    PRIMARY KEY (playlist_id, position)
) STRICT, WITHOUT ROWID;
CREATE INDEX playlist_items_media ON playlist_items (media_id);

CREATE TABLE devices (
    id                  INTEGER PRIMARY KEY AUTOINCREMENT,
    name                TEXT NOT NULL,
    token_hash          TEXT UNIQUE,
    timezone            TEXT,
    default_playlist_id INTEGER REFERENCES playlists ON DELETE RESTRICT,
    rotation            INTEGER NOT NULL DEFAULT 0 CHECK (rotation IN (0, 90, 180, 270)),
    volume              INTEGER NOT NULL DEFAULT 100 CHECK (volume BETWEEN 0 AND 100),
    model               TEXT NOT NULL DEFAULT '',
    created_at          INTEGER NOT NULL,
    last_seen_at        INTEGER,
    clock_skew_ms       INTEGER,
    status              TEXT
) STRICT;

CREATE TABLE pairings (
    secret_hash TEXT PRIMARY KEY,
    code        TEXT NOT NULL UNIQUE,
    model       TEXT NOT NULL,
    expires_at  INTEGER NOT NULL
) STRICT, WITHOUT ROWID;

CREATE TABLE schedules (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    name        TEXT NOT NULL,
    playlist_id INTEGER NOT NULL REFERENCES playlists ON DELETE RESTRICT,
    priority    INTEGER NOT NULL CHECK (priority BETWEEN 0 AND 100),
    enabled     INTEGER NOT NULL,
    all_devices INTEGER NOT NULL,
    rule        TEXT NOT NULL,
    created_at  INTEGER NOT NULL
) STRICT;

CREATE TABLE schedule_devices (
    schedule_id INTEGER NOT NULL REFERENCES schedules ON DELETE CASCADE,
    device_id   INTEGER NOT NULL REFERENCES devices ON DELETE CASCADE,
    PRIMARY KEY (schedule_id, device_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX schedule_devices_device ON schedule_devices (device_id);

CREATE TABLE device_events (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    device_id INTEGER NOT NULL REFERENCES devices ON DELETE CASCADE,
    at        INTEGER NOT NULL,
    code      TEXT NOT NULL,
    message   TEXT NOT NULL
) STRICT;
CREATE INDEX device_events_device ON device_events (device_id, id);
