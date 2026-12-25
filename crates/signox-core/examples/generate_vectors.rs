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
    for n in 0..600 {
        let tz_name = zones[rng.below(zones.len() as u64) as usize];
        // Half of the cases sit close to a DST change.
        let base: Timestamp = match rng.below(6) {
            0 => "2026-03-29T00:00:00Z",
            1 => "2026-10-25T00:00:00Z",
            2 => "2026-04-04T14:00:00Z",
            3 => "2026-11-01T05:00:00Z",
            4 => "2026-12-31T12:00:00Z",
            _ => "2028-02-28T18:00:00Z",
        }
        .parse()
        .unwrap();
        let now = base.as_millisecond() + rng.below(3 * 1440) as i64 * 60_000 - 1440 * 60_000;
        let day = |rng: &mut Rng| {
            let offset = rng.below(12) as i64 - 6;
            Timestamp::from_millisecond(now + offset * 86_400_000)
                .unwrap()
                .to_string()[..10]
                .to_string()
        };
        let time = |rng: &mut Rng| format!("{:02}:{:02}", rng.below(24), rng.below(4) * 15);
        let mut schedules: Vec<Value> = Vec::new();
        for id in 1..=rng.below(5) {
            let rule = if rng.below(3) == 0 {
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
        let r = resolve(&parsed, Some(1), &time_zone(tz_name).unwrap(), now, |_| {
            true
        });
        let iso = |ms: i64| Timestamp::from_millisecond(ms).unwrap().to_string();
        cases.push(
            json!({"name": format!("generated {n}"), "tz": tz_name, "default": 1,
            "schedules": schedules, "now": iso(now), "schedule": r.schedule_id,
            "playlist": r.playlist_id, "until": r.until_ms.map(iso)}),
        );
    }
    println!("{{\"cases\": [");
    let lines: Vec<String> = cases.iter().map(Value::to_string).collect();
    println!("{}\n]}}", lines.join(",\n"));
}
