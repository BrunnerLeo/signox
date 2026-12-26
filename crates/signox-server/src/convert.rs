//! Turns videos that the players cannot show into H.264 in MP4, with ffmpeg
//! if the system has it. Signox works without it; then such files are refused.

use std::{
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use tokio::{process::Command, sync::Semaphore};

/// Conversions need much CPU and memory, so they run one after the other.
static ONE_AT_A_TIME: Semaphore = Semaphore::const_new(1);

const TIME_LIMIT: Duration = Duration::from_secs(60 * 60);

/// `ffmpeg` in one of the directories of `PATH`.
pub fn find() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
}

/// Text formats such as playlists can make ffmpeg read other files of the
/// server or open network connections, so only binary files reach it.
pub fn is_binary(path: &Path) -> std::io::Result<bool> {
    let mut head = Vec::new();
    std::fs::File::open(path)?
        .take(4096)
        .read_to_end(&mut head)?;
    Ok(head.contains(&0) || std::str::from_utf8(&head).is_err())
}

/// Writes `input` as H.264 with AAC sound to `output`, at most 1920×1080.
/// The error is a sentence for the administrator.
pub async fn to_mp4(ffmpeg: &Path, input: &Path, output: &Path) -> Result<(), String> {
    let _turn = ONE_AT_A_TIME.acquire().await.map_err(|e| e.to_string())?;
    let mut command = Command::new(ffmpeg);
    command
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y"])
        .args(["-protocol_whitelist", "file", "-i"])
        .arg(input)
        .args(["-map", "0:v:0", "-map", "0:a:0?", "-sn", "-dn"])
        .args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "21"])
        .args(["-pix_fmt", "yuv420p", "-profile:v", "high", "-level", "4.1"])
        .args([
            "-vf",
            "scale=w=1920:h=1080:force_original_aspect_ratio=decrease:force_divisible_by=2,fps=fps=30",
        ])
        .args(["-c:a", "aac", "-b:a", "160k", "-ac", "2"])
        .args(["-movflags", "+faststart", "-f", "mp4"])
        .arg(output)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        // Ends ffmpeg when the upload is cancelled or the time is over.
        .kill_on_drop(true);
    let child = command
        .spawn()
        .map_err(|e| format!("ffmpeg could not be started: {e}"))?;
    let result = tokio::time::timeout(TIME_LIMIT, child.wait_with_output())
        .await
        .map_err(|_| "it took longer than an hour".to_owned())?
        .map_err(|e| format!("ffmpeg failed: {e}"))?;
    if result.status.success() {
        return Ok(());
    }
    let errors = String::from_utf8_lossy(&result.stderr);
    let reason = errors.lines().rev().find(|line| !line.trim().is_empty());
    Err(match reason {
        // Its messages name the temporary file, which says nothing to a person.
        Some(line) => {
            crate::device_api::shorten(&line.replace(&*input.to_string_lossy(), "the file"), 200)
        }
        None => format!("ffmpeg ended with {}", result.status),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_binary_files_are_converted() {
        let dir = std::env::temp_dir().join(format!("signox-convert-{}", crate::util::secret()));
        std::fs::create_dir(&dir).unwrap();
        let check = |data: &[u8]| {
            let path = dir.join("file");
            std::fs::write(&path, data).unwrap();
            is_binary(&path).unwrap()
        };
        assert!(!check(b"#EXTM3U\n#EXTINF:1,\nfile:///etc/passwd\n"));
        assert!(!check("ffconcat version 1.0\nfile 'ä'".as_bytes()));
        assert!(!check(b""));
        assert!(check(b"RIFF\x10\0\0\0AVI LIST"));
        assert!(check(&[0xff, 0xfe, 0x41, 0x41]));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
