//! Endpoints used by players.

use std::{collections::BTreeSet, time::Duration};

use axum::{
    Json,
    extract::{Query, Request, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use signox_core::Schedule;
use tokio::time::Instant;

use crate::{
    app::Ctx,
    auth::{ClientIp, Device, device_revoked},
    db::is_unique_violation,
    error::{ApiError, ApiResult, Id, Input},
    media::serve_file,
    player_app,
    playlists::Fit,
    ratelimit::Limit,
    schedules::{APPLIES, parse_rule},
    settings,
    util::{clean_label, now_ms, pairing_code, secret, sha256_hex},
};

// ---- Pairing -------------------------------------------------------------

const PAIRING_MS: i64 = 10 * 60_000;
const MAX_PENDING: i64 = 200;

#[derive(Deserialize)]
pub struct PairStartInput {
    #[serde(default)]
    model: String,
}

#[derive(Serialize)]
pub struct PairStartOutput {
    /// Shown on the screen for the administrator to type.
    code: String,
    /// Known only to the player; becomes its credential once accepted.
    secret: String,
    expires_in_ms: i64,
}

pub async fn pair_start(
    State(app): State<Ctx>,
    ClientIp(ip): ClientIp,
    Input(input): Input<PairStartInput>,
) -> ApiResult<(StatusCode, Json<PairStartOutput>)> {
    app.limits.check(Limit::PairStart, ip)?;
    let model = clean_label(&input.model, 100).unwrap_or_else(|| "Unknown device".into());
    let secret = secret();
    let hash = sha256_hex(secret.as_bytes());
    let code = app
        .db
        .call(move |c| {
            let now = now_ms();
            c.execute("DELETE FROM pairings WHERE expires_at <= ?1", [now])?;
            let pending: i64 = c.query_row("SELECT count(*) FROM pairings", [], |r| r.get(0))?;
            if pending >= MAX_PENDING {
                return Err(ApiError::too_many(60));
            }
            loop {
                let code = pairing_code();
                match c.execute(
                    "INSERT INTO pairings (secret_hash, code, model, expires_at) VALUES (?1, ?2, ?3, ?4)",
                    params![hash, code, model, now + PAIRING_MS],
                ) {
                    Ok(_) => return Ok(code),
                    Err(e) if is_unique_violation(&e) => {}
                    Err(e) => return Err(e.into()),
                }
            }
        })
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(PairStartOutput {
            code,
            secret,
            expires_in_ms: PAIRING_MS,
        }),
    ))
}

#[derive(Deserialize)]
pub struct PairPollInput {
    secret: String,
}

pub async fn pair_poll(
    State(app): State<Ctx>,
    ClientIp(ip): ClientIp,
    Input(input): Input<PairPollInput>,
) -> ApiResult<Json<serde_json::Value>> {
    app.limits.check(Limit::PairPoll, ip)?;
    let hash = sha256_hex(input.secret.as_bytes());
    app.db
        .call(move |c| {
            let device: Option<(i64, String)> = c
                .query_row(
                    "SELECT id, name FROM devices WHERE token_hash = ?1",
                    [&hash],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((id, name)) = device {
                return Ok(Json(
                    json!({ "status": "paired", "device_id": id, "name": name }),
                ));
            }
            let pending: bool = c.query_row(
                "SELECT EXISTS (SELECT 1 FROM pairings WHERE secret_hash = ?1 AND expires_at > ?2)",
                params![hash, now_ms()],
                |r| r.get(0),
            )?;
            Ok(Json(
                json!({ "status": if pending { "pending" } else { "expired" } }),
            ))
        })
        .await
}

// ---- Manifest ------------------------------------------------------------

/// Everything a player needs to run on its own.
#[derive(Debug, Serialize)]
pub struct Content {
    device: DeviceInfo,
    pub default_playlist: Option<i64>,
    playlists: Vec<ContentPlaylist>,
    pub schedules: Vec<Schedule>,
    media: Vec<ContentMedia>,
    /// The APK that the player should be running.
    #[serde(skip_serializing_if = "Option::is_none")]
    app: Option<AppOffer>,
}

#[derive(Debug, Serialize)]
struct AppOffer {
    sha256: String,
    size: i64,
}

#[derive(Debug, Serialize)]
struct DeviceInfo {
    id: i64,
    name: String,
    timezone: String,
    rotation: i64,
    volume: i64,
    /// The player asks for it before it opens its menu.
    #[serde(skip_serializing_if = "Option::is_none")]
    menu_pin: Option<String>,
}

#[derive(Debug, Serialize)]
struct ContentPlaylist {
    id: i64,
    name: String,
    items: Vec<ContentItem>,
}

#[derive(Debug, Serialize)]
struct ContentItem {
    media_id: i64,
    duration_ms: Option<i64>,
    fit: Fit,
}

#[derive(Debug, Serialize)]
struct ContentMedia {
    id: i64,
    name: String,
    kind: String,
    mime: String,
    size: i64,
    sha256: String,
}

/// The playlists a device may use; also decides which media it may download.
fn device_playlists() -> String {
    format!(
        "SELECT coalesce(d.default_playlist_id,
            (SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'default_playlist_id')) AS id
         FROM devices d WHERE d.id = ?1
         UNION
         SELECT s.playlist_id FROM schedules s WHERE s.enabled AND {APPLIES}"
    )
}

