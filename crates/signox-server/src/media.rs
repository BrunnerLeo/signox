use std::{path::Path, time::Duration};

use axum::{
    Json,
    body::{Body, Bytes},
    extract::{Query, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncWriteExt, BufWriter};
use tokio_stream::StreamExt;
use tower::ServiceExt;
use tower_http::services::ServeFile;

use crate::{
    app::{App, Ctx},
    auth::Admin,
    convert,
    error::{ApiError, ApiResult, Id, Input},
    probe::{Probe, probe},
    util::{clean_label, hex, now_ms, secret},
};

const NAME_LEN: usize = 200;
const CHUNK_TIMEOUT: Duration = Duration::from_secs(60);
pub(crate) const MAX_THUMB_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct Media {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub mime: String,
    pub size: i64,
    pub sha256: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub duration_ms: Option<i64>,
    pub codec: Option<String>,
    pub has_thumbnail: bool,
    pub created_at: i64,
    /// Names of the playlists that contain this file.
    pub used_in: Vec<String>,
}

const SELECT: &str = "SELECT id, name, kind, mime, size, sha256, width, height, duration_ms, codec, has_thumb, created_at, \
    (SELECT json_group_array(name) FROM (SELECT DISTINCT p.name FROM playlist_items i JOIN playlists p ON p.id = i.playlist_id \
     WHERE i.media_id = media.id ORDER BY p.name)) FROM media";

fn from_row(r: &Row) -> rusqlite::Result<Media> {
    Ok(Media {
        id: r.get(0)?,
        name: r.get(1)?,
        kind: r.get(2)?,
        mime: r.get(3)?,
        size: r.get(4)?,
        sha256: r.get(5)?,
        width: r.get(6)?,
        height: r.get(7)?,
        duration_ms: r.get(8)?,
        codec: r.get(9)?,
        has_thumbnail: r.get(10)?,
        created_at: r.get(11)?,
        used_in: serde_json::from_str(&r.get::<_, String>(12)?).unwrap_or_default(),
    })
}

fn find(conn: &Connection, id: i64) -> ApiResult<Media> {
    conn.prepare_cached(&format!("{SELECT} WHERE id = ?1"))?
        .query_row([id], from_row)
        .optional()?
        .ok_or_else(|| ApiError::not_found("file"))
}

pub async fn list(State(app): State<Ctx>, _: Admin) -> ApiResult<Json<Vec<Media>>> {
    app.db
        .call(|c| {
            let mut query = c.prepare_cached(&format!("{SELECT} ORDER BY id DESC"))?;
            Ok(Json(
                query.query_map([], from_row)?.collect::<Result<_, _>>()?,
            ))
        })
        .await
}

#[derive(Deserialize)]
pub struct UploadQuery {
    name: String,
}

/// Deletes an unfinished upload when the request fails or is dropped.
pub(crate) struct TempFile(pub std::path::PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Writes a request body of at most `max` bytes to a temporary file, flushed
/// to disk. Returns the file, its size and its SHA-256.
pub(crate) async fn receive(
    app: &App,
    headers: &HeaderMap,
    body: Body,
    max: u64,
) -> ApiResult<(TempFile, u64, String)> {
    let too_large = || {
        ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
            format!("Files can have at most {} MB.", max / (1024 * 1024)),
        )
    };
    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
    if declared.is_some_and(|n| n > max) {
        return Err(too_large());
    }
    let reserve = app.config.min_free_bytes;
    let ensure_space = |needed: u64| {
        let free = app.free_bytes()?.0;
        if free < needed.saturating_add(reserve) {
            return Err(ApiError::new(
                StatusCode::INSUFFICIENT_STORAGE,
                "storage_full",
                "The server does not have enough free storage for this file.",
            ));
        }
        Ok((free - reserve).min(8 << 20))
    };
    let mut next_space_check = ensure_space(declared.unwrap_or(0))?;

    let temp = TempFile(app.config.data_dir.join("tmp").join(secret()));
    let mut file = BufWriter::with_capacity(256 * 1024, tokio::fs::File::create(&temp.0).await?);
    let mut hasher = Sha256::new();
    let mut size = 0u64;
    let mut stream = body.into_data_stream();
    loop {
        let chunk = match tokio::time::timeout(CHUNK_TIMEOUT, stream.next()).await {
            Ok(None) => break,
            Ok(Some(Ok(chunk))) => chunk,
            Ok(Some(Err(_))) | Err(_) => {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "upload_interrupted",
                    "The upload was interrupted. Try again.",
                ));
            }
        };
        size += chunk.len() as u64;
        if size > max {
            return Err(too_large());
        }
        if size > next_space_check {
            file.flush().await?;
            let before = size - chunk.len() as u64;
            next_space_check = before + ensure_space(chunk.len() as u64)?;
        }
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    file.into_inner().sync_all().await?;
    // Unknown-length and concurrent uploads can run out of space even if
    // the initial check succeeded. Do not publish a file inside the reserve.
    ensure_space(0)?;
    Ok((temp, size, hex(&hasher.finalize())))
}

