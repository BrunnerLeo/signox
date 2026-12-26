//! Management of displays by the administrator.

use std::collections::{BTreeMap, BTreeSet};

use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use signox_core::{Segment, resolve, time_zone, timeline as build_timeline};

use crate::{
    app::{App, Ctx},
    auth::Admin,
    device_api::{Content, Status},
    error::{ApiError, ApiResult, Id, Input},
    playlists, schedules, settings,
    util::{clean_label, now_ms},
};

/// Players make contact at least every 60 seconds, so this tolerates one
/// missed report.
pub(crate) const ONLINE_MS: i64 = 100_000;

#[derive(Serialize)]
struct Preview {
    id: i64,
    kind: String,
    has_thumbnail: bool,
}

#[derive(Serialize)]
pub struct Device {
    revision: String,
    id: i64,
    name: String,
    model: String,
    paired: bool,
    online: bool,
    last_seen_at: Option<i64>,
    /// `None` means the default from the settings applies.
    timezone: Option<String>,
    default_playlist_id: Option<i64>,
    rotation: i64,
    volume: i64,
    /// How far the clock of the display is ahead of the server.
    clock_skew_ms: Option<i64>,
    /// The last report from the display.
    status: Option<Status>,
    /// Just enough to draw this screen without polling the full library.
    preview: Option<Preview>,
    /// The display has downloaded and activated the current content.
    in_sync: bool,
    /// What the display should be showing right now.
    expected_playlist_id: Option<i64>,
    expected_schedule_id: Option<i64>,
}

const SELECT: &str =
    "SELECT id, name, model, token_hash IS NOT NULL, last_seen_at, timezone, default_playlist_id,
    rotation, volume, clock_skew_ms, status FROM devices";

fn from_row(r: &Row) -> rusqlite::Result<Device> {
    let mut device = Device {
        revision: String::new(),
        id: r.get(0)?,
        name: r.get(1)?,
        model: r.get(2)?,
        paired: r.get(3)?,
        last_seen_at: r.get(4)?,
        timezone: r.get(5)?,
        default_playlist_id: r.get(6)?,
        rotation: r.get(7)?,
        volume: r.get(8)?,
        clock_skew_ms: r.get(9)?,
        status: r
            .get::<_, Option<String>>(10)?
            .and_then(|json| serde_json::from_str(&json).ok()),
        online: false,
        preview: None,
        in_sync: false,
        expected_playlist_id: None,
        expected_schedule_id: None,
    };
    device.revision = crate::util::edit_revision(&(
        device.id,
        &device.name,
        &device.timezone,
        device.default_playlist_id,
        device.rotation,
        device.volume,
    ))?;
    Ok(device)
}

/// Adds everything that is derived rather than stored.
fn complete(app: &App, conn: &Connection, mut device: Device) -> ApiResult<Device> {
    let now = now_ms();
    device.last_seen_at = device.last_seen_at.max(app.last_seen(device.id));
    device.online = device.paired && device.last_seen_at.is_some_and(|at| now - at < ONLINE_MS);
    if let Some(id) = device.status.as_ref().and_then(|s| s.media_id) {
        device.preview = conn
            .prepare_cached("SELECT kind, has_thumb FROM media WHERE id = ?1")?
            .query_row([id], |r| {
                Ok(Preview {
                    id,
                    kind: r.get(0)?,
                    has_thumbnail: r.get(1)?,
                })
            })
            .optional()?;
    }
    if let Some(content) = Content::load(conn, device.id)? {
        device.in_sync = device
            .status
            .as_ref()
            .is_some_and(|s| s.revision.as_deref() == Some(content.revision().as_str()));
        if let Some(tz) = time_zone(content.timezone()) {
            let r = resolve(
                &content.schedules,
                content.default_playlist,
                &tz,
                now,
                |id| content.is_playable(id),
            );
            device.expected_playlist_id = r.playlist_id;
            device.expected_schedule_id = r.schedule_id;
        }
    }
    Ok(device)
}

