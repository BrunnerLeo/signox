//! Tells the administrator through a webhook when a display stops making
//! contact, and when it returns.

use std::time::Duration;

use rusqlite::params;
use serde_json::json;

use crate::{app::Ctx, devices::ONLINE_MS, error::ApiResult, settings, webhook};

const INTERVAL: Duration = Duration::from_secs(30);

struct Alert {
    device: i64,
    name: String,
    event: &'static str,
    text: String,
    /// The value of `offline_alert_at` once the alert has been delivered.
    mark: Option<i64>,
}

fn span(ms: i64) -> String {
    let minutes = (ms / 60_000).max(1);
    let (n, unit) = match minutes {
        ..120 => (minutes, "minute"),
        120..2880 => (minutes / 60, "hour"),
        _ => (minutes / 1440, "day"),
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

/// Checks all displays once and sends what is due. Returns the number of
/// alerts delivered.
pub async fn check(app: &Ctx, now: i64) -> ApiResult<usize> {
    let state = app.clone();
    let (url, alerts) = app
        .db
        .call(move |c| {
            let settings = settings::load(c)?;
            let Some(url) = settings.alert_webhook_url else {
                return Ok((String::new(), Vec::new()));
            };
            let after = settings.alert_after_minutes * 60_000;
            let mut alerts = Vec::new();
            let mut query = c.prepare_cached(
                "SELECT id, name, last_seen_at, offline_alert_at FROM devices WHERE token_hash IS NOT NULL",
            )?;
            let mut rows = query.query([])?;
            while let Some(r) = rows.next()? {
                let (device, name): (i64, String) = (r.get(0)?, r.get(1)?);
                let stored: Option<i64> = r.get(2)?;
                let alerted: Option<i64> = r.get(3)?;
                // A display that never made contact is not missing yet.
                let Some(seen) = stored.max(state.last_seen(device)) else {
                    continue;
                };
                // After a restart of the CMS the displays need a moment to return.
                let silent = now - seen.max(state.started_at);
                match alerted {
                    None if silent >= after => alerts.push(Alert {
                        device,
                        event: "display_offline",
                        text: format!("Display “{name}” has been offline for {}.", span(now - seen)),
                        name,
                        mark: Some(seen),
                    }),
                    Some(since) if now - seen < ONLINE_MS => alerts.push(Alert {
                        device,
                        event: "display_online",
                        text: format!("Display “{name}” is back online. It was offline for {}.", span(seen - since)),
                        name,
                        mark: None,
                    }),
                    _ => {}
                }
            }
            Ok((url, alerts))
        })
        .await?;

    let mut sent = 0;
    for alert in alerts {
        let body = json!({
            "event": alert.event,
            "text": alert.text,
            "display": { "id": alert.device, "name": alert.name },
        });
        if let Err(problem) = webhook::post_json(&url, &body).await {
            // Stays due and is tried again at the next check.
            tracing::warn!(event = alert.event, display = alert.device, %problem, "could not deliver an alert");
            continue;
        }
        app.db
            .call(move |c| {
                c.execute(
                    "UPDATE devices SET offline_alert_at = ?2 WHERE id = ?1",
                    params![alert.device, alert.mark],
                )?;
                Ok(())
            })
            .await?;
        sent += 1;
    }
    Ok(sent)
}

/// Runs until the server stops.
pub async fn run(app: Ctx) {
    let mut stopping = app.stopping.subscribe();
    loop {
        tokio::select! {
            _ = tokio::time::sleep(INTERVAL) => {}
            _ = stopping.wait_for(|s| *s) => return,
        }
        if let Err(e) = check(&app, crate::util::now_ms()).await {
            tracing::warn!(error = %e.message, "could not check the displays for alerts");
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn spans() {
        let minutes = |n: i64| super::span(n * 60_000);
        assert_eq!(minutes(0), "1 minute");
        assert_eq!(minutes(5), "5 minutes");
        assert_eq!(minutes(119), "119 minutes");
        assert_eq!(minutes(120), "2 hours");
        assert_eq!(minutes(3 * 1440 + 5), "3 days");
    }
}
