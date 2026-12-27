//! Consistent backups of a running server, and restoration.
//!
//! A backup is a directory with `signox.db`, `media/`, `thumbs/` and `app/`.
//! Media are verified against their SHA-256 both when written and before a restore.

use std::{
    fs, io,
    io::Read,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use sha2::{Digest, Sha256};

mod restore;
pub(crate) use restore::recover;
pub use restore::{online_access, restore};

use crate::{
    app::lock_data_dir,
    db::Db,
    player_app::PlayerApp,
    util::{hex, is_hex_256, secret},
};

type Outcome<T> = Result<T, String>;
const ROTATING: &str = ".signox-rotation-v1";

fn sync(path: &Path) -> Outcome<()> {
    fs::File::open(path)
        .and_then(|f| f.sync_all())
        .map_err(at(path))
}

fn parent_of(target: &Path) -> &Path {
    target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

fn at<E: std::fmt::Display>(path: &Path) -> impl Fn(E) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

/// Hash a file while copying it, or in place for verify-backup.
fn copy_hashed(from: &Path, to: Option<PathBuf>, size: i64) -> Outcome<String> {
    if size < 1 || regular_file(from)? != size as u64 {
        return Err(format!("{} is damaged (wrong size)", from.display()));
    }
    let mut input = fs::File::open(from).map_err(at(from))?;
    let mut output = to
        .as_ref()
        .map(|p| fs::File::create(p).map_err(at(p)))
        .transpose()?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 256 * 1024];
    loop {
        let n = input.read(&mut buffer).map_err(at(from))?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
        if let (Some(out), Some(path)) = (&mut output, &to) {
            io::Write::write_all(out, &buffer[..n]).map_err(at(path))?;
        }
    }
    if let (Some(out), Some(path)) = (output, to) {
        out.sync_all().map_err(at(&path))?;
    }
    Ok(hex(&hasher.finalize()))
}

/// Refuse redirected paths and special files before opening any archive entry.
fn regular_file(path: &Path) -> Outcome<u64> {
    let meta = fs::symlink_metadata(path).map_err(at(path))?;
    if !meta.is_file() || path.parent().is_some_and(Path::is_symlink) {
        return Err(format!(
            "{} must be a regular file in the backup",
            path.display()
        ));
    }
    Ok(meta.len())
}

struct Asset {
    id: i64,
    hash: String,
    size: i64,
    has_thumb: bool,
}

fn contents(db: &Path) -> Outcome<Vec<Asset>> {
    regular_file(db)?;
    let read = || -> rusqlite::Result<_> {
        let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if !(1..=Db::VERSION).contains(&version) {
            return Ok(Err(format!(
                "{} has unsupported schema version {version}",
                db.display()
            )));
        }
        if !Db::matches_schema(&conn, version as usize)? {
            return Ok(Err(format!(
                "{} has an unexpected Signox schema",
                db.display()
            )));
        }
        if conn.prepare("PRAGMA foreign_key_check")?.exists([])? {
            return Ok(Err(format!("{} has broken references", db.display())));
        }
        let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        if check != "ok" {
            return Ok(Err(format!("{} is damaged: {check}", db.display())));
        }
        conn.prepare("SELECT id, sha256, size, has_thumb, kind, mime FROM media")?
            .query_map([], |r| {
                let kind: String = r.get(4)?;
                let mime: String = r.get(5)?;
                if crate::media::media_kind(&mime) != Some(kind.as_str()) {
                    return Err(rusqlite::Error::FromSqlConversionFailure(
                        5,
                        rusqlite::types::Type::Text,
                        "invalid stored content type".into(),
                    ));
                }
                Ok(Asset {
                    id: r.get(0)?,
                    hash: r.get(1)?,
                    size: r.get(2)?,
                    has_thumb: r.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()
            .map(Ok)
    };
    let list: Vec<Asset> = read().map_err(at(db))??;
    // Hashes become file names, so do not trust a tampered backup.
    if list.iter().any(|item| !is_hex_256(&item.hash)) {
        return Err(format!("{} contains invalid file names", db.display()));
    }
    Ok(list)
}

/// Check the archived database, media and player APK without restoring.
pub fn verify(backup: &Path) -> Outcome<usize> {
    process_files(backup, None, false)
}

/// A preview is only a convenience, so a lost or damaged one never decides
/// whether the content itself can be saved or restored.
fn thumbnail(path: &Path) -> Option<Vec<u8>> {
    let size = regular_file(path).ok()?;
    if size > crate::media::MAX_THUMB_BYTES as u64 {
        return None;
    }
    fs::read(path)
        .ok()
        .filter(|data| crate::media::valid_thumbnail(data))
}

/// `live` is the data directory of this installation, whose folders may be
/// links to another disk. In an archive a link could lead anywhere.
fn process_files(from: &Path, target: Option<&Path>, live: bool) -> Outcome<usize> {
    let folder = |name: &str| {
        let path = from.join(name);
        if live {
            path.canonicalize().unwrap_or(path)
        } else {
            path
        }
    };
    let db = target.unwrap_or(from).join("signox.db");
    if let Some(to) = target {
        for sub in ["media", "thumbs"] {
            let dir = to.join(sub);
            fs::create_dir_all(&dir).map_err(at(&dir))?;
        }
    }
    let list = contents(&db)?;
    let mut without_thumb = Vec::new();
    for item in &list {
        let source = folder("media").join(&item.hash);
        if copy_hashed(
            &source,
            target.map(|p| p.join("media").join(&item.hash)),
            item.size,
        )? != item.hash
        {
            return Err(format!("{} is damaged", source.display()));
        }
        if item.has_thumb {
            let thumb = format!("{}.jpg", item.id);
            let Some(bytes) = thumbnail(&folder("thumbs").join(&thumb)) else {
                without_thumb.push(item.id);
                continue;
            };
            if let Some(to) = target {
                let path = to.join("thumbs").join(&thumb);
                fs::write(&path, bytes).map_err(at(&path))?;
                sync(&path)?;
            }
        }
    }
    if target.is_some() && !without_thumb.is_empty() {
        // The copy must not promise previews that it does not contain.
        Connection::open(&db)
            .and_then(|mut c| {
                let tx = c.transaction()?;
                for id in &without_thumb {
                    tx.execute("UPDATE media SET has_thumb = 0 WHERE id = ?1", [id])?;
                }
                tx.commit()
            })
            .map_err(at(&db))?;
    }
    if let Some(app) = player_app(&db)? {
        let name = format!("{}.apk", app.sha256);
        let dir = target.map(|p| p.join("app"));
        if let Some(dir) = &dir {
            fs::create_dir_all(dir).map_err(at(dir))?;
        }
        let source = folder("app").join(&name);
        if copy_hashed(&source, dir.map(|p| p.join(&name)), app.size)? != app.sha256 {
            return Err(format!("{} is damaged", source.display()));
        }
    }
    Ok(list.len())
}

fn player_app(db: &Path) -> Outcome<Option<PlayerApp>> {
    let json: Option<String> = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|c| {
            c.query_row(
                "SELECT value FROM settings WHERE key='player_app'",
                [],
                |r| r.get(0),
            )
            .optional()
        })
        .map_err(at(db))?;
    let app: Option<PlayerApp> = json
        .map(|s| serde_json::from_str(&s))
        .transpose()
        .map_err(at(db))?;
    if app
        .as_ref()
        .is_some_and(|a| !is_hex_256(&a.sha256) || a.size < 1)
    {
        return Err(format!("{} contains invalid player metadata", db.display()));
    }
    Ok(app)
}

/// Writes a backup into a new directory. The server may be running.
pub fn create(data_dir: &Path, target: &Path) -> Outcome<usize> {
    snapshot(data_dir, target, false)
}

fn snapshot(data_dir: &Path, target: &Path, rotating: bool) -> Outcome<usize> {
    snapshot_with(data_dir, target, rotating, || {})
}

// On a failed copy, distinguish a concurrent deletion from corruption.
// Check the missing file's own row. An unrelated heartbeat or upload is
// never a reason to run a second, potentially very large, backup.
fn withdrawn(data: &Path, copy: &Path) -> Outcome<bool> {
    let live = data.join("signox.db");
    let conn =
        Connection::open_with_flags(&live, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(at(&live))?;
    for asset in contents(copy)? {
        let media = data.join("media").join(&asset.hash);
        if media.try_exists().map_err(at(&media))? {
            continue;
        }
        let referenced: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM media WHERE id = ?1 AND sha256 = ?2)",
                rusqlite::params![asset.id, asset.hash],
                |r| r.get(0),
            )
            .map_err(at(&live))?;
        if !referenced {
            return Ok(true);
        }
    }
    if let Some(app) = player_app(copy)? {
        let apk = data.join("app").join(format!("{}.apk", app.sha256));
        if !apk.try_exists().map_err(at(&apk))? {
            return Ok(player_app(&live)?.is_none_or(|current| current.sha256 != app.sha256));
        }
    }
    Ok(false)
}

fn snapshot_with(
    data_dir: &Path,
    target: &Path,
    rotating: bool,
    mut after_vacuum: impl FnMut(),
) -> Outcome<usize> {
    let _guard = online_access(data_dir)?;
    if target.try_exists().map_err(at(target))? || target.is_symlink() {
        return Err(format!("{} already exists", target.display()));
    }
    let source = data_dir.join("signox.db");
    let mut retried = false;
    let (partial, copy, count) = loop {
        let partial = Staging::new(target)?;
        if rotating {
            fs::File::create(partial.0.join(ROTATING)).map_err(at(&partial.0))?;
        }
        let copy = partial.0.join("signox.db");
        Connection::open_with_flags(&source, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .and_then(|c| {
                c.busy_timeout(std::time::Duration::from_secs(30))?;
                c.pragma_update(None, "temp_store", "MEMORY")?;
                c.execute("VACUUM INTO ?1", [copy.to_string_lossy()])
            })
            .map_err(at(&source))?;
        // Sign-ins have no place in an archive.
        Connection::open(&copy)
            .and_then(|c| {
                c.execute_batch(
                    "PRAGMA secure_delete=ON; DELETE FROM sessions; DELETE FROM pairings;",
                )
            })
            .map_err(at(&copy))?;

        after_vacuum();
        match process_files(data_dir, Some(&partial.0), true) {
            Ok(count) => break (partial, copy, count),
            Err(err) if !withdrawn(data_dir, &copy).unwrap_or(false) => return Err(err),
            Err(_) if retried => {
                return Err("Content changed during backup twice. Retry the backup.".into());
            }
            Err(_) => retried = true,
        }
    };
    // Rotation may remove the previous snapshot immediately after this call.
    // Flush directory entries as well as file contents before returning.
    sync(&copy)?;
    for sub in ["media", "thumbs", "app"] {
        let path = partial.0.join(sub);
        if path.try_exists().map_err(at(&path))? {
            sync(&path)?;
        }
    }
    sync(&partial.0)?;
    fs::rename(&partial.0, target).map_err(at(target))?;
    if rotating {
        fs::remove_file(target.join(ROTATING)).map_err(at(target))?;
        sync(target)?;
    }
    sync(parent_of(target))?;
    Ok(count)
}

/// Only remove a private temporary directory created by this invocation.
struct Staging(PathBuf);

impl Staging {
    fn new(target: &Path) -> Outcome<Self> {
        let mut path = target.as_os_str().to_owned();
        path.push(format!(".partial-{}", secret()));
        let path = PathBuf::from(path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(at(parent))?;
        }
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(at(&path))?;
        Ok(Self(path))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Write and rotate timestamped snapshots under the same mount and UID.
/// A failed backup must never trigger rotation.
pub fn rotate(data: &Path, target: &Path, keep: usize) -> Outcome<usize> {
    fn timestamp(name: &str) -> bool {
        name.len() == 22
            && name.starts_with("signox-")
            && name.bytes().enumerate().skip(7).all(|(i, b)| {
                if i == 15 {
                    b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            })
    }
    let name = target
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or_default();
    if keep == 0 || !timestamp(name) {
        return Err(
            "Use a positive retention count and a signox-YYYYMMDD-HHMMSS backup name.".into(),
        );
    }
    let root = parent_of(target);
    let _lock = lock_data_dir(root)?;
    let count = snapshot(data, target, true)?;
    let mut previous = Vec::new();
    for entry in fs::read_dir(root).map_err(at(root))? {
        let entry = entry.map_err(at(root))?;
        let path = entry.path();
        if !entry.file_type().map_err(at(&path))?.is_dir() {
            continue;
        }
        let filename = entry.file_name();
        let Some(s) = filename.to_str() else { continue };
        // Only rotations use the marker and all of them hold the root lock.
        // A manual backup can still be writing to a similar-looking directory.
        if s.split_once(".partial-")
            .is_some_and(|(stamp, suffix)| timestamp(stamp) && is_hex_256(suffix))
            && regular_file(&path.join(ROTATING)) == Ok(0)
        {
            fs::remove_dir_all(&path).map_err(at(&path))?;
        } else if timestamp(s)
            && s < name
            && path.join("signox.db").is_file()
            && path.join("media").is_dir()
        {
            previous.push(path);
        }
    }
    previous.sort_unstable();
    for path in previous.iter().rev().skip(keep - 1) {
        fs::remove_dir_all(path).map_err(at(path))?;
    }
    sync(root)?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::sha256_hex;
    use tempfile::tempdir;

    fn fixture(root: &Path) -> (Connection, PathBuf, PathBuf) {
        let live = root.join("live");
        fs::create_dir_all(live.join("media")).unwrap();
        fs::create_dir(live.join("app")).unwrap();
        let db = live.join("signox.db");
        Db::open(&db).unwrap();
        let conn = Connection::open(db).unwrap();
        let hash = sha256_hex(b"data");
        let file = live.join("media").join(&hash);
        fs::write(&file, b"data").unwrap();
        conn.execute(
            "INSERT INTO media(name, kind, mime, size, sha256, created_at)
            VALUES ('poster.png', 'image', 'image/png', 4, ?1, 0)",
            [&hash],
        )
        .unwrap();
        let apk = live.join("app").join(format!("{hash}.apk"));
        fs::write(&apk, b"data").unwrap();
        let offer = serde_json::json!({"sha256":hash,"name":"player.apk","size":4,"uploaded_at":1});
        conn.execute(
            "INSERT INTO settings VALUES ('player_app', ?1)",
            [offer.to_string()],
        )
        .unwrap();
        (conn, file, apk)
    }

    #[test]
    fn an_online_backup_retries_when_a_referenced_file_was_removed() {
        for remove_apk in [false, true] {
            let root = tempdir().unwrap();
            let (conn, file, apk) = fixture(root.path());
            let target = root.path().join("archive");
            let mut attempts = 0;
            let count = snapshot_with(&root.path().join("live"), &target, true, || {
                attempts += 1;
                if attempts == 1 {
                    if remove_apk {
                        conn.execute("DELETE FROM settings WHERE key='player_app'", [])
                            .unwrap();
                        fs::remove_file(&apk).unwrap();
                    } else {
                        conn.execute("DELETE FROM media", []).unwrap();
                        fs::remove_file(&file).unwrap();
                    }
                }
            })
            .unwrap();
            assert_eq!(attempts, 2);
            assert_eq!(count, usize::from(remove_apk));
            assert_eq!(verify(&target).unwrap(), count);
            assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
        }
    }

    #[test]
    fn an_online_backup_limits_retries_and_distinguishes_damage() {
        let root = tempdir().unwrap();
        let (conn, file, apk) = fixture(root.path());
        let target = root.path().join("archive");
        let live = root.path().join("live");
        fs::write(&file, b"bad!").unwrap();
        let mut attempts = 0;
        let err = snapshot_with(&live, &target, true, || attempts += 1).unwrap_err();
        assert!(err.contains("damaged"), "{err}");
        assert_eq!(attempts, 1);
        fs::write(&file, b"data").unwrap();
        attempts = 0;
        let err = snapshot_with(&live, &target, true, || {
            attempts += 1;
            if attempts == 1 {
                conn.execute("DELETE FROM media", []).unwrap();
                fs::remove_file(&file).unwrap();
            } else {
                conn.execute("DELETE FROM settings WHERE key='player_app'", [])
                    .unwrap();
                fs::remove_file(&apk).unwrap();
            }
        })
        .unwrap_err();
        assert!(err.contains("changed during backup"), "{err}");
        assert_eq!(attempts, 2);
        assert!(!target.exists());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }
}