fn stored(conn: &Connection, id: i64) -> ApiResult<Device> {
    conn.prepare_cached(&format!("{SELECT} WHERE id = ?1"))?
        .query_row([id], from_row)
        .optional()?
        .ok_or_else(|| ApiError::not_found("display"))
}

fn find(app: &App, conn: &Connection, id: i64) -> ApiResult<Device> {
    complete(app, conn, stored(conn, id)?)
}

pub async fn list(State(app): State<Ctx>, _: Admin) -> ApiResult<Json<Vec<Device>>> {
    let state = app.clone();
    app.db
        .call(move |c| {
            let devices: Vec<Device> = c
                .prepare_cached(&format!("{SELECT} ORDER BY name COLLATE NOCASE, id"))?
                .query_map([], from_row)?
                .collect::<Result<_, _>>()?;
            devices
                .into_iter()
                .map(|d| complete(&state, c, d))
                .collect::<ApiResult<Vec<_>>>()
                .map(Json)
        })
        .await
}

pub async fn show(State(app): State<Ctx>, _: Admin, Id(id): Id) -> ApiResult<Json<Device>> {
    let state = app.clone();
    app.db.call(move |c| find(&state, c, id).map(Json)).await
}

fn checked_name(name: &str) -> ApiResult<String> {
    clean_label(name, 100)
        .ok_or_else(|| ApiError::invalid("name", "Enter a name of up to 100 characters."))
}

#[derive(Deserialize)]
pub struct PairInput {
    code: String,
    /// Name for a new display.
    name: Option<String>,
    /// Existing display that gets this player as a replacement.
    device_id: Option<i64>,
}

