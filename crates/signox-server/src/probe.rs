//! Checks what an uploaded file really is, without trusting its name or the
//! declared type, and rejects files that are cut off or that no player could
//! decode.

use std::{
    cell::Cell,
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom},
    path::Path,
};

mod webm;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub kind: &'static str,
    pub mime: &'static str,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration_ms: Option<i64>,
    pub codec: Option<String>,
}

/// Why a file is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// A sentence for the administrator.
    pub message: String,
    /// The file may be a whole video in a format that the players cannot
    /// show. Only then is converting it an answer; a damaged, incomplete or
    /// oversized file stays refused.
    pub other_format: bool,
}

impl Refusal {
    fn other_format(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            other_format: true,
        }
    }
}

impl<T: Into<String>> From<T> for Refusal {
    fn from(message: T) -> Self {
        Self {
            message: message.into(),
            other_format: false,
        }
    }
}

type Checked<T> = Result<T, Refusal>;

const TRUNCATED: &str = "The file is incomplete or damaged.";
const MAX_IMAGE_PIXELS: usize = 64_000_000;

pub fn probe(path: &Path) -> Checked<Probe> {
    let broken = |e: io::Error| match e.kind() {
        io::ErrorKind::UnexpectedEof => TRUNCATED.to_owned(),
        _ => format!("The file could not be read: {e}"),
    };
    let mut file = BufReader::new(File::open(path).map_err(broken)?);
    let len = file.get_ref().metadata().map_err(broken)?.len();
    let mut head = [0; 16];
    if len < head.len() as u64 {
        return Err("The file is too small to be a video or an image.".into());
    }
    file.read_exact(&mut head).map_err(broken)?;

    if &head[4..8] == b"ftyp" {
        return mp4(&mut file, len).map_err(broken)?;
    }
    if head.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        return webm::probe(&mut file, len).map_err(broken)?;
    }
    let mime = if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if head.starts_with(&[0xff, 0xd8, 0xff]) {
        "image/jpeg"
    } else if head.starts_with(b"RIFF") && &head[8..12] == b"WEBP" {
        "image/webp"
    } else {
        return Err(Refusal::other_format(
            "Unsupported file type. Upload MP4, MOV, WebM, JPEG, PNG or WebP files.",
        ));
    };
    if !image_is_complete(&mut file, len, mime, &head).map_err(broken)? {
        return Err(TRUNCATED.into());
    }
    let size = imagesize::size(path).map_err(|_| TRUNCATED.to_owned())?;
    if size.width == 0 || size.height == 0 {
        return Err(TRUNCATED.into());
    }
    if size.width.saturating_mul(size.height) > MAX_IMAGE_PIXELS {
        return Err(format!(
            "The image has {}×{} pixels. The limit is 64 megapixels.",
            size.width, size.height
        )
        .into());
    }
    Ok(Probe {
        kind: "image",
        mime,
        width: Some(size.width as u32),
        height: Some(size.height as u32),
        duration_ms: None,
        codec: None,
    })
}

