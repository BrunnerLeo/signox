use axum::{Json, extract::State};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::{
    app::Ctx,
    auth::Admin,
    error::{ApiError, ApiResult, Input},
    playlists,
};

/// Defaults for displays that do not set their own value.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub timezone: String,
    pub default_playlist_id: Option<i64>,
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
    Input(input): Input<Settings>,
) -> ApiResult<Json<Settings>> {
    check_timezone(&input.timezone)?;
    let saved = app
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            if let Some(id) = input.default_playlist_id {
                playlists::require(&tx, "default_playlist_id", id)?;
            }
            tx.execute(
                "DELETE FROM settings WHERE key IN ('timezone', 'default_playlist_id')",
                [],
            )?;
            tx.execute(
                "INSERT INTO settings VALUES ('timezone', ?1)",
                [&input.timezone],
            )?;
            if let Some(id) = input.default_playlist_id {
                tx.execute(
                    "INSERT INTO settings VALUES ('default_playlist_id', ?1)",
                    [id.to_string()],
                )?;
            }
            tx.commit()?;
            Ok(load(conn)?)
        })
        .await?;
    app.changed();
    Ok(Json(saved))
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
}

pub async fn overview(State(app): State<Ctx>, _: Admin) -> ApiResult<Json<Overview>> {
    let (free, total) = app.free_bytes()?;
    let max_upload_bytes = app.config.max_upload_bytes;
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
                    })
                },
            )?))
        })
        .await
}
