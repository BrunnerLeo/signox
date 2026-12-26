use std::{collections::BTreeMap, fmt};

use jiff::{
    Timestamp, ToSpan,
    civil::{Date, DateTime, Time},
    tz::TimeZone,
};
use serde::{Deserialize, Serialize};

/// When a schedule is active. All values are wall-clock times in the timezone
/// of the display that evaluates them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Rule {
    /// A single window, `YYYY-MM-DDTHH:MM`, end exclusive.
    Once { start: String, end: String },
    /// A window repeated on the given ISO weekdays (Monday = 1 ... Sunday = 7).
    ///
    /// If `end_time <= start_time` the window ends on the following day, so
    /// equal times mean a full day. The weekday and the validity dates apply
    /// to the day on which the window starts.
    Weekly {
        days: Vec<u8>,
        start_time: String,
        end_time: String,
        #[serde(default)]
        valid_from: Option<String>,
        #[serde(default)]
        valid_until: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Schedule {
    pub id: i64,
    pub playlist_id: i64,
    pub priority: i64,
    pub rule: Rule,
}

type Rank = (i64, i64, i64);

impl Schedule {
    fn rank(&self, start_ms: i64) -> Rank {
        (self.priority, start_ms, self.id)
    }
}

/// The outcome of evaluating all schedules at one instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resolution {
    /// `None` when the default playlist applies.
    pub schedule_id: Option<i64>,
    pub playlist_id: Option<i64>,
    /// The next instant at which any window opens or closes.
    pub until_ms: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Segment {
    pub start_ms: i64,
    pub end_ms: i64,
    pub schedule_id: Option<i64>,
    pub playlist_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleError {
    pub field: &'static str,
    pub message: &'static str,
}

impl fmt::Display for RuleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}

impl std::error::Error for RuleError {}

fn err<T>(field: &'static str, message: &'static str) -> Result<T, RuleError> {
    Err(RuleError { field, message })
}

/// Looks up an IANA timezone in the bundled database.
pub fn time_zone(name: &str) -> Option<TimeZone> {
    // Reject anything that is not an IANA-style name (e.g. POSIX TZ strings),
    // because the player resolves the name with java.time.
    let valid = !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'+'));
    if !valid {
        return None;
    }
    TimeZone::get(name).ok()
}

/// Parses strictly by shape first, so Rust and Kotlin accept the same input.
fn shape(text: &str, pattern: &str) -> bool {
    text.len() == pattern.len()
        && text.bytes().zip(pattern.bytes()).all(|(t, p)| match p {
            b'0' => t.is_ascii_digit(),
            other => t == other,
        })
}

fn parse_time(text: &str) -> Option<Time> {
    if !shape(text, "00:00") {
        return None;
    }
    Time::new(text[..2].parse().ok()?, text[3..].parse().ok()?, 0, 0).ok()
}

fn parse_date(text: &str) -> Option<Date> {
    if !shape(text, "0000-00-00") {
        return None;
    }
    Date::new(
        text[..4].parse().ok()?,
        text[5..7].parse().ok()?,
        text[8..].parse().ok()?,
    )
    .ok()
}

fn parse_date_time(text: &str) -> Option<DateTime> {
    if !shape(text, "0000-00-00T00:00") {
        return None;
    }
    Some(parse_date(&text[..10])?.to_datetime(parse_time(&text[11..])?))
}

#[derive(Debug, Clone, Copy)]
enum Parsed {
    Once {
        start: DateTime,
        end: DateTime,
    },
    Weekly {
        day_mask: u8,
        start: Time,
        end: Time,
        from: Option<Date>,
        until: Option<Date>,
    },
}

impl Rule {
    pub fn validate(&self) -> Result<(), RuleError> {
        self.parse().map(|_| ())
    }

