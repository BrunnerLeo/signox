//! The APK that the players install by themselves. The CMS stores one file,
//! names it by its SHA-256 and offers it to one pilot or all displays. Android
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
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::{
    app::Ctx,
    auth::{Admin, Device},
    error::{ApiError, ApiResult, Input},
    media::{receive, serve},
    util::{clean_label, is_hex_256, now_ms},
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
    #[serde(default)]
    pilot_device_id: Option<i64>,
}

impl PlayerApp {
    pub fn applies_to(&self, id: i64) -> bool {
        self.pilot_device_id.is_none_or(|pilot| pilot == id)
    }

    fn revision(&self) -> String {
        // Changes only when the offer changes, not on each status report.
        format!(
            "{}.{}.{}",
            self.sha256,
            self.uploaded_at,
            self.pilot_device_id.unwrap_or(0)
        )
    }

    fn save(&self, conn: &Connection) -> ApiResult<()> {
        let json = serde_json::to_string(self).map_err(ApiError::internal)?;
        conn.execute(
            "INSERT INTO settings VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [KEY, &json],
        )?;
        Ok(())
    }
}

pub fn load(conn: &Connection) -> rusqlite::Result<Option<PlayerApp>> {
    Ok(conn
        .prepare_cached("SELECT value FROM settings WHERE key = ?1")?
        .query_row([KEY], |r| r.get::<_, String>(0))
        .optional()?
        .and_then(|json| serde_json::from_str::<PlayerApp>(&json).ok())
        .filter(|offer| is_hex_256(&offer.sha256) && offer.size > 0))
}

#[derive(Serialize)]
struct Target {
    id: i64,
    name: String,
    version: Option<String>,
    installed: bool,
}

#[derive(Serialize)]
pub struct Overview {
    #[serde(flatten)]
    app: PlayerApp,
    revision: String,
    /// Only displays eligible for this offer.
    displays: usize,
    installed: usize,
    targets: Vec<Target>,
}