impl Content {
    /// Returns `None` if the device does not exist.
    pub fn load(conn: &Connection, device_id: i64) -> ApiResult<Option<Self>> {
        let settings = settings::load(conn)?;
        let row = conn
            .prepare_cached(
                "SELECT name, timezone, default_playlist_id, rotation, volume FROM devices WHERE id = ?1",
            )?
            .query_row([device_id], |r| {
                Ok((
                    DeviceInfo {
                        id: device_id,
                        name: r.get(0)?,
                        timezone: r.get::<_, Option<_>>(1)?.unwrap_or(settings.timezone),
                        rotation: r.get(3)?,
                        volume: r.get(4)?,
                        menu_pin: settings.menu_pin,
                    },
                    r.get::<_, Option<i64>>(2)?,
                ))
            })
            .optional()?;
        let Some((device, own_default)) = row else {
            return Ok(None);
        };

        let schedules = conn
            .prepare_cached(
                &format!(
                    "SELECT id, playlist_id, priority, rule FROM schedules s WHERE enabled AND {APPLIES} ORDER BY id"
                ),
            )?
            .query_map([device_id], |r| {
                Ok(Schedule {
                    id: r.get(0)?,
                    playlist_id: r.get(1)?,
                    priority: r.get(2)?,
                    rule: parse_rule(3, &r.get::<_, String>(3)?)?,
                })
            })?
            .collect::<Result<_, _>>()?;

        let mut playlists: Vec<ContentPlaylist> = conn
            .prepare_cached(&format!(
                "SELECT id, name FROM playlists WHERE id IN ({}) ORDER BY id",
                device_playlists()
            ))?
            .query_map([device_id], |r| {
                Ok(ContentPlaylist {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    items: Vec::new(),
                })
            })?
            .collect::<Result<_, _>>()?;
        let mut media_ids = BTreeSet::new();
        for playlist in &mut playlists {
            playlist.items = conn
                .prepare_cached(
                    "SELECT media_id, duration_ms, fit FROM playlist_items WHERE playlist_id = ?1 ORDER BY position",
                )?
                .query_map([playlist.id], |r| {
                    Ok(ContentItem {
                        media_id: r.get(0)?,
                        duration_ms: r.get(1)?,
                        fit: Fit::from_db(&r.get::<_, String>(2)?),
                    })
                })?
                .collect::<Result<_, _>>()?;
            media_ids.extend(playlist.items.iter().map(|i| i.media_id));
        }
        let mut find_media = conn
            .prepare_cached("SELECT id, name, kind, mime, size, sha256 FROM media WHERE id = ?1")?;
        let media = media_ids
            .iter()
            .map(|id| {
                find_media.query_row([id], |r| {
                    Ok(ContentMedia {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        kind: r.get(2)?,
                        mime: r.get(3)?,
                        size: r.get(4)?,
                        sha256: r.get(5)?,
                    })
                })
            })
            .collect::<Result<_, _>>()?;

        Ok(Some(Self {
            device,
            default_playlist: own_default.or(settings.default_playlist_id),
            playlists,
            schedules,
            media,
            app: player_app::load(conn)?.map(|app| AppOffer {
                sha256: app.sha256,
                size: app.size,
            }),
        }))
    }

    pub fn timezone(&self) -> &str {
        &self.device.timezone
    }

    pub fn is_playable(&self, playlist: i64) -> bool {
        self.playlists
            .iter()
            .any(|p| p.id == playlist && !p.items.is_empty())
    }

    /// Identifies this exact content; used as the ETag.
    pub fn revision(&self) -> String {
        let json = serde_json::to_vec(self).expect("the content is serialisable");
        sha256_hex(&json)[..32].to_owned()
    }
}

#[derive(Deserialize)]
pub struct ManifestQuery {
    /// Seconds to hold the request while nothing has changed.
    #[serde(default)]
    wait: u64,
}

