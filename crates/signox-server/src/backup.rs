//! Consistent backups of a running server, and restoration.
//!
//! A backup is a directory with `signox.db`, `media/`, `thumbs/` and `app/`.
//! Media are verified against their SHA-256 both when written and before a restore.

use std::{
    fs, io,
    io::Read,
    path::{Path, PathBuf},
};

use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};

use crate::{app::lock_data_dir, util::hex};

type Outcome<T> = Result<T, String>;

fn at<E: std::fmt::Display>(path: &Path) -> impl Fn(E) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

/// Copies a file and returns the SHA-256 of what was written.
fn copy_hashed(from: &Path, to: &Path) -> Outcome<String> {
    let mut input = fs::File::open(from).map_err(at(from))?;
    let mut output = fs::File::create(to).map_err(at(to))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 256 * 1024];
    loop {
        let n = input.read(&mut buffer).map_err(at(from))?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
        io::Write::write_all(&mut output, &buffer[..n]).map_err(at(to))?;
    }
    output.sync_all().map_err(at(to))?;
    Ok(hex(&hasher.finalize()))
}

/// Media hashes and the ids that have a thumbnail.
fn contents(db: &Path) -> Outcome<Vec<(i64, String, bool)>> {
    let read = || -> rusqlite::Result<_> {
        let conn = Connection::open(db)?;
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

fn copy_all(from: &Path, to: &Path) -> Outcome<usize> {
    for sub in ["media", "thumbs"] {
        let dir = to.join(sub);
        fs::create_dir_all(&dir).map_err(at(&dir))?;
    }
    let list = contents(&to.join("signox.db"))?;
    for (id, sha256, has_thumb) in &list {
        let source = from.join("media").join(sha256);
        if copy_hashed(&source, &to.join("media").join(sha256))? != *sha256 {
            return Err(format!("{} is damaged", source.display()));
        }
        let thumb = format!("{id}.jpg");
        let source = from.join("thumbs").join(&thumb);
        if *has_thumb && source.exists() {
            let target = to.join("thumbs").join(&thumb);
            fs::copy(&source, &target).map_err(at(&target))?;
        }
    }
    if let Some(sha256) = player_app(&to.join("signox.db"))? {
        let name = format!("{sha256}.apk");
        let dir = to.join("app");
        fs::create_dir_all(&dir).map_err(at(&dir))?;
        let source = from.join("app").join(&name);
        if copy_hashed(&source, &dir.join(&name))? != sha256 {
            return Err(format!("{} is damaged", source.display()));
        }
    }
    Ok(list.len())
}

/// The hash of the APK for the players, if one is stored.
fn player_app(db: &Path) -> Outcome<Option<String>> {
    let hash: Option<String> = Connection::open(db)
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
    let partial = with_suffix(target, ".partial");
    if partial.exists() {
        fs::remove_dir_all(&partial).map_err(at(&partial))?;
    }
    fs::create_dir_all(&partial).map_err(at(&partial))?;

    let source = data_dir.join("signox.db");
    let copy = partial.join("signox.db");
    Connection::open_with_flags(&source, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .and_then(|c| {
            c.busy_timeout(std::time::Duration::from_secs(30))?;
            c.pragma_update(None, "temp_store", "MEMORY")?;
            c.execute("VACUUM INTO ?1", [copy.to_string_lossy()])
        })
        .map_err(at(&source))?;
    // Sign-ins have no place in an archive.
    Connection::open(&copy)
        .and_then(|c| c.execute_batch("DELETE FROM sessions; DELETE FROM pairings;"))
        .map_err(at(&copy))?;

    let count = copy_all(data_dir, &partial)?;
    fs::rename(&partial, target).map_err(at(target))?;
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
    let staging = data_dir.join("restore.partial");
    if staging.exists() {
        fs::remove_dir_all(&staging).map_err(at(&staging))?;
    }
    fs::create_dir_all(&staging).map_err(at(&staging))?;
    fs::copy(&source_db, staging.join("signox.db")).map_err(at(&source_db))?;
    let count = copy_all(backup, &staging)?;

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
    fs::remove_dir_all(&staging).map_err(at(&staging))?;
    Ok(count)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}
