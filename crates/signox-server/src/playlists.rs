use axum::{Json, extract::State, http::StatusCode};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::{
    app::Ctx,
    auth::Admin,
    db::is_unique_violation,
    error::{ApiError, ApiResult, Id, Input},
    util::{clean_label, now_ms},
};

const MAX_ITEMS: usize = 500;
pub const DEFAULT_IMAGE_MS: i64 = 10_000;

#[derive(Serialize)]
pub struct Summary {
    id: i64,
    name: String,
    item_count: i64,
    /// Total running time; `None` if the length of a video is unknown.
    duration_ms: Option<i64>,
    updated_at: i64,
    /// Where the playlist is used: displays, schedules or the global default.
    used_by: Vec<String>,
    /// The first media, as a picture of the playlist.
    preview: Vec<i64>,
}

#[derive(Serialize)]
pub struct Playlist {
    revision: String,
    #[serde(flatten)]
    summary: Summary,
    items: Vec<Item>,
}

#[derive(Serialize)]
pub struct Item {
    media_id: i64,
    /// Display time of an image; `None` for videos, which play in full.
    duration_ms: Option<i64>,
    fit: Fit,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    /// Show the whole picture, with bars if the shape differs.
    Contain,
    /// Fill the screen and crop what does not fit.
    Cover,
}

impl Fit {
    pub fn as_str(self) -> &'static str {
        match self {
            Fit::Contain => "contain",
            Fit::Cover => "cover",
        }
    }

    pub fn from_db(text: &str) -> Self {
        if text == "cover" {
            Fit::Cover
        } else {
            Fit::Contain
        }
    }
}

const SELECT: &str = "SELECT p.id, p.name, p.updated_at,
    (SELECT count(*) FROM playlist_items i WHERE i.playlist_id = p.id),
    (SELECT CASE WHEN count(*) = count(coalesce(i.duration_ms, m.duration_ms)) THEN coalesce(sum(coalesce(i.duration_ms, m.duration_ms)), 0) END
       FROM playlist_items i JOIN media m ON m.id = i.media_id WHERE i.playlist_id = p.id),
    (SELECT json_group_array(label) FROM (
       SELECT 'Default for all displays' AS label FROM settings WHERE key = 'default_playlist_id' AND value = CAST(p.id AS TEXT)
       UNION ALL SELECT 'Display “' || d.name || '”' FROM devices d WHERE d.default_playlist_id = p.id
       UNION ALL SELECT 'Schedule “' || s.name || '”' FROM schedules s WHERE s.playlist_id = p.id)),
    (SELECT json_group_array(media_id) FROM (
       SELECT media_id FROM playlist_items i WHERE i.playlist_id = p.id ORDER BY i.position LIMIT 6))
    FROM playlists p";

fn from_row(r: &Row) -> rusqlite::Result<Summary> {
    Ok(Summary {
        id: r.get(0)?,
        name: r.get(1)?,
        updated_at: r.get(2)?,
        item_count: r.get(3)?,
        duration_ms: r.get(4)?,
        used_by: serde_json::from_str(&r.get::<_, String>(5)?).unwrap_or_default(),
        preview: serde_json::from_str(&r.get::<_, String>(6)?).unwrap_or_default(),
    })
}

fn find(conn: &Connection, id: i64) -> ApiResult<Playlist> {
    let summary = conn
        .prepare_cached(&format!("{SELECT} WHERE p.id = ?1"))?
        .query_row([id], from_row)
        .optional()?
        .ok_or_else(|| ApiError::not_found("playlist"))?;
    let mut query = conn.prepare_cached(
        "SELECT media_id, duration_ms, fit FROM playlist_items WHERE playlist_id = ?1 ORDER BY position",
    )?;
    let items = query
        .query_map([id], |r| {
            Ok(Item {
                media_id: r.get(0)?,
                duration_ms: r.get(1)?,
                fit: Fit::from_db(&r.get::<_, String>(2)?),
            })
        })?
        .collect::<Result<_, _>>()?;
    let revision = crate::util::edit_revision(&(id, &summary.name, &items))?;
    Ok(Playlist {
        revision,
        summary,
        items,
    })
}

/// Confirms that a playlist chosen in a form exists.
pub fn require(conn: &Connection, field: &'static str, id: i64) -> ApiResult<()> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM playlists WHERE id = ?1)",
        [id],
        |r| r.get(0),
    )?;
    if exists {
        Ok(())
    } else {
        Err(ApiError::invalid(field, "Choose an existing playlist."))
    }
}

pub async fn list(State(app): State<Ctx>, _: Admin) -> ApiResult<Json<Vec<Summary>>> {
    app.db
        .call(|c| {
            let mut query = c.prepare_cached(&format!("{SELECT} ORDER BY p.name"))?;
            Ok(Json(
                query.query_map([], from_row)?.collect::<Result<_, _>>()?,
            ))
        })
        .await
}

