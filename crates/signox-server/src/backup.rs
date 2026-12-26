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

use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};

use crate::{
    app::lock_data_dir,
    db::Db,
    util::{hex, secret},
};

type Outcome<T> = Result<T, String>;

fn at<E: std::fmt::Display>(path: &Path) -> impl Fn(E) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

/// Hash a file while copying it, or in place for verify-backup.
fn copy_hashed(from: &Path, to: Option<PathBuf>) -> Outcome<String> {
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

/// Media hashes and the ids that have a thumbnail.
fn contents(db: &Path) -> Outcome<Vec<(i64, String, bool)>> {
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
        if conn.prepare("PRAGMA foreign_key_check")?.exists([])? {
            return Ok(Err(format!("{} has broken references", db.display())));
        }
        let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        if check != "ok" {
            return Ok(Err(format!("{} is damaged: {check}", db.display())));
        }
        conn.prepare("SELECT id, sha256, has_thumb FROM media")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()
            .map(Ok)
    };
    let list: Vec<(i64, String, bool)> = read().map_err(at(db))??;
    // Hashes become file names, so do not trust a tampered backup.
    if list
        .iter()
        .any(|(_, h, _)| h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(format!("{} contains invalid file names", db.display()));
    }
    Ok(list)
}

/// Check the archived database, media and player APK without restoring.
pub fn verify(backup: &Path) -> Outcome<usize> {
    process_files(backup, None)
}

fn process_files(from: &Path, target: Option<&Path>) -> Outcome<usize> {
    let db = target.unwrap_or(from).join("signox.db");
    if let Some(to) = target {
        for sub in ["media", "thumbs"] {
            let dir = to.join(sub);
            fs::create_dir_all(&dir).map_err(at(&dir))?;
        }
    }
    let list = contents(&db)?;
    for (id, sha256, has_thumb) in &list {
        let source = from.join("media").join(sha256);
        if copy_hashed(&source, target.map(|p| p.join("media").join(sha256)))? != *sha256 {
            return Err(format!("{} is damaged", source.display()));
        }
        let thumb = format!("{id}.jpg");
        let source = from.join("thumbs").join(&thumb);
        if let Some(to) = target
            && *has_thumb
            && source.exists()
        {
            let target = to.join("thumbs").join(&thumb);
            fs::copy(&source, &target).map_err(at(&target))?;
        }
    }
    if let Some(sha256) = player_app(&db)? {
        let name = format!("{sha256}.apk");
        let dir = target.map(|p| p.join("app"));
        if let Some(dir) = &dir {
            fs::create_dir_all(dir).map_err(at(dir))?;
        }
        let source = from.join("app").join(&name);
        if copy_hashed(&source, dir.map(|p| p.join(&name)))? != sha256 {
            return Err(format!("{} is damaged", source.display()));
        }
    }
    Ok(list.len())
}

/// The hash of the APK for the players, if one is stored.
fn player_app(db: &Path) -> Outcome<Option<String>> {
    let hash: Option<String> = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|c| {
            c.query_row(
                "SELECT json_extract(value, '$.sha256') FROM settings WHERE key = 'player_app'",
                [],
                |r| r.get(0),
            )
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(e),
            })
        })
        .map_err(at(db))?;
    match hash {
        Some(h) if h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()) => {
            Err(format!("{} contains invalid file names", db.display()))
        }
        hash => Ok(hash),
    }
}

/// Writes a backup into a new directory. The server may be running.
pub fn create(data_dir: &Path, target: &Path) -> Outcome<usize> {
    if target.exists() {
        return Err(format!("{} already exists", target.display()));
    }
    let partial = Staging::new(target)?;
    let source = data_dir.join("signox.db");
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
            c.execute_batch("PRAGMA secure_delete=ON; DELETE FROM sessions; DELETE FROM pairings;")
        })
        .map_err(at(&copy))?;

    let count = process_files(data_dir, Some(&partial.0))?;
    fs::rename(&partial.0, target).map_err(at(target))?;
    Ok(count)
}

/// Replaces the data directory's contents with a backup. The server must be
/// stopped. With `replace`, existing data moves to a `before-restore-*`
/// directory; without it, existing data is an error.
pub fn restore(data_dir: &Path, backup: &Path, replace: bool) -> Outcome<usize> {
    let _lock = lock_data_dir(data_dir)?;
    let source_db = backup.join("signox.db");
    if !source_db.is_file() {
        return Err(format!("{} is not a Signox backup", backup.display()));
    }
    let exists = data_dir.join("signox.db").exists();
    if exists && !replace {
        return Err(format!(
            "{} already contains data; add --replace to move it aside",
            data_dir.display()
        ));
    }
    let temporary = Staging::new(&data_dir.join("restore"))?;
    let staging = &temporary.0;
    fs::copy(&source_db, staging.join("signox.db")).map_err(at(&source_db))?;
    let count = process_files(backup, Some(staging))?;
    // Check compatibility and migrate the private copy before moving live data.
    let restored = staging.join("signox.db");
    drop(Db::open(&restored)?);
    Connection::open(&restored)
        .and_then(|c| c.execute_batch("DELETE FROM sessions; DELETE FROM pairings;"))
        .map_err(at(&restored))?;

    const ENTRIES: [&str; 6] = [
        "signox.db",
        "signox.db-wal",
        "signox.db-shm",
        "media",
        "thumbs",
        "app",
    ];
    if exists {
        let aside = data_dir.join(format!("before-restore-{}", crate::util::now_ms()));
        fs::create_dir(&aside).map_err(at(&aside))?;
        for name in ENTRIES {
            let from = data_dir.join(name);
            if from.exists() {
                fs::rename(&from, aside.join(name)).map_err(at(&from))?;
            }
        }
    } else {
        // Left over from an earlier start without data; only empty ones go.
        for name in ["media", "thumbs", "app"] {
            let _ = fs::remove_dir(data_dir.join(name));
        }
    }
    for name in ENTRIES {
        let from = staging.join(name);
        if from.exists() {
            fs::rename(&from, data_dir.join(name)).map_err(at(&from))?;
        }
    }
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
    let root = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let _lock = lock_data_dir(root)?;
    let count = create(data, target)?;
    let mut previous = Vec::new();
    for entry in fs::read_dir(root).map_err(at(root))? {
        let entry = entry.map_err(at(root))?;
        let path = entry.path();
        if entry.file_type().map_err(at(&path))?.is_dir()
            && entry
                .file_name()
                .to_str()
                .is_some_and(|s| timestamp(s) && s < name)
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
    Ok(count)
}