/// Returns the content for the player, or 304 if it has it already. With
/// `wait`, the answer is delayed until something changes, so that updates
/// arrive at once without frequent polling.
pub async fn manifest(
    State(app): State<Ctx>,
    device: Device,
    Query(query): Query<ManifestQuery>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let known = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim_matches('"').to_owned());
    let deadline = Instant::now() + Duration::from_secs(query.wait.min(55));
    let mut changes = app.watch_changes();
    let mut stopping = app.stopping.subscribe();
    loop {
        changes.mark_unchanged();
        let token_hash = device.token_hash.clone();
        let id = device.id;
        let content = app
            .db
            .call(move |c| {
                // The credential may have been withdrawn while we were waiting.
                let valid: bool = c
                    .prepare_cached(
                        "SELECT EXISTS (SELECT 1 FROM devices WHERE id = ?1 AND token_hash = ?2)",
                    )?
                    .query_row(params![id, &*token_hash], |r| r.get(0))?;
                if !valid {
                    return Err(device_revoked());
                }
                Content::load(c, id)?.ok_or_else(device_revoked)
            })
            .await?;
        let revision = content.revision();
        let etag = format!("\"{revision}\"");
        if known.as_deref() != Some(&revision) {
            return Ok(([(header::ETAG, etag)], Json(content)).into_response());
        }
        let unchanged = || (StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response();
        tokio::select! {
            _ = changes.changed() => {}
            _ = tokio::time::sleep_until(deadline) => return Ok(unchanged()),
            _ = stopping.wait_for(|s| *s) => return Ok(unchanged()),
        }
    }
}

/// A media file, only if it belongs to the content of this device.
pub async fn media(
    State(app): State<Ctx>,
    device: Device,
    Id(id): Id,
    request: Request,
) -> ApiResult<Response> {
    let (sha256, mime): (String, String) = app
        .db
        .call(move |c| {
            c.prepare_cached(&format!(
                "SELECT m.sha256, m.mime FROM media m WHERE m.id = ?2 AND EXISTS (
                     SELECT 1 FROM playlist_items i WHERE i.media_id = m.id AND i.playlist_id IN ({}))",
                device_playlists()
            ))?
            .query_row([device.id, id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?
            .ok_or_else(|| ApiError::not_found("file"))
        })
        .await?;
    Ok(serve_file(&app, &sha256, &mime, request).await)
}

// ---- Status reports ------------------------------------------------------

const MAX_EVENTS: usize = 200;

/// What a player reports about itself. Unknown fields are ignored.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Status {
    pub app_version: String,
    pub os_version: String,
    /// Revision of the content that is active on the display.
    pub revision: Option<String>,
    pub playback: Playback,
    pub playlist_id: Option<i64>,
    pub schedule_id: Option<i64>,
    pub media_id: Option<i64>,
    pub cache_bytes: i64,
    pub free_bytes: i64,
    /// Bytes still to be downloaded before new content becomes active.
    pub pending_bytes: i64,
    pub sync_error: Option<String>,
    /// SHA-256 of the installed APK.
    #[serde(default)]
    pub app_sha256: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Playback {
    Playing,
    /// Nothing is assigned or scheduled.
    Idle,
    /// Content is assigned but cannot be played.
    Error,
}

#[derive(Deserialize)]
pub struct StatusInput {
    #[serde(flatten)]
    status: Status,
    clock_ms: i64,
    #[serde(default)]
    events: Vec<EventInput>,
}

#[derive(Deserialize)]
struct EventInput {
    at: i64,
    code: String,
    message: String,
}

pub(crate) fn shorten(text: &str, max: usize) -> String {
    text.chars().filter(|c| !c.is_control()).take(max).collect()
}

pub async fn status(
    State(app): State<Ctx>,
    device: Device,
    Input(input): Input<StatusInput>,
) -> ApiResult<StatusCode> {
    let now = now_ms();
    let mut status = input.status;
    status.app_version = shorten(&status.app_version, 40);
    status.os_version = shorten(&status.os_version, 80);
    status.revision = status.revision.map(|r| shorten(&r, 64));
    status.sync_error = status.sync_error.map(|e| shorten(&e, 300));
    status.app_sha256 = status.app_sha256.map(|h| shorten(&h, 64));
    let json = serde_json::to_string(&status).map_err(ApiError::internal)?;
    app.db
        .call(move |conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "UPDATE devices SET status = ?2, last_seen_at = ?3, clock_skew_ms = ?4 WHERE id = ?1",
                params![device.id, json, now, input.clock_ms.saturating_sub(now)],
            )?;
            for event in input.events.iter().take(50) {
                tx.execute(
                    "INSERT INTO device_events (device_id, at, code, message) VALUES (?1, ?2, ?3, ?4)",
                    params![device.id, event.at, shorten(&event.code, 40), shorten(&event.message, 500)],
                )?;
            }
            if !input.events.is_empty() {
                tx.execute(
                    "DELETE FROM device_events WHERE device_id = ?1 AND id NOT IN
                     (SELECT id FROM device_events WHERE device_id = ?1 ORDER BY id DESC LIMIT ?2)",
                    params![device.id, MAX_EVENTS as i64],
                )?;
            }
            tx.commit()?;
            Ok(StatusCode::NO_CONTENT)
        })
        .await
}