    fn parse(&self) -> Result<Parsed, RuleError> {
        match self {
            Rule::Once { start, end } => {
                let Some(start) = parse_date_time(start) else {
                    return err(
                        "start",
                        "Enter a start date and time like 2026-01-31T18:00.",
                    );
                };
                let Some(end) = parse_date_time(end) else {
                    return err("end", "Enter an end date and time like 2026-01-31T18:00.");
                };
                if end <= start {
                    return err("end", "Choose an end time after the start.");
                }
                Ok(Parsed::Once { start, end })
            }
            Rule::Weekly {
                days,
                start_time,
                end_time,
                valid_from,
                valid_until,
            } => {
                if days.is_empty() {
                    return err("days", "Select at least one weekday.");
                }
                let mut day_mask = 0u8;
                for day in days {
                    if !(1..=7).contains(day) {
                        return err("days", "Use weekdays from 1 (Monday) to 7 (Sunday).");
                    }
                    day_mask |= 1 << (day - 1);
                }
                let Some(start) = parse_time(start_time) else {
                    return err("start_time", "Enter a start time like 09:00.");
                };
                let Some(end) = parse_time(end_time) else {
                    return err("end_time", "Enter an end time like 17:30.");
                };
                let date = |value: &Option<String>, field| match value {
                    None => Ok(None),
                    Some(text) => match parse_date(text) {
                        Some(date) => Ok(Some(date)),
                        None => err(field, "Enter a date like 2026-01-31."),
                    },
                };
                let from = date(valid_from, "valid_from")?;
                let until = date(valid_until, "valid_until")?;
                if let (Some(from), Some(until)) = (from, until)
                    && until < from
                {
                    return err(
                        "valid_until",
                        "Choose a last day on or after the first day.",
                    );
                }
                Ok(Parsed::Weekly {
                    day_mask,
                    start,
                    end,
                    from,
                    until,
                })
            }
        }
    }
}

/// Local time to instant. Times skipped by a DST change move forward by the
/// length of the gap; repeated times use the first occurrence. This matches
/// `ZonedDateTime.of` in java.time.
fn instant(local: DateTime, tz: &TimeZone) -> Option<i64> {
    tz.to_ambiguous_zoned_datetime(local)
        .compatible()
        .ok()
        .map(|z| z.timestamp().as_millisecond())
}

impl Parsed {
    /// Calls `visit(start_ms, end_ms)` for every window that could contain
    /// `now` or be the next one after it.
    fn windows(&self, tz: &TimeZone, today: Date, mut visit: impl FnMut(i64, i64)) {
        let mut emit = |start: DateTime, end: DateTime| {
            if let (Some(start), Some(end)) = (instant(start, tz), instant(end, tz))
                && start < end
            {
                visit(start, end);
                return true;
            }
            false
        };
        match *self {
            Parsed::Once { start, end } => {
                emit(start, end);
            }
            Parsed::Weekly {
                day_mask,
                start,
                end,
                from,
                until,
            } => {
                let Ok(yesterday) = today.checked_sub(1.day()) else {
                    return;
                };
                let first = from.map_or(yesterday, |from| from.max(yesterday));
                // Yesterday, today and one week normally suffice. If the
                // next window vanishes in a clock gap, its replacement can
                // be 14 days from today. Still respect the last valid day.
                let mut skipped = false;
                for offset in 0..16 {
                    if offset == 9 && !skipped {
                        break;
                    }
                    let Ok(day) = first.checked_add(offset.days()) else {
                        return;
                    };
                    if until.is_some_and(|until| day > until) {
                        return;
                    }
                    let bit = 1 << (day.weekday().to_monday_one_offset() - 1);
                    if day_mask & bit == 0 {
                        continue;
                    }
                    let end_day = if end <= start {
                        match day.checked_add(1.day()) {
                            Ok(next) => next,
                            Err(_) => return,
                        }
                    } else {
                        day
                    };
                    if !emit(day.to_datetime(start), end_day.to_datetime(end)) {
                        skipped = true;
                    }
                }
            }
        }
    }
}

