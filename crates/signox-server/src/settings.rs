use axum::{Json, extract::State, http::StatusCode};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    app::Ctx,
    auth::Admin,
    error::{ApiError, ApiResult, Input},
    playlists, webhook,
};

/// Defaults for displays that do not set their own value, and what applies to
/// the whole installation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub timezone: String,
    pub default_playlist_id: Option<i64>,
    /// Receives a message when a display stops making contact.
    #[serde(default)]
    pub alert_webhook_url: Option<String>,
    #[serde(default = "five")]
    pub alert_after_minutes: i64,
    /// Digits that a player asks for before it opens its menu.
    #[serde(default)]
    pub menu_pin: Option<String>,
}

fn five() -> i64 {
    5
}

pub fn load(conn: &Connection) -> rusqlite::Result<Settings> {
    let get = |key: &str| -> rusqlite::Result<Option<String>> {
        conn.prepare_cached("SELECT value FROM settings WHERE key = ?1")?
            .query_row([key], |r| r.get(0))
            .optional()
    };
    Ok(Settings {
        timezone: get("timezone")?.unwrap_or_else(|| "UTC".into()),
        default_playlist_id: get("default_playlist_id")?.and_then(|v| v.parse().ok()),
        alert_webhook_url: get("alert_webhook_url")?,
        alert_after_minutes: get("alert_after_minutes")?
            .and_then(|v| v.parse().ok())
            .unwrap_or_else(five),
        menu_pin: get("menu_pin")?,
    })
}

pub fn check_timezone(name: &str) -> ApiResult<()> {
    signox_core::time_zone(name)
        .map(|_| ())
        .ok_or_else(|| ApiError::invalid("timezone", "Choose a timezone such as Europe/Berlin."))
}

pub async fn show(State(app): State<Ctx>, _: Admin) -> ApiResult<Json<Settings>> {
    app.db.call(|c| Ok(Json(load(c)?))).await
}

pub async fn update(
    State(app): State<Ctx>,
    _: Admin,
    Input(mut input): Input<Settings>,
) -> ApiResult<Json<Settings>> {
    check_timezone(&input.timezone)?;
    input.alert_webhook_url = input
        .alert_webhook_url
        .map(|url| url.trim().to_owned())
        .filter(|url| !url.is_empty());
    if input
        .alert_webhook_url
        .as_deref()
        .is_some_and(|url| !webhook::is_valid(url))
    {
        return Err(ApiError::invalid(
            "alert_webhook_url",
            "Enter an address that starts with https:// or http://.",
        ));
    }
    input.menu_pin = input.menu_pin.filter(|pin| !pin.is_empty());
    if input.menu_pin.as_deref().is_some_and(|pin| {
        !(4..=8).contains(&pin.len()) || !pin.bytes().all(|b| b.is_ascii_digit())
    }) {
        return Err(ApiError::invalid("menu_pin", "A PIN has 4 to 8 digits."));
    }
    // Displays report every minute, so anything shorter would be a false alarm.
    if !(2..=1440).contains(&input.alert_after_minutes) {
        return Err(ApiError::invalid(
            "alert_after_minutes",
            "Choose between 2 minutes and 24 hours (1440 minutes).",
        ));
    }
    let saved = app
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            if let Some(id) = input.default_playlist_id {
                playlists::require(&tx, "default_playlist_id", id)?;
            }
            let values = [
                ("timezone", Some(input.timezone)),
                (
                    "default_playlist_id",
                    input.default_playlist_id.map(|id| id.to_string()),
                ),
                ("alert_webhook_url", input.alert_webhook_url),
                ("menu_pin", input.menu_pin),
                (
                    "alert_after_minutes",
                    Some(input.alert_after_minutes.to_string()),
                ),
            ];
            for (key, value) in values {
                tx.execute("DELETE FROM settings WHERE key = ?1", [key])?;
                if let Some(value) = value {
                    tx.execute("INSERT INTO settings VALUES (?1, ?2)", [key, &value])?;
                }
            }
            tx.commit()?;
            Ok(load(conn)?)
        })
        .await?;
    app.changed();
    Ok(Json(saved))
}

/// Sends a message to the saved webhook, so that the administrator sees where
/// alerts arrive before one is needed.
pub async fn test_alert(State(app): State<Ctx>, _: Admin) -> ApiResult<StatusCode> {
    let url = app
        .db
        .call(|c| Ok(load(c)?.alert_webhook_url))
        .await?
        .ok_or_else(|| ApiError::invalid("alert_webhook_url", "Save a webhook address first."))?;
    let body = json!({ "event": "test", "text": "This is a test message from Signox." });
    webhook::post_json(&url, &body)
        .await
        .map_err(|problem| ApiError::new(StatusCode::BAD_GATEWAY, "webhook_failed", problem))?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub struct Overview {
    version: &'static str,
    media_count: i64,
    media_bytes: i64,
    playlist_count: i64,
    schedule_count: i64,
    storage_free_bytes: u64,
    storage_total_bytes: u64,
    max_upload_bytes: u64,
    /// Whether unsupported videos are converted on upload.
    converts_videos: bool,
}

pub async fn overview(State(app): State<Ctx>, _: Admin) -> ApiResult<Json<Overview>> {
    let (free, total) = app.free_bytes()?;
    let max_upload_bytes = app.config.max_upload_bytes;
    let converts_videos = app.config.ffmpeg.is_some();
    app.db
        .call(move |c| {
            Ok(Json(c.query_row(
                "SELECT (SELECT count(*) FROM media), (SELECT coalesce(sum(size), 0) FROM media),
                 (SELECT count(*) FROM playlists), (SELECT count(*) FROM schedules)",
                [],
                |r| {
                    Ok(Overview {
                        version: env!("CARGO_PKG_VERSION"),
                        media_count: r.get(0)?,
                        media_bytes: r.get(1)?,
                        playlist_count: r.get(2)?,
                        schedule_count: r.get(3)?,
                        storage_free_bytes: free,
                        storage_total_bytes: total,
                        max_upload_bytes,
                        converts_videos,
                    })
                },
            )?))
        })
        .await
}