fn image_is_complete(
    file: &mut (impl Read + Seek),
    len: u64,
    mime: &str,
    head: &[u8],
) -> io::Result<bool> {
    match mime {
        "image/webp" => {
            let riff = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
            Ok(u64::from(riff) + 8 <= len)
        }
        "image/png" => {
            let mut at = 8;
            for _ in 0..65_536 {
                if at + 12 > len {
                    return Ok(false);
                }
                file.seek(SeekFrom::Start(at))?;
                let mut chunk = [0; 8];
                file.read_exact(&mut chunk)?;
                at += 12 + u64::from(u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
                if &chunk[4..] == b"IEND" {
                    return Ok(at <= len && chunk[..4] == [0; 4]);
                }
            }
            Ok(false)
        }
        _ => {
            // Some cameras append data after the end-of-image marker.
            let tail = len.min(64 * 1024);
            file.seek(SeekFrom::Start(len - tail))?;
            let mut data = Vec::with_capacity(tail as usize);
            file.read_to_end(&mut data)?;
            Ok(data.windows(2).any(|w| w == [0xff, 0xd9]))
        }
    }
}

/// Calls `visit(type, body_start, body_end)` for each box in the range and
/// returns false if a box reaches beyond it.
fn boxes<F: Read + Seek>(
    file: &mut F,
    mut at: u64,
    end: u64,
    budget: &Cell<u32>,
    mut visit: impl FnMut(&mut F, [u8; 4], u64, u64) -> io::Result<()>,
) -> io::Result<bool> {
    while at < end {
        if end - at < 8 || budget.get() == 0 {
            return Ok(false);
        }
        budget.set(budget.get() - 1);
        file.seek(SeekFrom::Start(at))?;
        let mut header = [0; 8];
        file.read_exact(&mut header)?;
        let kind = [header[4], header[5], header[6], header[7]];
        let (size, header_len) =
            match u32::from_be_bytes([header[0], header[1], header[2], header[3]]) {
                0 => (end - at, 8),
                1 => {
                    let mut large = [0; 8];
                    file.read_exact(&mut large)?;
                    (u64::from_be_bytes(large), 16)
                }
                n => (u64::from(n), 8),
            };
        if size < header_len || size > end - at {
            return Ok(false);
        }
        visit(file, kind, at + header_len, at + size)?;
        at += size;
    }
    Ok(true)
}

fn read_array<const N: usize>(file: &mut impl Read) -> io::Result<[u8; N]> {
    let mut data = [0; N];
    file.read_exact(&mut data)?;
    Ok(data)
}

#[derive(Default)]
struct Track {
    is_video: bool,
    codec: Option<[u8; 4]>,
    width: u32,
    height: u32,
}

/// What common Android decoders accept inside MP4.
const VIDEO_CODECS: [&[u8; 4]; 10] = [
    b"avc1", b"avc3", b"hvc1", b"hev1", b"dvh1", b"dvhe", b"vp08", b"vp09", b"av01", b"mp4v",
];

fn mp4(file: &mut (impl Read + Seek), len: u64) -> io::Result<Checked<Probe>> {
    let mut duration_ms = None;
    let mut video = None;
    let budget = Cell::new(100_000);
    let mut has_data = false;
    let mut has_index = false;
    let mut nested_ok = true;

    let complete = boxes(file, 0, len, &budget, |file, kind, start, end| {
        match &kind {
            b"mdat" => has_data |= end > start,
            b"moov" => {
                has_index = true;
                nested_ok &= boxes(file, start, end, &budget, |file, kind, start, end| {
                    match &kind {
                        b"mvhd" => duration_ms = movie_duration(&mut file.take(end - start))?,
                        b"trak" => {
                            let mut track = Track::default();
                            nested_ok &= read_track(
                                file,
                                start,
                                end,
                                &mut track,
                                &budget,
                                &[b"mdia", b"minf", b"stbl"],
                            )?;
                            if track.is_video && video.is_none() {
                                video = Some(track);
                            }
                        }
                        _ => {}
                    }
                    Ok(())
                })?;
            }
            _ => {}
        }
        Ok(())
    })?;

    if !complete || !nested_ok || !has_data || !has_index {
        return Ok(Err(TRUNCATED.into()));
    }
    let Some(video) = video else {
        return Ok(Err("The file has no video track.".into()));
    };
    let codec = video.codec.unwrap_or_default();
    if !VIDEO_CODECS.contains(&&codec) {
        return Ok(Err(Refusal::other_format(format!(
            "The video codec “{}” does not play on Android. Convert the video to H.264.",
            codec.escape_ascii()
        ))));
    }
    Ok(Ok(Probe {
        kind: "video",
        mime: "video/mp4",
        width: Some(video.width).filter(|w| *w > 0),
        height: Some(video.height).filter(|h| *h > 0),
        duration_ms,
        codec: Some(String::from_utf8_lossy(&codec).into_owned()),
    }))
}

fn movie_duration(file: &mut impl Read) -> io::Result<Option<i64>> {
    let version = read_array::<4>(file)?[0];
    let (scale, units) = if version == 1 {
        read_array::<16>(file)?;
        (
            u32::from_be_bytes(read_array(file)?),
            u64::from_be_bytes(read_array(file)?),
        )
    } else {
        read_array::<8>(file)?;
        let scale = u32::from_be_bytes(read_array(file)?);
        (scale, u64::from(u32::from_be_bytes(read_array(file)?)))
    };
    if scale == 0 || units == 0 {
        return Ok(None);
    }
    Ok(i64::try_from(u128::from(units) * 1000 / u128::from(scale)).ok())
}

fn read_track<F: Read + Seek>(
    file: &mut F,
    start: u64,
    end: u64,
    track: &mut Track,
    budget: &Cell<u32>,
    remaining: &[&[u8; 4]],
) -> io::Result<bool> {
    boxes(file, start, end, budget, |file, kind, start, end| {
        match &kind {
            b"tkhd" if end - start >= 84 => {
                // Width and height are the last two 16.16 fixed-point fields.
                file.seek(SeekFrom::Start(end - 8))?;
                track.width = u32::from_be_bytes(read_array(file)?) >> 16;
                track.height = u32::from_be_bytes(read_array(file)?) >> 16;
            }
            b"hdlr" if end - start >= 12 => {
                read_array::<8>(file)?;
                // QuickTime files repeat this box inside minf with other values.
                track.is_video |= &read_array::<4>(file)? == b"vide";
            }
            b"stsd" if remaining.is_empty() && end - start >= 16 => {
                read_array::<12>(file)?;
                track.codec = Some(read_array(file)?);
            }
            b"hdlr" | b"stsd" => return Err(io::ErrorKind::UnexpectedEof.into()),
            // Only descend the three real levels of a track. A file cannot
            // request arbitrary recursion by nesting repeated containers.
            b"mdia" | b"minf" | b"stbl" => {
                if remaining.first() != Some(&&kind)
                    || !read_track(file, start, end, track, budget, &remaining[1..])?
                {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
            }
            _ => {}
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn check(data: &[u8]) -> Checked<Probe> {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(data).unwrap();
        probe(file.path())
    }

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!(
            "{}/../../testdata/media/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    #[test]
    fn reads_video_properties() {
        let video = check(&fixture("red-2s.mp4")).unwrap();
        assert_eq!((video.kind, video.mime), ("video", "video/mp4"));
        assert_eq!((video.width, video.height), (Some(320), Some(180)));
        assert_eq!(video.codec.as_deref(), Some("avc1"));
        assert!((1900..=2100).contains(&video.duration_ms.unwrap()));
    }

    #[test]
    fn limits_png_chunk_work_and_requires_real_mp4_track_nesting() {
        let mut png = fixture("poster.png");
        let end = png.len() - 12;
        png.splice(end..end, b"\0\0\0\0tEXt\0\0\0\0".repeat(65_536));
        assert!(check(&png).is_err());
        // A second media container cannot take the place of the sample table.
        let mut mp4 = fixture("red-2s.mp4");
        let at = mp4.windows(4).position(|w| w == b"stbl").unwrap();
        mp4[at..at + 4].copy_from_slice(b"mdia");
        assert!(check(&mp4).is_err());
    }

    #[test]
    fn webm_needs_a_bounded_segment_and_a_supported_video_track() {
        let mut webm = fixture("red-2s.webm");
        assert_eq!(check(&webm).unwrap().codec.as_deref(), Some("V_VP8"));
        for end in [48, 512, webm.len() / 2, webm.len() - 1] {
            assert!(!check(&webm[..end]).unwrap_err().other_format);
        }
        let at = webm.windows(5).position(|w| w == b"V_VP8").unwrap();
        webm[at..at + 5].copy_from_slice(b"V_BAD");
        assert!(check(&webm).unwrap_err().other_format);
        assert!(check(b"\x1a\x45\xdf\xa3webm only a label").is_err());
    }

    #[test]
    fn rejects_truncated_files_at_every_length() {
        for name in ["red-2s.mp4", "red-2s.webm", "poster.png"] {
            let data = fixture(name);
            for cut in (1..data.len()).step_by(97) {
                assert!(check(&data[..cut]).is_err(), "{name} cut to {cut} bytes");
            }
        }
        let jpeg = fixture("poster.jpg");
        assert!(check(&jpeg).is_ok());
        assert!(check(&jpeg[..jpeg.len() / 2]).is_err());
    }

    #[test]
    fn rejects_other_content() {
        assert!(check(b"<html><script>alert(1)</script></html>").is_err());
        assert!(check(b"").is_err());
        let mut prores = fixture("red-2s.mp4");
        let at = prores.windows(4).rposition(|w| w == b"avc1").unwrap();
        prores[at..at + 4].copy_from_slice(b"apcn");
        assert!(check(&prores).unwrap_err().message.contains("H.264"));
    }

    #[test]
    fn says_whether_another_format_could_help() {
        let other = |data: &[u8]| check(data).unwrap_err().other_format;
        let video = fixture("red-2s.mp4");
        let mut prores = video.clone();
        let at = prores.windows(4).rposition(|w| w == b"avc1").unwrap();
        prores[at..at + 4].copy_from_slice(b"apcn");
        assert!(other(&prores));
        assert!(other(b"RIFF\x10\0\0\0AVI LIST\0\0\0\0 an old video"));
        // Converting would hide that these are cut off or too large.
        assert!(!other(&video[..video.len() / 2]));
        let image = fixture("poster.png");
        assert!(!other(&image[..image.len() / 2]));
        let mut bomb = image.clone();
        bomb[16..24].copy_from_slice(&[0, 1, 0, 0, 0, 1, 0, 0]);
        assert!(!other(&bomb));
        assert!(!other(b"short"));
    }

    #[test]
    fn survives_corrupted_headers() {
        // Flipping any byte may be accepted or rejected but must not panic.
        for name in ["red-2s.mp4", "red-2s.webm", "poster.png", "poster.jpg"] {
            let data = fixture(name);
            for at in (0..data.len()).step_by(13) {
                let mut copy = data.clone();
                copy[at] ^= 0xff;
                let _ = check(&copy);
            }
        }
    }

    #[test]
    fn rejects_decompression_bombs() {
        let mut png = fixture("poster.png");
        png[16..24].copy_from_slice(&[0, 1, 0, 0, 0, 1, 0, 0]);
        assert!(check(&png).unwrap_err().message.contains("megapixels"));
    }
}
