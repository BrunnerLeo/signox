//! The data root can be a volume mount, so it cannot be exchanged by rename.
//! Instead, a private directory records which set of files is being moved.
//! Each transition is one same-filesystem rename under the data lock.

use std::{fs, path::Path};

use rusqlite::Connection;
use rustix::fs::{FlockOperation, flock};

use super::{Db, Outcome, Staging, at, lock_data_dir, process_files, regular_file};
use crate::util::{now_ms, secret};

const PENDING: &str = ".signox-restore-pending";
const MARKER: &str = ".signox-restore-v1";
const DIRS: [&str; 3] = ["media", "thumbs", "app"];
const FILES: [&str; 4] = [
    "signox.db-journal",
    "signox.db-wal",
    "signox.db-shm",
    "signox.db",
];

fn guard(dir: &Path, operation: FlockOperation) -> Outcome<fs::File> {
    let path = dir.join(".restore.lock");
    let file = fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(at(&path))?;
    flock(&file, operation).map_err(|_| format!("maintenance in progress in {}", dir.display()))?;
    Ok(file)
}

/// Online commands may share the volume with the running CMS. They must never
/// open SQLite while a restore is moving files, even after a crash.
pub fn online_access(dir: &Path) -> Outcome<fs::File> {
    let lock = guard(dir, FlockOperation::NonBlockingLockShared)?;
    if present(&dir.join(PENDING))? {
        return Err("Incomplete restore. Start Signox to recover the original data first.".into());
    }
    Ok(lock)
}

fn present(path: &Path) -> Outcome<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(at(path)(e)),
    }
}

fn sync(path: &Path) -> Outcome<()> {
    fs::File::open(path)
        .and_then(|f| f.sync_all())
        .map_err(at(path))
}

fn move_path(from: &Path, to: &Path) -> Outcome<()> {
    if present(to)? {
        return Err(format!("refusing to overwrite {}", to.display()));
    }
    fs::rename(from, to).map_err(at(from))
}

fn move_entries(from: &Path, to: &Path) -> Outcome<()> {
    for name in DIRS.into_iter().chain(FILES) {
        let path = from.join(name);
        if present(&path)? {
            move_path(&path, &to.join(name))?;
        }
    }
    sync(to)?;
    sync(from)
}

/// Called under the server lock, before any directory creation or SQLite open.
pub(crate) fn recover(dir: &Path) -> Outcome<()> {
    if present(&dir.join(PENDING))? {
        let _lock = guard(dir, FlockOperation::NonBlockingLockExclusive)?;
        // Keep the abandoned replacement for inspection after a process crash.
        rollback(dir, &dir.join(format!("aborted-restore-{}", secret())))?;
    }
    Ok(())
}

fn rollback(dir: &Path, discard: &Path) -> Outcome<()> {
    let pending = dir.join(PENDING);
    let next = pending.join("next");
    let installing = pending.join("installing");
    if pending.is_symlink()
        || regular_file(&pending.join(MARKER))? != 0
        || next.is_symlink()
        || installing.is_symlink()
        || next.is_dir() == installing.is_dir()
    {
        return Err(format!("invalid restore state in {}", pending.display()));
    }
    if installing.is_dir() {
        // Old entries are all in pending. Take the new ones back first.
        move_entries(dir, &installing)?;
        move_path(&installing, &next)?;
        sync(&pending)?;
    }
    // With next present, every live entry belongs to the original installation.
    move_entries(&pending, dir)?;
    move_path(&pending, discard)?;
    sync(dir)
}

