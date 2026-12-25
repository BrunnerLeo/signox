//! Runs the vectors shared with the Kotlin player.

use jiff::Timestamp;
use serde::Deserialize;
use signox_core::{Rule, Schedule, resolve, time_zone, timeline};

#[derive(Deserialize)]
struct File {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    tz: String,
    default: Option<i64>,
    #[serde(default)]
    unplayable: Vec<i64>,
    schedules: Vec<Schedule>,
    now: Timestamp,
    schedule: Option<i64>,
    playlist: Option<i64>,
    until: Option<Timestamp>,
}

fn run(json: &str) -> usize {
    let file: File = serde_json::from_str(json).unwrap();
    for case in &file.cases {
        let tz = time_zone(&case.tz).unwrap();
        let r = resolve(
            &case.schedules,
            case.default,
            &tz,
            case.now.as_millisecond(),
            |id| !case.unplayable.contains(&id),
        );
        assert_eq!(r.schedule_id, case.schedule, "schedule in: {}", case.name);
        assert_eq!(r.playlist_id, case.playlist, "playlist in: {}", case.name);
        assert_eq!(
            r.until_ms
                .map(|ms| Timestamp::from_millisecond(ms).unwrap()),
            case.until,
            "until in: {}",
            case.name
        );
    }
    file.cases.len()
}

#[test]
fn hand_written_vectors() {
    assert!(run(include_str!("../../../testdata/schedule-vectors.json")) >= 24);
}

#[test]
fn generated_vectors() {
    // Pins today's behaviour; the Kotlin port must agree with every case.
    assert!(
        run(include_str!(
            "../../../testdata/schedule-vectors-generated.json"
        )) >= 500
    );
}

fn weekly(id: i64, playlist_id: i64, priority: i64, start: &str, end: &str) -> Schedule {
    Schedule {
        id,
        playlist_id,
        priority,
        rule: Rule::Weekly {
            days: (1..=7).collect(),
            start_time: start.into(),
            end_time: end.into(),
            valid_from: None,
            valid_until: None,
        },
    }
}

#[test]
fn timeline_covers_the_range_without_gaps_and_merges_equal_segments() {
    let tz = time_zone("UTC").unwrap();
    let from = "2026-03-02T00:00:00Z"
        .parse::<Timestamp>()
        .unwrap()
        .as_millisecond();
    let to = from + 24 * 3_600_000;
    // The low-priority window lies inside the other one and never shows.
    let schedules = [
        weekly(1, 2, 50, "09:00", "17:00"),
        weekly(2, 3, 10, "11:00", "12:00"),
    ];
    let segments = timeline(&schedules, Some(1), &tz, from, to, 100, |_| true);
    let playlists: Vec<_> = segments.iter().map(|s| s.playlist_id.unwrap()).collect();
    assert_eq!(playlists, [1, 2, 1]);
    assert_eq!(segments[0].start_ms, from);
    assert_eq!(segments[2].end_ms, to);
    assert!(segments.windows(2).all(|w| w[0].end_ms == w[1].start_ms));
}

#[test]
fn rejects_names_that_java_time_would_not_accept() {
    for name in [
        "",
        "Mars/Olympus",
        "../etc/passwd",
        "EST5EDT,M3.2.0,M11.1.0",
    ] {
        assert!(time_zone(name).is_none(), "{name}");
    }
    assert!(time_zone("Europe/Berlin").is_some());
}

#[test]
fn validation_names_the_offending_field() {
    let rule = Rule::Weekly {
        days: vec![1],
        start_time: "09:00".into(),
        end_time: "24:00".into(),
        valid_from: None,
        valid_until: None,
    };
    assert_eq!(rule.validate().unwrap_err().field, "end_time");
}
