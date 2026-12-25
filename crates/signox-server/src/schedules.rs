use axum::{Json, extract::State, http::StatusCode};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};
use signox_core::Rule;

use crate::{
    app::Ctx,
    auth::Admin,
    error::{ApiError, ApiResult, Id, Input},
    playlists,
    util::{clean_label, now_ms},
};

#[derive(Serialize)]
pub struct Schedule {
    id: i64,
    name: String,
    playlist_id: i64,
    priority: i64,
    enabled: bool,
    all_devices: bool,
    device_ids: Vec<i64>,
    rule: Rule,
}

const SELECT: &str = "SELECT id, name, playlist_id, priority, enabled, all_devices, rule,
    (SELECT json_group_array(device_id) FROM schedule_devices WHERE schedule_id = schedules.id) FROM schedules";

fn from_row(r: &Row) -> rusqlite::Result<Schedule> {
    Ok(Schedule {
        id: r.get(0)?,
        name: r.get(1)?,
        playlist_id: r.get(2)?,
        priority: r.get(3)?,
        enabled: r.get(4)?,
        all_devices: r.get(5)?,
        rule: parse_rule(6, &r.get::<_, String>(6)?)?,
        device_ids: serde_json::from_str(&r.get::<_, String>(7)?).unwrap_or_default(),
    })
}

pub fn parse_rule(column: usize, json: &str) -> rusqlite::Result<Rule> {
    serde_json::from_str(json).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(column, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn find(conn: &Connection, id: i64) -> ApiResult<Schedule> {
    conn.prepare_cached(&format!("{SELECT} WHERE id = ?1"))?
        .query_row([id], from_row)
        .optional()?
        .ok_or_else(|| ApiError::not_found("schedule"))
}

pub async fn list(State(app): State<Ctx>, _: Admin) -> ApiResult<Json<Vec<Schedule>>> {
    app.db
        .call(|c| {
            let mut query = c.prepare_cached(&format!("{SELECT} ORDER BY priority DESC, name"))?;
            Ok(Json(
                query.query_map([], from_row)?.collect::<Result<_, _>>()?,
            ))
        })
        .await
}

#[derive(Deserialize)]
pub struct ScheduleInput {
    name: String,
    playlist_id: i64,
    priority: i64,
    enabled: bool,
    all_devices: bool,
    #[serde(default)]
    device_ids: Vec<i64>,
    rule: Rule,
}

impl ScheduleInput {
    fn save(&self, tx: &Transaction, id: Option<i64>) -> ApiResult<i64> {
        let name = clean_label(&self.name, 100)
            .ok_or_else(|| ApiError::invalid("name", "Enter a name of up to 100 characters."))?;
        if !(0..=100).contains(&self.priority) {
            return Err(ApiError::invalid(
                "priority",
                "The priority must be between 0 and 100.",
            ));
        }
        self.rule
            .validate()
            .map_err(|e| ApiError::invalid(e.field, format!("This value {}.", e.message)))?;
        playlists::require(tx, "playlist_id", self.playlist_id)?;
        if !self.all_devices && self.device_ids.is_empty() {
            return Err(ApiError::invalid(
                "device_ids",
                "Choose at least one display.",
            ));
        }
        let rule = serde_json::to_string(&self.rule).map_err(ApiError::internal)?;
        let id = match id {
            None => {
                tx.execute(
                    "INSERT INTO schedules (name, playlist_id, priority, enabled, all_devices, rule, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![name, self.playlist_id, self.priority, self.enabled, self.all_devices, rule, now_ms()],
                )?;
                tx.last_insert_rowid()
            }
            Some(id) => {
                let updated = tx.execute(
                    "UPDATE schedules SET name = ?2, playlist_id = ?3, priority = ?4, enabled = ?5,
                     all_devices = ?6, rule = ?7 WHERE id = ?1",
                    params![
                        id,
                        name,
                        self.playlist_id,
                        self.priority,
                        self.enabled,
                        self.all_devices,
                        rule
                    ],
                )?;
                if updated == 0 {
                    return Err(ApiError::not_found("schedule"));
                }
                tx.execute("DELETE FROM schedule_devices WHERE schedule_id = ?1", [id])?;
                id
            }
        };
        if !self.all_devices {
            for device in &self.device_ids {
                let added = tx.execute(
                    "INSERT OR IGNORE INTO schedule_devices (schedule_id, device_id)
                     SELECT ?1, id FROM devices WHERE id = ?2",
                    [id, *device],
                )?;
                let known = added == 1
                    || tx.query_row(
                        "SELECT EXISTS (SELECT 1 FROM devices WHERE id = ?1)",
                        [device],
                        |r| r.get(0),
                    )?;
                if !known {
                    return Err(ApiError::invalid(
                        "device_ids",
                        "One of the displays no longer exists.",
                    ));
                }
            }
        }
        Ok(id)
    }
}

pub async fn create(
    State(app): State<Ctx>,
    _: Admin,
    Input(input): Input<ScheduleInput>,
) -> ApiResult<(StatusCode, Json<Schedule>)> {
    let schedule = save(&app, None, input).await?;
    Ok((StatusCode::CREATED, Json(schedule)))
}

pub async fn update(
    State(app): State<Ctx>,
    _: Admin,
    Id(id): Id,
    Input(input): Input<ScheduleInput>,
) -> ApiResult<Json<Schedule>> {
    Ok(Json(save(&app, Some(id), input).await?))
}

async fn save(app: &Ctx, id: Option<i64>, input: ScheduleInput) -> ApiResult<Schedule> {
    let schedule = app
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            let id = input.save(&tx, id)?;
            tx.commit()?;
            find(conn, id)
        })
        .await?;
    app.changed();
    Ok(schedule)
}

pub async fn remove(State(app): State<Ctx>, _: Admin, Id(id): Id) -> ApiResult<StatusCode> {
    app.db
        .call(
            move |conn| match conn.execute("DELETE FROM schedules WHERE id = ?1", [id])? {
                0 => Err(ApiError::not_found("schedule")),
                _ => Ok(()),
            },
        )
        .await?;
    app.changed();
    Ok(StatusCode::NO_CONTENT)
}
