use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        })
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

/// Fingerprint only the editable fields. A player heartbeat or a change of
/// playlist usage must not invalidate an open editor.
pub fn edit_revision(fields: &impl serde::Serialize) -> rusqlite::Result<String> {
    let bytes = serde_json::to_vec(fields)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    Ok(sha256_hex(&bytes))
}

pub fn check_revision(expected: &str, actual: &str) -> crate::error::ApiResult<()> {
    if expected != actual {
        return Err(crate::error::ApiError::conflict(
            "stale_edit",
            "This changed while you were editing. Copy your changes and reload the page before saving.",
        ));
    }
    Ok(())
}

/// Canonical on-disk names for content hashes and private upload files.
pub fn is_hex_256(name: &str) -> bool {
    name.len() == 64
        && name
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).expect("the operating system provides randomness");
    bytes
}

/// A 256-bit random secret.
pub fn secret() -> String {
    hex(&random::<32>())
}

/// Characters that are hard to confuse when read from across a room.
const CODE_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

pub fn pairing_code() -> String {
    random::<6>()
        .iter()
        .map(|b| CODE_ALPHABET[usize::from(b % 32)] as char)
        .collect()
}

/// Trims a user-supplied label and rejects empty, long or control-character
/// input.
pub fn clean_label(text: &str, max_chars: usize) -> Option<String> {
    let text = text.trim();
    let ok = !text.is_empty()
        && text.chars().count() <= max_chars
        && !text.chars().any(char::is_control);
    ok.then(|| text.to_owned())
}