/// Receives a file as the raw request body. It becomes visible only after it
/// has been completely received, checked and flushed to disk.
pub async fn upload(
    State(app): State<Ctx>,
    admin: Admin,
    Query(query): Query<UploadQuery>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<(StatusCode, Json<Uploaded>)> {
    let name = clean_label(&query.name, NAME_LEN)
        .ok_or_else(|| ApiError::invalid("name", "Enter a file name of up to 200 characters."))?;
    let (mut temp, mut size, mut sha256) =
        receive(&app, &headers, body, app.config.max_upload_bytes).await?;
    let unsupported = |message| {
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "unsupported_media",
            message,
        )
    };

    let path = temp.0.clone();
    let mut probed = tokio::task::spawn_blocking(move || probe(&path))
        .await
        .map_err(ApiError::internal)?;
    let mut converted = false;
    // Only a format that the players cannot show is a reason to convert. What
    // is damaged, cut off or too large stays refused, with its own message.
    if let (Err(problem), Some(ffmpeg)) = (&probed, &app.config.ffmpeg)
        && problem.other_format
    {
        let path = temp.0.clone();
        let format = tokio::task::spawn_blocking(move || convert::container(&path))
            .await
            .map_err(ApiError::internal)??;
        if let Some(format) = format {
            let result = TempFile(app.config.data_dir.join("tmp").join(secret()));
            convert::to_mp4(&app, ffmpeg, format, &temp.0, &result.0)
                .await
                .map_err(|mut error| {
                    if error.code == "unsupported_media" {
                        error.message = format!("{} {}", problem.message, error.message);
                    }
                    error
                })?;
            let path = result.0.clone();
            let checked = tokio::task::spawn_blocking(move || {
                let file = std::fs::File::open(&path)?;
                file.sync_all()?;
                let hash = hash_file(&path)?;
                Ok::<_, std::io::Error>((file.metadata()?.len(), hash, probe(&path)))
            })
            .await
            .map_err(ApiError::internal)??;
            (size, sha256, probed) = checked;
            temp = result;
            converted = true;
        }
    }
    let info = probed.map_err(|refusal| unsupported(refusal.message))?;

    let target = app.media_path(&sha256);
    // Verify an apparent duplicate off the database lock. Uploading the same
    // bytes again is also the repair path for a lost or corrupted file.
    let check = target.clone();
    let expected = sha256.clone();
    let damaged = tokio::task::spawn_blocking(move || -> std::io::Result<bool> {
        match std::fs::symlink_metadata(&check) {
            Ok(meta) => Ok(!meta.is_file() || meta.len() != size || hash_file(&check)? != expected),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    })
    .await
    .map_err(ApiError::internal)??;
    let media = app
        .db
        .change(admin, "Uploaded media", None, move |conn| {
            let tx = conn.transaction()?;
            let id = tx
                .query_row("SELECT id FROM media WHERE sha256 = ?1", [&sha256], |r| {
                    r.get(0)
                })
                .optional()?;
            let media = if let Some(id) = id {
                let existing = find(&tx, id)?;
                if !damaged && target.try_exists()? {
                    return Err(ApiError::conflict(
                        "duplicate_media",
                        format!(
                            "This file is already in the library as “{}”.",
                            existing.name
                        ),
                    ));
                }
                existing
            } else {
                insert(&tx, &name, size, &sha256, &info)?
            };
            publish(&temp, &target)?;
            tx.commit()?;
            Ok(media)
        })
        .await?;
    app.changed();
    Ok((StatusCode::CREATED, Json(Uploaded { media, converted })))
}

#[derive(Serialize)]
pub struct Uploaded {
    #[serde(flatten)]
    media: Media,
    /// The file was not playable and is stored as H.264 instead.
    converted: bool,
}

fn hash_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 256 * 1024];
    loop {
        let n = std::io::Read::read(&mut file, &mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

fn insert(
    conn: &Connection,
    name: &str,
    size: u64,
    sha256: &str,
    info: &Probe,
) -> ApiResult<Media> {
    conn.execute(
        "INSERT INTO media (name, kind, mime, size, sha256, width, height, duration_ms, codec, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            name, info.kind, info.mime, size as i64, sha256, info.width, info.height,
            info.duration_ms, info.codec, now_ms()
        ],
    )?;
    find(conn, conn.last_insert_rowid())
}

fn publish(temp: &TempFile, target: &Path) -> ApiResult<()> {
    // The file must be in place before the row is committed. A crash between
    // the two leaves an unreferenced file, never a row without a file.
    std::fs::rename(&temp.0, target)?;
    if let Some(dir) = target.parent() {
        std::fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct RenameInput {
    name: String,
}

pub async fn rename(
    State(app): State<Ctx>,
    admin: Admin,
    Id(id): Id,
    Input(input): Input<RenameInput>,
) -> ApiResult<Json<Media>> {
    let name = clean_label(&input.name, NAME_LEN)
        .ok_or_else(|| ApiError::invalid("name", "Enter a file name of up to 200 characters."))?;
    let updated = app
        .db
        .change(admin, "Renamed media", Some(id), move |c| {
            c.execute(
                "UPDATE media SET name = ?2 WHERE id = ?1",
                params![id, name],
            )?;
            Ok(Json(find(c, id)?))
        })
        .await?;
    app.changed();
    Ok(updated)
}

pub async fn remove(State(app): State<Ctx>, admin: Admin, Id(id): Id) -> ApiResult<StatusCode> {
    let state = app.clone();
    app.db
        .change(admin, "Removed media", Some(id), move |conn| {
            let media = find(conn, id)?;
            if !media.used_in.is_empty() {
                return Err(ApiError::conflict(
                    "in_use",
                    format!(
                        "Remove this file from these playlists first: {}.",
                        media.used_in.join(", ")
                    ),
                ));
            }
            conn.execute("DELETE FROM media WHERE id = ?1", [id])?;
            // Still inside the database lock, so an upload of the same content
            // cannot slip in between.
            for path in [state.media_path(&media.sha256), state.thumb_path(id)] {
                if let Err(e) = std::fs::remove_file(&path)
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    tracing::warn!(path = %path.display(), error = %e, "could not delete file");
                }
            }
            Ok(StatusCode::NO_CONTENT)
        })
        .await
}

/// Streams a media file with support for `Range` requests.
pub async fn serve_file(app: &App, sha256: &str, mime: &str, request: Request) -> Response {
    let mut response = serve(app.media_path(sha256), mime, request).await;
    // Only the media routes have immutable content behind a stable id.
    // The app offer can change at the same URL.
    if response.status().is_success() {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, max-age=31536000, immutable"),
        );
    }
    response
}

pub(crate) async fn serve(path: std::path::PathBuf, mime: &str, request: Request) -> Response {
    let mime = mime.parse().expect("stored types are valid");
    let service = ServeFile::new_with_mime(&path, &mime).with_buf_chunk_size(128 * 1024);
    let response = match service.oneshot(request).await {
        Ok(response) => response.map(Body::new),
        Err(never) => match never {},
    };
    if response.status() == StatusCode::NOT_FOUND {
        tracing::error!(path = %path.display(), "a file is missing from the data directory");
        return ApiError::new(
            StatusCode::NOT_FOUND,
            "file_missing",
            "The file is missing on the server. Upload it again.",
        )
        .into_response();
    }
    response
}

pub async fn content(
    State(app): State<Ctx>,
    _: Admin,
    Id(id): Id,
    request: Request,
) -> ApiResult<Response> {
    let media = app.db.call(move |c| find(c, id)).await?;
    Ok(serve_file(&app, &media.sha256, &media.mime, request).await)
}

pub async fn thumbnail(State(app): State<Ctx>, _: Admin, Id(id): Id) -> ApiResult<Response> {
    match tokio::fs::read(app.thumb_path(id)).await {
        Ok(data) => Ok((
            [
                (header::CONTENT_TYPE, "image/jpeg"),
                (header::CACHE_CONTROL, "private, max-age=86400"),
            ],
            data,
        )
            .into_response()),
        Err(_) => Err(ApiError::not_found("thumbnail")),
    }
}

pub(crate) fn valid_thumbnail(data: &[u8]) -> bool {
    data.len() <= MAX_THUMB_BYTES
        && data.starts_with(&[0xff, 0xd8, 0xff])
        && imagesize::blob_size(data).is_ok_and(|s| s.width <= 1024 && s.height <= 1024)
}

/// Stores the preview that the browser made during the upload. This keeps a
/// video decoder out of the server.
pub async fn set_thumbnail(
    State(app): State<Ctx>,
    admin: Admin,
    Id(id): Id,
    data: Bytes,
) -> ApiResult<StatusCode> {
    if !valid_thumbnail(&data) {
        return Err(ApiError::invalid(
            "thumbnail",
            "A thumbnail must be a JPEG of at most 1024×1024 pixels and 256 KB.",
        ));
    }
    let path = app.thumb_path(id);
    let temp = TempFile(app.config.data_dir.join("tmp").join(secret()));
    let mut file = tokio::fs::File::create_new(&temp.0).await?;
    file.write_all(&data).await?;
    file.sync_all().await?;
    drop(file);
    app.db
        .call(move |c| {
            admin.check(c)?;
            find(c, id)?;
            publish(&temp, &path)?;
            c.execute("UPDATE media SET has_thumb = 1 WHERE id = ?1", [id])?;
            Ok(StatusCode::NO_CONTENT)
        })
        .await
}