fn overview(conn: &Connection) -> ApiResult<Option<Overview>> {
    let Some(app) = load(conn)? else {
        return Ok(None);
    };
    let targets = conn
        .prepare_cached(
            "SELECT id, name, json_extract(status, '$.app_version'),
                json_extract(status, '$.app_sha256') IS ?1
         FROM devices WHERE token_hash IS NOT NULL AND (?2 IS NULL OR id = ?2)
         ORDER BY name COLLATE NOCASE, id",
        )?
        .query_map(params![app.sha256, app.pilot_device_id], |r| {
            Ok(Target {
                id: r.get(0)?,
                name: r.get(1)?,
                version: r.get(2)?,
                installed: r.get(3)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Some(Overview {
        revision: app.revision(),
        app,
        displays: targets.len(),
        installed: targets.iter().filter(|t| t.installed).count(),
        targets,
    }))
}

pub async fn show(State(app): State<Ctx>, _: Admin) -> ApiResult<Json<Option<Overview>>> {
    app.db.call(|c| Ok(Json(overview(c)?))).await
}

/// Check the ZIP structure with bounded memory. Never unpack uploads, trust
/// paths from the archive or expand compressed data on the server. Android
/// remains the authority for package identity, signing key and version.
fn looks_like_apk(path: &Path) -> std::io::Result<bool> {
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let mut magic = [0; 4];
    if len < 4 {
        return Ok(false);
    }
    file.read_exact(&mut magic)?;
    if magic != *b"PK\x03\x04" {
        return Ok(false);
    }
    Ok(check_directory(file, len).unwrap_or(false))
}

fn check_directory(file: std::fs::File, len: u64) -> Result<bool, rawzip::Error> {
    use rawzip::{CompressionMethod, RECOMMENDED_BUFFER_SIZE, ZipArchive};
    let mut buffer = vec![0; RECOMMENDED_BUFFER_SIZE];
    let mut header = vec![0; RECOMMENDED_BUFFER_SIZE];
    let zip = ZipArchive::from_file(file, &mut buffer)?;
    if zip.end_offset() != len || !(2..=65535).contains(&zip.entries_hint()) {
        return Ok(false);
    }
    let mut entries = zip.entries(&mut buffer);
    let mut count = 0;
    let mut manifest = false;
    let mut dex = false;
    while let Some(entry) = entries.next_entry()? {
        count += 1;
        if count > zip.entries_hint() {
            return Ok(false);
        }
        let name = entry.file_path().as_bytes();
        let found = match name {
            b"AndroidManifest.xml" => &mut manifest,
            b"classes.dex" => &mut dex,
            _ => continue,
        };
        let data = zip.get_entry(entry.wayfinder())?;
        let local = data.local_header(&mut header)?;
        if *found
            || entry.flags().is_encrypted()
            || local.flags().is_encrypted()
            || !matches!(
                entry.compression_method(),
                CompressionMethod::DEFLATE | CompressionMethod::STORE
            )
            || local.compression_method() != entry.compression_method()
            || local.file_path().as_bytes() != name
            || entry.compressed_size_hint() == 0
            || entry.uncompressed_size_hint() == 0
            || data.compressed_data_range().1 > zip.directory_offset()
        {
            return Ok(false);
        }
        *found = true;
    }
    Ok(manifest && dex && count == zip.entries_hint())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UploadQuery {
    name: String,
    pilot_device_id: Option<i64>,
    expected: Option<String>,
}

fn changed() -> ApiError {
    ApiError::conflict(
        "offer_changed",
        "The offered app changed. Check the current offer and try again.",
    )
}

fn current(conn: &Connection, expected: Option<String>) -> ApiResult<Option<PlayerApp>> {
    let old = load(conn)?;
    if let Some(expected) = expected
        && expected
            != old
                .as_ref()
                .map(PlayerApp::revision)
                .as_deref()
                .unwrap_or("none")
    {
        return Err(changed());
    }
    Ok(old)
}

pub async fn upload(
    State(app): State<Ctx>,
    admin: Admin,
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
        .change(admin, "Offered player update", query.pilot_device_id, move |conn| {
            let old = current(conn, query.expected)?;
            if let Some(id) = query.pilot_device_id
                && !conn.query_row(
                    "SELECT EXISTS (SELECT 1 FROM devices WHERE id = ?1 AND token_hash IS NOT NULL)",
                    [id], |r| r.get::<_, bool>(0))? {
                return Err(ApiError::invalid("pilot_device_id", "Choose a paired display."));
            }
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
                pilot_device_id: query.pilot_device_id,
            };
            value.save(conn)?;
            if let Some(old) = old.filter(|old| old.sha256 != sha256) {
                let _ = std::fs::remove_file(state.player_app_path(&old.sha256));
            }
            overview(conn)
        })
        .await?;
    app.changed();
    Ok(Json(saved))
}

#[derive(Deserialize)]
pub struct Promote {
    revision: String,
}

/// Widen the existing offer only after that exact file was reported installed.
pub async fn promote(
    State(app): State<Ctx>,
    admin: Admin,
    Input(input): Input<Promote>,
) -> ApiResult<Json<Option<Overview>>> {
    let saved = app
        .db
        .change(admin, "Offered update to all displays", None, move |conn| {
            let mut offer = overview(conn)?.ok_or_else(changed)?;
            if offer.revision != input.revision || offer.app.pilot_device_id.is_none() {
                return Err(changed());
            }
            if offer.installed != 1 {
                return Err(ApiError::conflict(
                    "pilot_not_ready",
                    "Wait for the test display to report that it has installed this build.",
                ));
            }
            offer.app.pilot_device_id = None;
            offer.app.save(conn)?;
            overview(conn)
        })
        .await?;
    app.changed();
    Ok(Json(saved))
}

#[derive(Deserialize)]
pub struct RemoveQuery {
    expected: Option<String>,
}

/// Stops offering the file. Displays keep what they have installed.
pub async fn remove(
    State(app): State<Ctx>,
    admin: Admin,
    Query(query): Query<RemoveQuery>,
) -> ApiResult<StatusCode> {
    let state = app.clone();
    app.db
        .change(admin, "Stopped player update", None, move |conn| {
            if let Some(old) = current(conn, query.expected)? {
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
            Ok(load(c)?.filter(|offer| offer.applies_to(device.id)))
        })
        .await?
        .ok_or_else(|| ApiError::not_found("file"))?;
    serve(app.player_app_path(&offered.sha256), MIME, request, None).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_entry_names_inside_a_file_are_not_an_apk() {
        let dir = std::env::temp_dir().join(format!("signox-apk-{}", crate::util::secret()));
        std::fs::create_dir(&dir).unwrap();
        let check = |data: Vec<u8>| {
            let path = dir.join("file");
            std::fs::write(&path, data).unwrap();
            looks_like_apk(&path).unwrap()
        };
        let mut apk = b"PK\x03\x04".to_vec();
        apk.resize(256 * 1024 - 5, 0);
        apk.extend_from_slice(b"classes.dex");
        apk.resize(2 * 256 * 1024 - 50, 0);
        apk.extend_from_slice(b"AndroidManifest.xml");
        assert!(!check(apk.clone()));
        assert!(!check(apk[1..].to_vec()));
        assert!(!check(b"PK\x03\x04 AndroidManifest.xml".to_vec()));
        assert!(!check(Vec::new()));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
