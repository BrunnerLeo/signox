//! Writes pseudo-random cases to stdout for the cross-language comparison:
//! `cargo run -p signox-core --example generate_vectors > testdata/schedule-vectors-generated.json`

use jiff::Timestamp;
use serde_json::{Value, json};
use signox_core::{Schedule, resolve, time_zone};

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

fn main() {
    let zones = [
        "UTC",
        "Europe/Berlin",
        "America/New_York",
        "Asia/Kolkata",
        "Australia/Lord_Howe",
        "Pacific/Auckland",
        "America/St_Johns",
        "Asia/Tokyo",
    ];
    let mut rng = Rng(0x5349_474e_4f58);
    let mut cases = Vec::new();
    // Anchor each transition to its own zone, including the half-hour
    // change on Lord Howe Island and both seasons in the southern hemisphere.
    let year_start: Timestamp = "2026-01-01T00:00:00Z".parse().unwrap();
    let year_end: Timestamp = "2027-01-01T00:00:00Z".parse().unwrap();
    let mut transitions = Vec::new();
    for zone in zones {
        let tz = time_zone(zone).unwrap();
        for change in tz
            .following(year_start)
            .take_while(|t| t.timestamp() < year_end)
        {
            transitions.push((zone, change.timestamp()));
        }
    }
    assert_eq!(transitions.len(), 10);
    for n in 0..600 {
        let (tz_name, base) = if n < 400 {
            transitions[n % transitions.len()]
        } else {
            let day = if n % 2 == 0 {
                "2026-12-31T18:00:00Z"
            } else {
                "2028-02-29T00:00:00Z"
            };
            (
                zones[rng.below(zones.len() as u64) as usize],
                day.parse().unwrap(),
            )
        };
        let spread = if n < 400 { 180 } else { 1440 };
        let now =
            base.as_millisecond() + (rng.below(2 * spread + 1) as i64 - spread as i64) * 60_000;
        let day = |rng: &mut Rng| {
            let offset = rng.below(12) as i64 - 6;
            Timestamp::from_millisecond(now + offset * 86_400_000)
                .unwrap()
                .to_string()[..10]
                .to_string()
        };
        let time = |rng: &mut Rng| format!("{:02}:{:02}", rng.below(24), rng.below(4) * 15);
        let mut schedules: Vec<Value> = Vec::new();
        if n < 400 && (n / transitions.len()) % 4 != 0 {
            schedules.push(json!({"id": 1, "playlist_id": 10, "priority": 0,
                "rule": {"kind":"weekly", "days":[1,2,3,4,5,6,7], "start_time":"00:00","end_time":"00:00"}}));
        }
        for id in 2..=2 + rng.below(4) {
            let rule = if id == 2 && n < 400 {
                let hour = 1 + rng.below(2);
                let time = format!("{hour:02}:{:02}", rng.below(4) * 15);
                json!({"kind":"weekly", "days":[1,2,3,4,5,6,7], "start_time":time, "end_time":"03:45"})
            } else if rng.below(3) == 0 {
                json!({"kind": "once",
                    "start": format!("{}T{}", day(&mut rng), time(&mut rng)),
                    "end": format!("{}T{}", day(&mut rng), time(&mut rng))})
            } else {
                let days: Vec<u64> = (1..=7).filter(|_| rng.below(2) == 0).collect();
                let mut rule = json!({"kind": "weekly", "days": days,
                    "start_time": time(&mut rng), "end_time": time(&mut rng)});
                if rng.below(3) == 0 {
                    rule["valid_from"] = day(&mut rng).into();
                }
                if rng.below(3) == 0 {
                    rule["valid_until"] = day(&mut rng).into();
                }
                rule
            };
            schedules.push(json!({"id": id, "playlist_id": 10 + rng.below(3),
                "priority": rng.below(3), "rule": rule}));
        }
        let parsed: Vec<Schedule> = serde_json::from_value(schedules.clone().into()).unwrap();
        let default = (rng.below(3) != 0).then_some(1);
        let unplayable: Vec<i64> = [1, 11, 12]
            .into_iter()
            .filter(|_| rng.below(4) == 0)
            .collect();
        let r = resolve(&parsed, default, &time_zone(tz_name).unwrap(), now, |id| {
            !unplayable.contains(&id)
        });
        let iso = |ms: i64| Timestamp::from_millisecond(ms).unwrap().to_string();
        cases.push(
            json!({"name": format!("generated {n}"), "tz": tz_name, "default": default, "unplayable": unplayable,
            "schedules": schedules, "now": iso(now), "schedule": r.schedule_id,
            "playlist": r.playlist_id, "until": r.until_ms.map(iso)}),
        );
    }
    println!("{{\"cases\": [");
    let lines: Vec<String> = cases.iter().map(Value::to_string).collect();
    println!("{}\n]}}", lines.join(",\n"));
}
