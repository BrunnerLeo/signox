//! Turns videos that the players cannot show into H.264 in MP4, with ffmpeg
//! if the system has it. Signox works without it; then such files are refused.

use std::{
    ffi::OsString,
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use crate::{
    app::App,
    error::{ApiError, ApiResult},
};
use axum::http::StatusCode;
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    sync::Semaphore,
};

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

/// The name that ffmpeg has for the container of this file, if it is one of
/// the video containers that Signox lets it read.
///
/// ffmpeg is never left to guess: among the formats it would recognise are
/// playlists and scripts, which can make it read other files of the server.
/// So the first bytes must be those of a known container, and ffmpeg is told
/// to read the file as that and nothing else.
pub fn container(path: &Path) -> std::io::Result<Option<&'static str>> {
    let mut head = Vec::new();
    std::fs::File::open(path)?
        .take(1024)
        .read_to_end(&mut head)?;
    Ok(sniff(&head))
}

fn sniff(head: &[u8]) -> Option<&'static str> {
    const ASF: [u8; 8] = [0x30, 0x26, 0xb2, 0x75, 0x8e, 0x66, 0xcf, 0x11];
    let at = |offset: usize, bytes: &[u8]| head.get(offset..offset + bytes.len()) == Some(bytes);
    // A transport stream has no header, only a mark every 188 bytes.
    let transport_stream = |start: usize| (0..4).all(|packet| at(start + packet * 188, b"G"));
    Some(if at(0, b"RIFF") && at(8, b"AVI ") {
        "avi"
    } else if at(4, b"ftyp") {
        "mov"
    } else if at(0, &[0x1a, 0x45, 0xdf, 0xa3]) {
        "matroska"
    } else if at(0, &ASF) {
        "asf"
    } else if at(0, b"FLV\x01") {
        "flv"
    } else if at(0, b"OggS") {
        "ogg"
    } else if at(0, &[0, 0, 1, 0xba]) {
        "mpeg"
    } else if transport_stream(0) || transport_stream(4) {
        "mpegts"
    } else {
        return None;
    })
}

/// Fits the picture into Full HD, upright or lying as it is, and never
/// enlarges it.
const SCALE: &str = "scale=w='min(iw,if(gt(iw,ih),1920,1080))':h='min(ih,if(gt(iw,ih),1080,1920))'\
:force_original_aspect_ratio=decrease:force_divisible_by=2";

fn arguments(format: &str, input: &Path, output: &Path, limit: u64) -> Vec<OsString> {
    let mut all: Vec<OsString> = Vec::new();
    let mut add = |args: &[&str]| all.extend(args.iter().map(OsString::from));
    add(&["-nostdin", "-hide_banner", "-loglevel", "error", "-y"]);
    add(&["-protocol_whitelist", "file", "-f", format, "-i"]);
    all.push(input.into());
    let mut add = |args: &[&str]| all.extend(args.iter().map(OsString::from));
    add(&["-map", "0:v:0", "-map", "0:a:0?", "-sn", "-dn"]);
    add(&[
        "-c:v", "libx264", "-threads", "2", "-preset", "veryfast", "-crf", "21",
    ]);
    add(&["-pix_fmt", "yuv420p", "-profile:v", "high", "-level", "4.1"]);
    add(&["-vf", &format!("{SCALE},fps=fps=30")]);
    add(&["-c:a", "aac", "-b:a", "160k", "-ac", "2"]);
    // ffmpeg may finish successfully when it hits -fs. Set the stop
    // point beyond the accepted limit and always check the output itself.
    add(&["-fs", &limit.saturating_add(1).to_string()]);
    add(&["-movflags", "+faststart", "-f", "mp4"]);
    all.push(output.into());
    all
}

/// Keep draining the pipe even for an extremely noisy decoder. Only the
/// last diagnostic is needed and the entire stream can be much larger than
/// the container's memory allowance.
async fn stderr_tail(mut reader: impl AsyncRead + Unpin) -> std::io::Result<Vec<u8>> {
    const KEEP: usize = 4096;
    let mut buffer = [0; KEEP];
    let mut tail = Vec::with_capacity(2 * KEEP);
    loop {
        let n = reader.read(&mut buffer).await?;
        if n == 0 {
            return Ok(tail);
        }
        tail.extend_from_slice(&buffer[..n]);
        if tail.len() > KEEP {
            tail.drain(..tail.len() - KEEP);
        }
    }
}