pub async fn show(State(app): State<Ctx>, _: Admin, Id(id): Id) -> ApiResult<Json<Playlist>> {
    app.db.call(move |c| Ok(Json(find(c, id)?))).await
}

#[derive(Deserialize)]
pub struct PlaylistInput {
    revision: Option<String>,
    name: String,
    #[serde(default)]
    items: Vec<ItemInput>,
}

#[derive(Deserialize)]
struct ItemInput {
    media_id: i64,
    duration_ms: Option<i64>,
    #[serde(default = "contain")]
    fit: Fit,
}

fn contain() -> Fit {
    Fit::Contain
}

impl PlaylistInput {
    fn checked_name(&self) -> ApiResult<String> {
        clean_label(&self.name, 100)
            .ok_or_else(|| ApiError::invalid("name", "Enter a name of up to 100 characters."))
    }

    fn save_items(&self, tx: &Transaction, id: i64) -> ApiResult<()> {
        if self.items.len() > MAX_ITEMS {
            return Err(ApiError::invalid(
                "items",
                format!("A playlist can have at most {MAX_ITEMS} items."),
            ));
        }
        tx.execute("DELETE FROM playlist_items WHERE playlist_id = ?1", [id])?;
        let mut insert = tx.prepare_cached(
            "INSERT INTO playlist_items (playlist_id, position, media_id, duration_ms, fit) VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for (position, item) in self.items.iter().enumerate() {
            let kind: Option<String> = tx
                .prepare_cached("SELECT kind FROM media WHERE id = ?1")?
                .query_row([item.media_id], |r| r.get(0))
                .optional()?;
            let duration = match kind.as_deref() {
                None => {
                    return Err(ApiError::invalid(
                        "items",
                        "One of the files no longer exists.",
                    ));
                }
                Some("image") => {
                    let ms = item.duration_ms.unwrap_or(DEFAULT_IMAGE_MS);
                    if !(1_000..=86_400_000).contains(&ms) {
                        return Err(ApiError::invalid(
                            "items",
                            "Images must be shown for at least 1 second and at most 24 hours.",
                        ));
                    }
                    Some(ms)
                }
                Some(_) => None,
            };
            insert.execute(params![
                id,
                position as i64,
                item.media_id,
                duration,
                item.fit.as_str()
            ])?;
        }
        Ok(())
    }
}

fn name_conflict(e: rusqlite::Error) -> ApiError {
    if is_unique_violation(&e) {
        ApiError::invalid("name", "Another playlist already has this name.")
    } else {
        e.into()
    }
}

pub async fn create(
    State(app): State<Ctx>,
    admin: Admin,
    Input(input): Input<PlaylistInput>,
) -> ApiResult<(StatusCode, Json<Playlist>)> {
    let name = input.checked_name()?;
    app.db
        .change(admin, "Created playlist", None, move |conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "INSERT INTO playlists (name, created_at, updated_at) VALUES (?1, ?2, ?2)",
                params![name, now_ms()],
            )
            .map_err(name_conflict)?;
            let id = tx.last_insert_rowid();
            input.save_items(&tx, id)?;
            tx.commit()?;
            Ok((StatusCode::CREATED, Json(find(conn, id)?)))
        })
        .await
}

pub async fn update(
    State(app): State<Ctx>,
    admin: Admin,
    Id(id): Id,
    Input(input): Input<PlaylistInput>,
) -> ApiResult<Json<Playlist>> {
    let name = input.checked_name()?;
    let playlist = app
        .db
        .change(admin, "Updated playlist", Some(id), move |conn| {
            let tx = conn.transaction()?;
            if let Some(expected) = &input.revision {
                crate::util::check_revision(expected, &find(&tx, id)?.revision)?;
            }
            let updated = tx
                .execute(
                    "UPDATE playlists SET name = ?2, updated_at = ?3 WHERE id = ?1",
                    params![id, name, now_ms()],
                )
                .map_err(name_conflict)?;
            if updated == 0 {
                return Err(ApiError::not_found("playlist"));
            }
            input.save_items(&tx, id)?;
            tx.commit()?;
            find(conn, id)
        })
        .await?;
    app.changed();
    Ok(Json(playlist))
}

pub async fn remove(State(app): State<Ctx>, admin: Admin, Id(id): Id) -> ApiResult<StatusCode> {
    app.db
        .change(admin, "Removed playlist", Some(id), move |conn| {
            let used_by = find(conn, id)?.summary.used_by;
            if !used_by.is_empty() {
                return Err(ApiError::conflict(
                    "in_use",
                    format!("This playlist is still used by: {}.", used_by.join(", ")),
                ));
            }
            conn.execute("DELETE FROM playlists WHERE id = ?1", [id])?;
            Ok(StatusCode::NO_CONTENT)
        })
        .await
}