/// Decides what to show at `now_ms`.
///
/// Among the open windows whose playlist is `playable`, the highest priority
/// wins; ties go to the window that opened most recently, then to the highest
/// schedule id. With no open window the default playlist applies. Schedules
/// with invalid rules are ignored.
pub fn resolve(
    schedules: &[Schedule],
    default_playlist: Option<i64>,
    tz: &TimeZone,
    now_ms: i64,
    playable: impl Fn(i64) -> bool,
) -> Resolution {
    let default = default_playlist.filter(|id| playable(*id));
    let Ok(now) = Timestamp::from_millisecond(now_ms) else {
        return Resolution {
            schedule_id: None,
            playlist_id: default,
            until_ms: None,
        };
    };
    let today = tz.to_datetime(now).date();
    let mut until: Option<i64> = None;
    let mut best: Option<(Rank, i64)> = None;

    for schedule in schedules {
        let Ok(rule) = schedule.rule.parse() else {
            continue;
        };
        rule.windows(tz, today, |start, end| {
            let boundary = if now_ms < start { start } else { end };
            if boundary > now_ms {
                until = Some(until.map_or(boundary, |u| u.min(boundary)));
            }
            if start <= now_ms && now_ms < end && playable(schedule.playlist_id) {
                let rank = schedule.rank(start);
                if best.is_none_or(|(current, _)| rank > current) {
                    best = Some((rank, schedule.playlist_id));
                }
            }
        });
    }

    match best {
        Some(((_, _, id), playlist)) => Resolution {
            schedule_id: Some(id),
            playlist_id: Some(playlist),
            until_ms: until,
        },
        None => Resolution {
            schedule_id: None,
            playlist_id: default,
            until_ms: until,
        },
    }
}

/// Lists what a display will show between two instants, merging neighbouring
/// segments with the same outcome. Stops after `limit` segments. Playability
/// is constant across the preview. Visit each relevant boundary once, even
/// when hundreds of lower-priority windows never appear on screen.
pub fn timeline(
    schedules: &[Schedule],
    default_playlist: Option<i64>,
    tz: &TimeZone,
    from_ms: i64,
    to_ms: i64,
    limit: usize,
    playable: impl Fn(i64) -> bool,
) -> Vec<Segment> {
    let mut segments: Vec<Segment> = Vec::new();
    if limit == 0 || from_ms >= to_ms {
        return segments;
    }
    let default = default_playlist.filter(|&id| playable(id));
    let rules: Vec<_> = schedules
        .iter()
        .filter_map(|s| Some((s, s.rule.parse().ok()?)))
        .filter(|(s, _)| playable(s.playlist_id))
        .collect();
    // windows() includes yesterday through seven local days ahead. Sweep
    // five elapsed days at a time to allow for offset changes, including a
    // skipped civil day, and bound temporary storage for month-long plans.
    const BATCH_MS: i64 = 5 * 86_400_000;
    let mut events = Vec::new();
    let mut cursor = from_ms;
    while cursor < to_ms {
        let mut batch_end = to_ms;
        if let Ok(now) = Timestamp::from_millisecond(cursor) {
            batch_end = batch_end.min(cursor.saturating_add(BATCH_MS));
            let today = tz.to_datetime(now).date();
            for (s, rule) in &rules {
                rule.windows(tz, today, |start, end| {
                    if start < batch_end && end > cursor {
                        let rank = s.rank(start);
                        events.push((start.max(cursor), rank, Some(s.playlist_id)));
                        if end < batch_end {
                            events.push((end, rank, None));
                        }
                    }
                });
            }
        }
        events.sort_unstable();
        let mut boundaries = events.drain(..).peekable();
        let mut active = BTreeMap::new();
        while cursor < batch_end {
            while let Some((_, rank, playlist)) = boundaries.next_if(|e| e.0 == cursor) {
                if let Some(id) = playlist {
                    active.insert(rank, id);
                } else {
                    active.remove(&rank);
                }
            }
            let end = boundaries.peek().map_or(batch_end, |e| e.0);
            let (schedule_id, playlist_id) = active
                .last_key_value()
                .map_or((None, default), |(&(_, _, id), &list)| {
                    (Some(id), Some(list))
                });
            if let Some(last) = segments.last_mut()
                && (last.schedule_id, last.playlist_id) == (schedule_id, playlist_id)
            {
                last.end_ms = end;
            } else {
                if segments.len() == limit {
                    return segments;
                }
                segments.push(Segment {
                    start_ms: cursor,
                    end_ms: end,
                    schedule_id,
                    playlist_id,
                });
            }
            cursor = end;
        }
    }
    segments
}