/// Verify and migrate a private copy before beginning the reversible swap.
pub fn restore(dir: &Path, backup: &Path, replace: bool) -> Outcome<usize> {
    let _lock = lock_data_dir(dir)?;
    recover(dir)?;
    let _guard = guard(dir, FlockOperation::NonBlockingLockExclusive)?;
    let source = backup.join("signox.db");
    regular_file(&source)?;
    let mut existing = false;
    for name in DIRS.into_iter().chain(FILES) {
        let path = dir.join(name);
        if present(&path)? {
            if path.is_symlink()
                || (DIRS.contains(&name) && !path.is_dir())
                || (FILES.contains(&name) && !path.is_file())
            {
                return Err(format!("unexpected file type at {}", path.display()));
            }
            existing |= path.is_file() || fs::read_dir(&path).map_err(at(&path))?.next().is_some();
        }
    }
    if existing && !replace {
        return Err(format!(
            "{} already contains data; add --replace to move it aside",
            dir.display()
        ));
    }

    let stage = Staging::new(&dir.join("restore"))?;
    let next = stage.0.join("next");
    fs::create_dir(&next).map_err(at(&next))?;
    let db = next.join("signox.db");
    fs::copy(&source, &db).map_err(at(&source))?;
    let count = process_files(backup, Some(&next))?;
    drop(Db::open(&db)?);
    Connection::open(&db)
        .and_then(|c| c.execute_batch("DELETE FROM sessions; DELETE FROM pairings;"))
        .map_err(at(&db))?;
    for name in DIRS.into_iter().chain(FILES) {
        let path = next.join(name);
        if present(&path)? {
            sync(&path)?;
        }
    }
    sync(&next)?;
    fs::File::create(stage.0.join(MARKER)).map_err(at(&stage.0))?;
    sync(&stage.0)?;

    let pending = dir.join(PENDING);
    let installing = pending.join("installing");
    let aside = if existing {
        dir.join(format!("before-restore-{}", now_ms()))
    } else {
        // The staging guard cleans up only empty directories in this case.
        stage.0.clone()
    };
    move_path(&stage.0, &pending)?;
    let install = || {
        sync(dir)?;
        move_entries(dir, &pending)?;
        move_path(&pending.join("next"), &installing)?;
        sync(&pending)?;
        move_entries(&installing, dir)?;
        // Commit. Once the marker leaves PENDING the live set is complete.
        move_path(&pending, &aside)
    };
    if let Err(error) = install() {
        rollback(dir, &stage.0).map_err(|e| format!("{error}. Recovery pending: {e}"))?;
        return Err(error);
    }
    sync(dir)?;
    let _ = fs::remove_dir(aside.join("installing"));
    let _ = fs::remove_file(aside.join(MARKER));
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_rolls_back_every_interrupted_move_and_is_idempotent() {
        // Each old and new set contains one media directory and one database.
        for step in 0..=5 {
            let root = tempfile::tempdir().unwrap();
            let dir = root.path();
            let pending = dir.join(PENDING);
            let next = pending.join("next");
            let installing = pending.join("installing");
            fs::create_dir_all(next.join("media")).unwrap();
            fs::write(pending.join(MARKER), []).unwrap();
            fs::write(next.join("media/new"), "new").unwrap();
            fs::write(next.join("signox.db"), "new").unwrap();
            fs::create_dir(dir.join("media")).unwrap();
            fs::write(dir.join("media/old"), "old").unwrap();
            fs::write(dir.join("signox.db"), "old").unwrap();
            let moves = [
                (dir.join("media"), pending.join("media")),
                (dir.join("signox.db"), pending.join("signox.db")),
                (next.clone(), installing.clone()),
                (installing.join("media"), dir.join("media")),
                (installing.join("signox.db"), dir.join("signox.db")),
            ];
            for (from, to) in moves.iter().take(step) {
                move_path(from, to).unwrap();
            }
            assert!(online_access(dir).is_err());
            recover(dir).unwrap();
            recover(dir).unwrap();
            assert_eq!(fs::read(dir.join("signox.db")).unwrap(), b"old");
            assert_eq!(fs::read(dir.join("media/old")).unwrap(), b"old");
            assert!(!dir.join("media/new").exists());
            assert!(!pending.exists());
        }
    }

    #[test]
    fn unrecognised_restore_directory_is_never_moved_or_removed() {
        let root = tempfile::tempdir().unwrap();
        let pending = root.path().join(PENDING);
        fs::create_dir_all(pending.join("next")).unwrap();
        fs::write(pending.join("signox.db"), "mine").unwrap();
        assert!(recover(root.path()).is_err());
        assert_eq!(fs::read(pending.join("signox.db")).unwrap(), b"mine");
        assert!(!root.path().join("signox.db").exists());
    }
}