/// Accepts the code shown on a screen. The secret that only that player knows
/// becomes its credential, so no credential is ever sent to a player.
pub async fn pair(
    State(app): State<Ctx>,
    admin: Admin,
    Input(input): Input<PairInput>,
) -> ApiResult<(StatusCode, Json<Device>)> {
    let code: String = input
        .code
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_uppercase();
    let state = app.clone();
    let device = app
        .db
        .change(admin, "Paired display", input.device_id, move |conn| {
            let tx = conn.transaction()?;
            let (secret_hash, model): (String, String) = tx
                .query_row(
                    "SELECT secret_hash, model FROM pairings WHERE code = ?1 AND expires_at > ?2",
                    params![code, now_ms()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
                .ok_or_else(|| {
                    ApiError::invalid("code", "This code is wrong or has expired. Check the code on the screen.")
                })?;
            let id = match input.device_id {
                Some(id) => {
                    let updated = tx.execute(
                        "UPDATE devices SET token_hash = ?2, model = ?3, status = NULL, last_seen_at = NULL,
                         clock_skew_ms = NULL, offline_alert_at = NULL WHERE id = ?1",
                        params![id, secret_hash, model],
                    )?;
                    if updated == 0 {
                        return Err(ApiError::not_found("display"));
                    }
                    id
                }
                None => {
                    let name = checked_name(input.name.as_deref().unwrap_or_default())?;
                    tx.execute(
                        "INSERT INTO devices (name, token_hash, model, created_at) VALUES (?1, ?2, ?3, ?4)",
                        params![name, secret_hash, model, now_ms()],
                    )?;
                    tx.last_insert_rowid()
                }
            };
            tx.execute("DELETE FROM pairings WHERE secret_hash = ?1", [secret_hash])?;
            tx.commit()?;
            state.forget_device(id);
            find(&state, conn, id)
        })
        .await?;
    app.changed();
    Ok((StatusCode::CREATED, Json(device)))
}

#[derive(Deserialize)]
pub struct DeviceInput {
    revision: Option<String>,
    name: String,
    timezone: Option<String>,
    default_playlist_id: Option<i64>,
    rotation: i64,
    volume: i64,
}

pub async fn update(
    State(app): State<Ctx>,
    admin: Admin,
    Id(id): Id,
    Input(input): Input<DeviceInput>,
) -> ApiResult<Json<Device>> {
    let name = checked_name(&input.name)?;
    if let Some(tz) = &input.timezone {
        settings::check_timezone(tz)?;
    }
    if ![0, 90, 180, 270].contains(&input.rotation) {
        return Err(ApiError::invalid(
            "rotation",
            "The rotation must be 0, 90, 180 or 270 degrees.",
        ));
    }
    if !(0..=100).contains(&input.volume) {
        return Err(ApiError::invalid(
            "volume",
            "The volume must be between 0 and 100.",
        ));
    }
    let state = app.clone();
    let device = app
        .db
        .change(admin, "Updated display", Some(id), move |c| {
            let tx = c.transaction()?;
            if let Some(expected) = &input.revision {
                crate::util::check_revision(expected, &stored(&tx, id)?.revision)?;
            }
            if let Some(playlist) = input.default_playlist_id {
                playlists::require(&tx, "default_playlist_id", playlist)?;
            }
            tx.execute(
                "UPDATE devices SET name = ?2, timezone = ?3, default_playlist_id = ?4, rotation = ?5, volume = ?6
                 WHERE id = ?1",
                params![id, name, input.timezone, input.default_playlist_id, input.rotation, input.volume],
            )?;
            tx.commit()?;
            find(&state, c, id)
        })
        .await?;
    app.changed();
    Ok(Json(device))
}

/// Deletes a display. Schedules that applied only to it are switched off, so
/// that they do not silently match nothing.
pub async fn remove(State(app): State<Ctx>, admin: Admin, Id(id): Id) -> ApiResult<StatusCode> {
    app.db
        .change(admin, "Removed display", Some(id), move |conn| {
            let tx = conn.transaction()?;
            if tx.execute("DELETE FROM devices WHERE id = ?1", [id])? == 0 {
                return Err(ApiError::not_found("display"));
            }
            schedules::disable_without_target(&tx)?;
            tx.commit()?;
            Ok(())
        })
        .await?;
    app.forget_device(id);
    app.changed();
    Ok(StatusCode::NO_CONTENT)
}

/// Withdraws the credential but keeps the display and its settings.
pub async fn revoke(State(app): State<Ctx>, admin: Admin, Id(id): Id) -> ApiResult<StatusCode> {
    app.db
        .change(
            admin,
            "Revoked display access",
            Some(id),
            move |c| match c.execute(
                "UPDATE devices SET token_hash = NULL, offline_alert_at = NULL WHERE id = ?1",
                [id],
            )? {
                0 => Err(ApiError::not_found("display")),
                _ => Ok(()),
            },
        )
        .await?;
    app.changed();
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub struct Event {
    id: i64,
    at: i64,
    code: String,
    message: String,
}

pub async fn events(State(app): State<Ctx>, _: Admin, Id(id): Id) -> ApiResult<Json<Vec<Event>>> {
    app.db
        .call(move |c| {
            let mut query = c.prepare_cached(
                "SELECT id, at, code, message FROM device_events WHERE device_id = ?1 ORDER BY id DESC LIMIT 100",
            )?;
            let rows = query.query_map([id], |r| {
                Ok(Event { id: r.get(0)?, at: r.get(1)?, code: r.get(2)?, message: r.get(3)? })
            })?;
            Ok(Json(rows.collect::<Result<_, _>>()?))
        })
        .await
}

#[derive(Deserialize)]
pub struct TimelineQuery {
    from: Option<i64>,
    #[serde(default = "two_days")]
    hours: i64,
}

fn two_days() -> i64 {
    48
}

#[derive(Clone, Serialize)]
pub struct Timeline {
    timezone: String,
    segments: Vec<Segment>,
}

/// What the display will show in the coming hours according to its schedules.
pub async fn timeline(
    State(app): State<Ctx>,
    _: Admin,
    Id(id): Id,
    Query(query): Query<TimelineQuery>,
) -> ApiResult<Json<Timeline>> {
    plans(app, Some(id), query)
        .await?
        .remove(&id)
        .map(Json)
        .ok_or_else(|| ApiError::not_found("display"))
}

/// One request and one common time origin for the entire display wall.
pub async fn timelines(
    State(app): State<Ctx>,
    _: Admin,
    Query(query): Query<TimelineQuery>,
) -> ApiResult<Json<BTreeMap<i64, Timeline>>> {
    Ok(Json(plans(app, None, query).await?))
}

#[derive(PartialOrd, Ord, PartialEq, Eq)]
struct PlanKey {
    timezone: String,
    default_playlist: Option<i64>,
    schedule_ids: Vec<i64>,
}

async fn plans(
    app: Ctx,
    only: Option<i64>,
    query: TimelineQuery,
) -> ApiResult<BTreeMap<i64, Timeline>> {
    if !(1..=24 * 31).contains(&query.hours) {
        return Err(ApiError::invalid(
            "hours",
            "Choose between 1 hour and 31 days.",
        ));
    }
    let from = query
        .from
        .unwrap_or_else(now_ms)
        .clamp(0, 4_102_444_800_000);
    // Bound expensive previews, leaving the rest of the blocking pool free
    // for the database, password checks and file streaming.
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let permit = SLOTS.acquire().await.map_err(ApiError::internal)?;
    let (audiences, rules, playable) = app
        .db
        .call(move |conn| {
            let defaults = settings::load(conn)?;
            let mut displays = conn.prepare_cached(
                "SELECT id, timezone, default_playlist_id FROM devices WHERE ?1 IS NULL OR id = ?1",
            )?;
            let mut applicable = conn.prepare_cached(&format!(
                "SELECT id FROM schedules s WHERE enabled AND {} ORDER BY id",
                schedules::APPLIES
            ))?;
            let mut audiences = BTreeMap::<PlanKey, Vec<i64>>::new();
            let mut rows = displays.query([only])?;
            while let Some(row) = rows.next()? {
                let id: i64 = row.get(0)?;
                let key = PlanKey {
                    timezone: row
                        .get::<_, Option<String>>(1)?
                        .unwrap_or_else(|| defaults.timezone.clone()),
                    default_playlist: row
                        .get::<_, Option<i64>>(2)?
                        .or(defaults.default_playlist_id),
                    schedule_ids: applicable
                        .query_map([id], |r| r.get(0))?
                        .collect::<Result<_, _>>()?,
                };
                audiences.entry(key).or_default().push(id);
            }
            let rules = conn
                .prepare_cached(
                    "SELECT id, playlist_id, priority, rule FROM schedules WHERE enabled",
                )?
                .query_map([], |r| {
                    let id = r.get(0)?;
                    Ok((
                        id,
                        signox_core::Schedule {
                            id,
                            playlist_id: r.get(1)?,
                            priority: r.get(2)?,
                            rule: schedules::parse_rule(3, &r.get::<_, String>(3)?)?,
                        },
                    ))
                })?
                .collect::<Result<BTreeMap<_, _>, _>>()?;
            let playable = conn
                .prepare_cached("SELECT DISTINCT playlist_id FROM playlist_items")?
                .query_map([], |r| r.get::<_, i64>(0))?
                .collect::<Result<BTreeSet<_>, _>>()?;
            Ok((audiences, rules, playable))
        })
        .await?;
    // Resolve each distinct plan once, outside SQLite and the HTTP workers.
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let mut result = BTreeMap::new();
        for (key, devices) in audiences {
            let tz = time_zone(&key.timezone)
                .ok_or_else(|| ApiError::internal("stored timezone is unknown"))?;
            let schedules: Vec<_> = key
                .schedule_ids
                .iter()
                .map(|id| rules[id].clone())
                .collect();
            let segments = build_timeline(
                &schedules,
                key.default_playlist,
                &tz,
                from,
                from + query.hours * 3_600_000,
                200,
                |id| playable.contains(&id),
            );
            let plan = Timeline {
                timezone: key.timezone,
                segments,
            };
            for id in devices {
                result.insert(id, plan.clone());
            }
        }
        Ok(result)
    })
    .await
    .map_err(ApiError::internal)?
}
