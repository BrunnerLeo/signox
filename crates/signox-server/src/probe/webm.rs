//! Minimal, bounded EBML traversal for completed WebM uploads. Skip frames
//! by their declared sizes. Never treat a free-form tag as a codec or doctype.
//! Element IDs follow https://www.matroska.org/technical/elements.html.

use super::{Checked, Probe, Refusal, TRUNCATED, read_array};
use std::{
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
};

const SEGMENT: u64 = 0x18538067;
const TRACKS: u64 = 0x1654ae6b;
const CLUSTER: u64 = 0x1f43b675;

fn invalid() -> io::Error {
    io::ErrorKind::UnexpectedEof.into()
}

/// EBML variable-length integers. Keep the marker bit in element IDs, strip
/// it for sizes and block track numbers. Return the width for bounds checks.
fn vint(file: &mut impl Read, id: bool) -> io::Result<(u64, u32)> {
    let first = read_array::<1>(file)?[0];
    let width = first.leading_zeros() + 1;
    if width > if id { 4 } else { 8 } {
        return Err(invalid());
    }
    let mut value = u64::from(if id {
        first
    } else {
        first ^ (0x80 >> (width - 1))
    });
    for _ in 1..width {
        value = (value << 8) | u64::from(read_array::<1>(file)?[0]);
    }
    Ok((value, width))
}

struct Reader<'a, F> {
    file: &'a mut F,
    budget: usize,
}

impl<F: Read + Seek> Reader<'_, F> {
    /// Consume one child, leaving the cursor at the start of its data.
    fn next(&mut self, parent: &mut Range<u64>) -> io::Result<Option<(u64, Range<u64>)>> {
        if parent.is_empty() {
            return Ok(None);
        }
        self.budget = self.budget.checked_sub(1).ok_or_else(invalid)?;
        self.file.seek(SeekFrom::Start(parent.start))?;
        let (id, id_width) = vint(self.file, true)?;
        let (size, width) = vint(self.file, false)?;
        let start = parent.start + u64::from(id_width + width);
        let unknown = size == (1 << (7 * width)) - 1;
        let end = if unknown && matches!(id, SEGMENT | CLUSTER) {
            parent.end
        } else if unknown || start > parent.end || size > parent.end - start {
            return Err(invalid());
        } else {
            start + size
        };
        if start > end {
            return Err(invalid());
        }
        parent.start = end;
        Ok(Some((id, start..end)))
    }

    fn uint(&mut self, bytes: u64) -> io::Result<u64> {
        if !(1..=8).contains(&bytes) {
            return Err(invalid());
        }
        let mut buf = [0; 8];
        self.file.read_exact(&mut buf[8 - bytes as usize..])?;
        Ok(u64::from_be_bytes(buf))
    }

    fn track(&mut self, mut entry: Range<u64>) -> io::Result<Option<(u64, String)>> {
        let (mut video, mut number, mut codec) = (false, 0, String::new());
        while let Some((id, data)) = self.next(&mut entry)? {
            let len = data.end - data.start;
            match id {
                0x83 => video = self.uint(len)? == 1, // TrackType
                0xd7 => number = self.uint(len)?,     // TrackNumber
                0x86 if (1..=64).contains(&len) => {
                    let mut buf = [0; 64];
                    let text = &mut buf[..len as usize];
                    self.file.read_exact(text)?;
                    codec = String::from_utf8_lossy(text)
                        .trim_end_matches('\0')
                        .to_owned();
                }
                _ => {}
            }
        }
        if video && (number == 0 || codec.is_empty()) {
            return Err(invalid());
        }
        Ok(video.then_some((number, codec)))
    }

    fn video_sample(&mut self, mut cluster: Range<u64>, number: u64) -> io::Result<bool> {
        while let Some((id, mut data)) = self.next(&mut cluster)? {
            match id {
                0xa3 => {
                    // SimpleBlock
                    if self.block(data, number)? {
                        return Ok(true);
                    }
                }
                0xa0 => {
                    // BlockGroup
                    while let Some((child, inner)) = self.next(&mut data)? {
                        if child == 0xa1 && self.block(inner, number)? {
                            return Ok(true);
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(false)
    }

    fn block(&mut self, data: Range<u64>, number: u64) -> io::Result<bool> {
        let (track, width) = vint(self.file, false)?;
        // Track number, two-byte timecode, flags and a non-empty frame.
        if data.end - data.start <= u64::from(width) + 3 {
            return Err(invalid());
        }
        Ok(track == number)
    }
}

pub(super) fn probe(file: &mut (impl Read + Seek), len: u64) -> io::Result<Checked<Probe>> {
    let mut reader = Reader {
        file,
        budget: 100_000,
    };
    let mut root = 0..len;
    let Some((0x1a45dfa3, mut header)) = reader.next(&mut root)? else {
        return Err(invalid());
    };
    let mut webm = false;
    while let Some((id, data)) = reader.next(&mut header)? {
        if id == 0x4282 {
            webm = data.end - data.start == 4 && &read_array::<4>(reader.file)? == b"webm";
        }
    }
    if !webm {
        return Ok(Err(Refusal::other_format(
            "Choose a WebM file or convert the Matroska video to H.264.",
        )));
    }
    let mut video = None;
    let mut sample = false;
    while let Some((id, mut segment)) = reader.next(&mut root)? {
        if id != SEGMENT {
            continue;
        }
        while let Some((id, mut body)) = reader.next(&mut segment)? {
            if id == TRACKS {
                while let Some((id, entry)) = reader.next(&mut body)? {
                    if id == 0xae && video.is_none() {
                        video = reader.track(entry)?;
                    }
                }
            } else if id == CLUSTER
                && !sample
                && let Some((number, _)) = &video
            {
                sample = reader.video_sample(body, *number)?;
            }
        }
    }
    let Some((_, codec)) = video.filter(|_| sample) else {
        return Ok(Err(TRUNCATED.into()));
    };
    if !matches!(codec.as_str(), "V_VP8" | "V_VP9" | "V_AV1") {
        return Ok(Err(Refusal::other_format(
            "Choose a WebM video with VP8, VP9 or AV1.",
        )));
    }
    Ok(Ok(Probe {
        kind: "video",
        mime: "video/webm",
        width: None,
        height: None,
        duration_ms: None,
        codec: Some(codec),
    }))
}
