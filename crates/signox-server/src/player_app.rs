//! The APK that the players install by themselves. The CMS stores one file,
//! names it by its SHA-256 and offers it in every manifest. Android itself
//! checks the signature, so only a build with the key of the installed app
//! can replace it.

use std::{io::Read, path::Path};

use axum::{
    Json,
    body::Body,
    extract::{Query, Request, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::{
    app::Ctx,
    auth::{Admin, Device},
    error::{ApiError, ApiResult},
    media::{receive, serve},
    util::{clean_label, now_ms},
};

const MIME: &str = "application/vnd.android.package-archive";
const MAX_BYTES: u64 = 200 * 1024 * 1024;
const KEY: &str = "player_app";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerApp {
    pub sha256: String,
    pub size: i64,
    name: String,
    uploaded_at: i64,
}

pub fn load(conn: &Connection) -> rusqlite::Result<Option<PlayerApp>> {
    Ok(conn
        .prepare_cached("SELECT value FROM settings WHERE key = ?1")?
        .query_row([KEY], |r| r.get::<_, String>(0))
        .optional()?
        .and_then(|json| serde_json::from_str(&json).ok()))
}

#[derive(Serialize)]
pub struct Overview {
    #[serde(flatten)]
    app: PlayerApp,
    /// Paired displays, and how many of them run exactly this file.
    displays: i64,
    installed: i64,
}

fn overview(conn: &Connection) -> ApiResult<Option<Overview>> {
    let Some(app) = load(conn)? else {
        return Ok(None);
    };
    let (displays, installed) = conn.query_row(
        "SELECT count(*), coalesce(sum(json_extract(status, '$.app_sha256') = ?1), 0)
         FROM devices WHERE token_hash IS NOT NULL",
        [&app.sha256],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(Some(Overview {
        app,
        displays,
        installed,
    }))
}

pub async fn show(State(app): State<Ctx>, _: Admin) -> ApiResult<Json<Option<Overview>>> {
    app.db.call(|c| Ok(Json(overview(c)?))).await
}

/// An APK is a ZIP archive with at least these two entries. Their names stand
/// uncompressed in the directory at the end of the file.
fn looks_like_apk(path: &Path) -> std::io::Result<bool> {
    const NAMES: [&[u8]; 2] = [b"AndroidManifest.xml", b"classes.dex"];
    let mut file = std::fs::File::open(path)?;
    let mut found = [false; 2];
    let mut buffer = vec![0; 256 * 1024];
    // The end of each block is read again, in case a name crosses the border.
    let overlap = 32;
    let mut kept = 0;
    let mut first = true;
    loop {
        let n = file.read(&mut buffer[kept..])?;
        if n == 0 {
            return Ok(found == [true; 2]);
        }
        let filled = kept + n;
        if first && !buffer[..filled].starts_with(b"PK\x03\x04") {
            return Ok(false);
        }
        first = false;
        for (name, found) in NAMES.iter().zip(&mut found) {
            *found |= buffer[..filled].windows(name.len()).any(|w| w == *name);
        }
        kept = filled.min(overlap);
        buffer.copy_within(filled - kept..filled, 0);
    }
}

#[derive(Deserialize)]
pub struct UploadQuery {
    name: String,
}

pub async fn upload(
    State(app): State<Ctx>,
    _: Admin,
    Query(query): Query<UploadQuery>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<Json<Option<Overview>>> {
    let name = clean_label(&query.name, 200)
        .ok_or_else(|| ApiError::invalid("name", "Enter a file name of up to 200 characters."))?;
    let (temp, size, sha256) = receive(&app, &headers, body, MAX_BYTES).await?;
    let path = temp.0.clone();
    let valid = tokio::task::spawn_blocking(move || looks_like_apk(&path))
        .await
        .map_err(ApiError::internal)??;
    if !valid {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "unsupported_media",
            "This file is not an Android app. Choose the APK of the Signox player.",
        ));
    }
    let state = app.clone();
    let saved = app
        .db
        .call(move |conn| {
            let old = load(conn)?;
            let target = state.player_app_path(&sha256);
            // In place before the database names it, as with media.
            std::fs::rename(&temp.0, &target)?;
            if let Some(dir) = target.parent() {
                std::fs::File::open(dir)?.sync_all()?;
            }
            let value = PlayerApp {
                sha256: sha256.clone(),
                size: size as i64,
                name,
                uploaded_at: now_ms(),
            };
            let json = serde_json::to_string(&value).map_err(ApiError::internal)?;
            conn.execute(
                "INSERT INTO settings VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                [KEY, &json],
            )?;
            if let Some(old) = old.filter(|old| old.sha256 != sha256) {
                let _ = std::fs::remove_file(state.player_app_path(&old.sha256));
            }
            overview(conn)
        })
        .await?;
    app.changed();
    Ok(Json(saved))
}

/// Stops offering the file. Displays keep what they have installed.
pub async fn remove(State(app): State<Ctx>, _: Admin) -> ApiResult<StatusCode> {
    let state = app.clone();
    app.db
        .call(move |conn| {
            if let Some(old) = load(conn)? {
                conn.execute("DELETE FROM settings WHERE key = ?1", [KEY])?;
                let _ = std::fs::remove_file(state.player_app_path(&old.sha256));
            }
            Ok(())
        })
        .await?;
    app.changed();
    Ok(StatusCode::NO_CONTENT)
}

/// The file for a paired player, with support for `Range`.
pub async fn download(
    State(app): State<Ctx>,
    device: Device,
    request: Request,
) -> ApiResult<Response> {
    let offered = app
        .db
        .call(move |c| {
            device.check(c)?;
            Ok(load(c)?)
        })
        .await?
        .ok_or_else(|| ApiError::not_found("file"))?;
    Ok(serve(app.player_app_path(&offered.sha256), MIME, request).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_the_structure_of_an_apk() {
        let dir = std::env::temp_dir().join(format!("signox-apk-{}", crate::util::secret()));
        std::fs::create_dir(&dir).unwrap();
        let check = |data: Vec<u8>| {
            let path = dir.join("file");
            std::fs::write(&path, data).unwrap();
            looks_like_apk(&path).unwrap()
        };
        let mut apk = b"PK\x03\x04".to_vec();
        // The names lie across the border between two blocks.
        apk.resize(256 * 1024 - 5, 0);
        apk.extend_from_slice(b"classes.dex");
        apk.resize(2 * 256 * 1024 - 50, 0);
        apk.extend_from_slice(b"AndroidManifest.xml");
        assert!(check(apk.clone()));
        assert!(!check(apk[1..].to_vec()));
        assert!(!check(b"PK\x03\x04 AndroidManifest.xml".to_vec()));
        assert!(!check(Vec::new()));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
