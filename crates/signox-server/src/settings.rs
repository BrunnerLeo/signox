use axum::{Json, extract::State, http::StatusCode};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::json;

use crate::{
    app::Ctx,
    auth::Admin,
    error::{ApiError, ApiResult, Input},
    playlists, webhook,
};

/// Defaults for displays that do not set their own value, and what applies to
/// the whole installation.
#[derive(Debug, Clone, Serialize)]
pub struct Settings {
    pub timezone: String,
    pub default_playlist_id: Option<i64>,
    /// Receives a message when a display stops making contact.
    pub alert_webhook_url: Option<String>,
    pub alert_after_minutes: i64,
    /// Digits that a player asks for before it opens its menu.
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

#[derive(Serialize)]
pub struct EditableSettings {
    revision: String,
    #[serde(flatten)]
    settings: Settings,
}

fn editable(conn: &Connection) -> ApiResult<EditableSettings> {
    let settings = load(conn)?;
    Ok(EditableSettings {
        revision: crate::util::edit_revision(&settings)?,
        settings,
    })
}

pub async fn show(State(app): State<Ctx>, _: Admin) -> ApiResult<Json<EditableSettings>> {
    app.db.call(|c| Ok(Json(editable(c)?))).await
}

/// What `PUT /api/settings` takes: every field is optional, and one that is
/// missing keeps its value. So a client that knows only some of the settings,
/// like the scripts written before alerts and the PIN existed, removes none.
#[derive(Debug, Deserialize)]
pub struct Change {
    revision: Option<String>,
    timezone: Option<String>,
    #[serde(default, deserialize_with = "given")]
    default_playlist_id: Option<Option<i64>>,
    #[serde(default, deserialize_with = "given")]
    alert_webhook_url: Option<Option<String>>,
    alert_after_minutes: Option<i64>,
    #[serde(default, deserialize_with = "given")]
    menu_pin: Option<Option<String>>,
}

/// Tells `null`, which removes a value, from a missing field, which keeps it.
fn given<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::deserialize(input).map(Some)
}

pub async fn update(
    State(app): State<Ctx>,
    admin: Admin,
    Input(change): Input<Change>,
) -> ApiResult<Json<EditableSettings>> {
    let saved = app
        .db
        .change(admin, "Updated settings", None, move |conn| {
            let tx = conn.transaction()?;
            let mut new = load(&tx)?;
            if let Some(expected) = &change.revision {
                crate::util::check_revision(expected, &crate::util::edit_revision(&new)?)?;
            }
            if let Some(timezone) = change.timezone {
                new.timezone = timezone;
            }
            if let Some(playlist) = change.default_playlist_id {
                new.default_playlist_id = playlist;
            }
            if let Some(url) = change.alert_webhook_url {
                new.alert_webhook_url = url
                    .map(|url| url.trim().to_owned())
                    .filter(|url| !url.is_empty());
            }
            if let Some(minutes) = change.alert_after_minutes {
                new.alert_after_minutes = minutes;
            }
            if let Some(pin) = change.menu_pin {
                new.menu_pin = pin.filter(|pin| !pin.is_empty());
            }

            check_timezone(&new.timezone)?;
            if let Some(id) = new.default_playlist_id {
                playlists::require(&tx, "default_playlist_id", id)?;
            }
            if new
                .alert_webhook_url
                .as_deref()
                .is_some_and(|url| !webhook::is_valid(url))
            {
                return Err(ApiError::invalid(
                    "alert_webhook_url",
                    "Enter an address that starts with https:// or http://.",
                ));
            }
            if new.menu_pin.as_deref().is_some_and(|pin| {
                !(4..=8).contains(&pin.len()) || !pin.bytes().all(|b| b.is_ascii_digit())
            }) {
                return Err(ApiError::invalid("menu_pin", "A PIN has 4 to 8 digits."));
            }
            // Displays report every minute, so anything shorter would be a false alarm.
            if !(2..=1440).contains(&new.alert_after_minutes) {
                return Err(ApiError::invalid(
                    "alert_after_minutes",
                    "Choose between 2 minutes and 24 hours (1440 minutes).",
                ));
            }

            let values = [
                ("timezone", Some(new.timezone)),
                (
                    "default_playlist_id",
                    new.default_playlist_id.map(|id| id.to_string()),
                ),
                ("alert_webhook_url", new.alert_webhook_url),
                ("menu_pin", new.menu_pin),
                (
                    "alert_after_minutes",
                    Some(new.alert_after_minutes.to_string()),
                ),
            ];
            for (key, value) in values {
                tx.execute("DELETE FROM settings WHERE key = ?1", [key])?;
                if let Some(value) = value {
                    tx.execute("INSERT INTO settings VALUES (?1, ?2)", [key, &value])?;
                }
            }
            tx.commit()?;
            editable(conn)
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
