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
    assert_eq!(
        run(include_str!("../../../testdata/schedule-vectors.json")),
        27
    );
}

#[test]
fn generated_vectors() {
    // Pins today's behaviour; the Kotlin port must agree with every case.
    assert_eq!(
        run(include_str!(
            "../../../testdata/schedule-vectors-generated.json"
        )),
        600
    );
}

#[test]
fn generated_cases_cover_open_windows_near_both_changes_in_each_zone() {
    let file: File = serde_json::from_str(include_str!(
        "../../../testdata/schedule-vectors-generated.json"
    ))
    .unwrap();
    assert!(file.cases.iter().all(|c| !c.schedules.is_empty()));
    assert!(file.cases.iter().filter(|c| c.default.is_none()).count() >= 100);
    assert!(
        file.cases
            .iter()
            .filter(|c| !c.unplayable.is_empty())
            .count()
            >= 100
    );
    for zone in [
        "Europe/Berlin",
        "America/New_York",
        "America/St_Johns",
        "Australia/Lord_Howe",
        "Pacific/Auckland",
    ] {
        let tz = time_zone(zone).unwrap();
        let (mut spring, mut autumn) = (0, 0);
        for case in file
            .cases
            .iter()
            .filter(|c| c.tz == zone && c.schedule.is_some())
        {
            let offset = |hours: i64| {
                tz.to_offset(
                    Timestamp::from_millisecond(case.now.as_millisecond() + hours * 3_600_000)
                        .unwrap(),
                )
            };
            match offset(-36).cmp(&offset(36)) {
                std::cmp::Ordering::Less => spring += 1,
                std::cmp::Ordering::Greater => autumn += 1,
                std::cmp::Ordering::Equal => {}
            }
        }
        assert!(
            spring >= 20 && autumn >= 20,
            "{zone}: {spring} spring and {autumn} autumn"
        );
    }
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
fn timeline_matches_independent_point_resolutions_even_across_coincident_boundaries() {
    for (json, hours) in [
        (
            include_str!("../../../testdata/schedule-vectors.json"),
            31 * 24,
        ),
        (
            include_str!("../../../testdata/schedule-vectors-generated.json"),
            11 * 24,
        ),
    ] {
        let file: File = serde_json::from_str(json).unwrap();
        for case in file.cases {
            let tz = time_zone(&case.tz).unwrap();
            // Put each reference instant on the first batch boundary. The
            // generated DST cases span three batches, including both sides
            // of each transition and overnight rules that cross a boundary.
            let from = case.now.as_millisecond() - 5 * 86_400_000;
            let to = from + hours * 3_600_000_i64;
            let playable = |id| !case.unplayable.contains(&id);
            let mut cursor = from;
            let mut expected = Vec::<signox_core::Segment>::new();
            while cursor < to {
                let r = resolve(&case.schedules, case.default, &tz, cursor, playable);
                let end = r.until_ms.unwrap_or(to).min(to);
                if let Some(last) = expected.last_mut()
                    && (last.schedule_id, last.playlist_id) == (r.schedule_id, r.playlist_id)
                {
                    last.end_ms = end;
                } else {
                    expected.push(signox_core::Segment {
                        start_ms: cursor,
                        end_ms: end,
                        schedule_id: r.schedule_id,
                        playlist_id: r.playlist_id,
                    });
                }
                cursor = end;
            }
            for limit in [0, 1, 200] {
                assert_eq!(
                    timeline(
                        &case.schedules,
                        case.default,
                        &tz,
                        from,
                        to,
                        limit,
                        playable
                    ),
                    expected[..expected.len().min(limit)],
                    "{}",
                    case.name
                );
            }
        }
    }
}

#[test]
fn hidden_boundaries_do_not_rescan_every_schedule() {
    let tz = time_zone("UTC").unwrap();
    let from = "2026-03-02T00:00:00Z"
        .parse::<Timestamp>()
        .unwrap()
        .as_millisecond();
    let mut schedules = vec![weekly(1, 1, 100, "00:00", "00:00")];
    for i in 1..=500 {
        schedules.push(weekly(
            i + 1,
            2,
            1,
            &format!("{:02}:{:02}", i / 60, i % 60),
            "23:59",
        ));
    }
    let checks = std::cell::Cell::new(0);
    let start = std::time::Instant::now();
    let segments = timeline(&schedules, None, &tz, from, from + 86_400_000, 200, |_| {
        checks.set(checks.get() + 1);
        true
    });
    eprintln!(
        "501 overlapping schedules: {} playability checks in {:?}",
        checks.get(),
        start.elapsed()
    );
    assert_eq!(segments.len(), 1);
    assert_eq!(segments[0].playlist_id, Some(1));
    assert!(checks.get() <= schedules.len());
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