/// Convert to H.264 with AAC, at most 1920×1080 or 1080×1920.
pub async fn to_mp4(
    app: &App,
    ffmpeg: &Path,
    format: &str,
    input: &Path,
    output: &Path,
) -> ApiResult<()> {
    let _turn = ONE_AT_A_TIME.acquire().await.map_err(ApiError::internal)?;
    // Other uploads can use space while this one is in the queue.
    let reserve = app.config.min_free_bytes;
    let limit = app
        .free_bytes()?
        .0
        .saturating_sub(reserve)
        .min(app.config.max_upload_bytes);
    let full = || {
        ApiError::new(
            StatusCode::INSUFFICIENT_STORAGE,
            "storage_full",
            "The server does not have enough free storage to convert this file.",
        )
    };
    if limit == 0 {
        return Err(full());
    }
    let unsupported = |reason: String| {
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "unsupported_media",
            format!("Converting it did not work either: {reason}"),
        )
    };
    let mut child = Command::new(ffmpeg)
        .args(arguments(format, input, output, limit))
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| unsupported(format!("ffmpeg could not be started: {e}")))?;
    let stderr = child.stderr.take().expect("piped stderr");
    let run = async { tokio::try_join!(child.wait(), stderr_tail(stderr)) };
    let work = tokio::time::timeout(TIME_LIMIT, run);
    tokio::pin!(work);
    let (status, errors) = loop {
        tokio::select! {
            result = &mut work => break result
                .map_err(|_| unsupported("it took longer than an hour".into()))?
                .map_err(|e| unsupported(format!("ffmpeg failed: {e}")))?,
            _ = tokio::time::sleep(Duration::from_secs(1)) => {
                if app.free_bytes()?.0 < reserve { return Err(full()); }
            }
        }
    };
    if app.free_bytes()?.0 < reserve {
        return Err(full());
    }
    if status.success() {
        let size = tokio::fs::metadata(output).await?.len();
        if size > app.config.max_upload_bytes {
            return Err(ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                "The converted video exceeds the upload limit. Choose a smaller file.",
            ));
        }
        if size > limit {
            return Err(full());
        }
        return Ok(());
    }
    let errors = String::from_utf8_lossy(&errors);
    let reason = errors.lines().rev().find(|line| !line.trim().is_empty());
    Err(unsupported(match reason {
        Some(line) => {
            let line = line
                .replace(&*input.to_string_lossy(), "the file")
                .replace(&*output.to_string_lossy(), "the converted video");
            crate::device_api::shorten(&line, 200)
        }
        None => format!("ffmpeg ended with {status}"),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_long_diagnostic_only_retains_the_end() {
        let mut bytes = vec![b'x'; 2_000_000];
        bytes.extend_from_slice(b"last line");
        let tail = stderr_tail(bytes.as_slice()).await.unwrap();
        assert_eq!(tail.len(), 4096);
        assert!(tail.ends_with(b"last line"));
    }

    #[test]
    fn only_known_video_containers_are_converted() {
        assert_eq!(sniff(b"RIFF\x10\0\0\0AVI LIST"), Some("avi"));
        assert_eq!(sniff(b"\0\0\0\x18ftypqt  "), Some("mov"));
        assert_eq!(sniff(&[0x1a, 0x45, 0xdf, 0xa3, 1]), Some("matroska"));
        assert_eq!(sniff(b"FLV\x01\x05"), Some("flv"));
        assert_eq!(sniff(b"OggS\0"), Some("ogg"));
        assert_eq!(sniff(&[0, 0, 1, 0xba, 0x44]), Some("mpeg"));
        let mut stream = vec![0; 188 * 4];
        (0..4).for_each(|packet| stream[packet * 188] = b'G');
        assert_eq!(sniff(&stream), Some("mpegts"));

        // Playlists stay out, also with bytes that make them look binary.
        assert_eq!(sniff(b"#EXTM3U\n#EXTINF:1,\nfile:///etc/passwd\n"), None);
        assert_eq!(sniff(b"#EXTM3U\n#EXTINF:1,\nfile:///etc/passwd\n#\0"), None);
        assert_eq!(sniff(b"ffconcat version 1.0\nfile 'a'\xff"), None);
        assert_eq!(sniff(b"G is no transport stream"), None);
        assert_eq!(sniff(b"RIFF\x10\0\0\0WAVEfmt "), None);
        assert_eq!(sniff(b"BM a picture"), None);
        assert_eq!(sniff(b""), None);
    }

    #[test]
    fn ffmpeg_reads_the_file_as_its_container_and_never_enlarges() {
        let all = arguments("avi", Path::new("in"), Path::new("out"), 10000);
        let all: Vec<_> = all.iter().map(|a| a.to_str().unwrap()).collect();
        let input = all.iter().position(|a| *a == "-i").unwrap();
        assert_eq!(all[input - 2..=input + 1], ["-f", "avi", "-i", "in"]);
        assert_eq!(all[input - 4..input - 2], ["-protocol_whitelist", "file"]);
        assert_eq!(
            all[all.iter().position(|a| *a == "-fs").unwrap() + 1],
            "10001"
        );
        assert_eq!(all.last(), Some(&"out"));
        let filter = all[all.iter().position(|a| *a == "-vf").unwrap() + 1];
        assert!(
            filter.contains("min(iw,") && filter.contains("min(ih,"),
            "{filter}"
        );
        assert!(!filter.contains("w=1920:"), "{filter}");
    }
}
