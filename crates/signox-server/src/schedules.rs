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
    #[serde(skip_serializing_if = "String::is_empty")]
    revision: String,
    id: i64,
    name: String,
    playlist_id: i64,
    priority: i64,
    enabled: bool,
    all_devices: bool,
    device_ids: Vec<i64>,
    group_ids: Vec<i64>,
    rule: Rule,
}

const SELECT: &str = "SELECT id, name, playlist_id, priority, enabled, all_devices, rule,
    (SELECT json_group_array(device_id ORDER BY device_id) FROM schedule_devices WHERE schedule_id = schedules.id),
    (SELECT json_group_array(group_id ORDER BY group_id) FROM schedule_groups WHERE schedule_id = schedules.id) FROM schedules";

/// Whether schedule `s` applies to the display `?1`: to all, to it by name, or
/// to one of its groups.
pub const APPLIES: &str = "(s.all_devices
    OR EXISTS (SELECT 1 FROM schedule_devices x WHERE x.schedule_id = s.id AND x.device_id = ?1)
    OR EXISTS (SELECT 1 FROM schedule_groups g JOIN device_group_members m ON m.group_id = g.group_id
               WHERE g.schedule_id = s.id AND m.device_id = ?1))";

/// Switches off the schedules whose last display or group was just deleted, so
/// that they do not silently match nothing.
pub fn disable_without_target(tx: &Transaction) -> rusqlite::Result<usize> {
    tx.execute(
        "UPDATE schedules SET enabled = 0 WHERE all_devices = 0
         AND NOT EXISTS (SELECT 1 FROM schedule_devices WHERE schedule_id = schedules.id)
         AND NOT EXISTS (SELECT 1 FROM schedule_groups WHERE schedule_id = schedules.id)",
        [],
    )
}

fn from_row(r: &Row) -> rusqlite::Result<Schedule> {
    let mut schedule = Schedule {
        revision: String::new(),
        id: r.get(0)?,
        name: r.get(1)?,
        playlist_id: r.get(2)?,
        priority: r.get(3)?,
        enabled: r.get(4)?,
        all_devices: r.get(5)?,
        rule: parse_rule(6, &r.get::<_, String>(6)?)?,
        device_ids: serde_json::from_str(&r.get::<_, String>(7)?).unwrap_or_default(),
        group_ids: serde_json::from_str(&r.get::<_, String>(8)?).unwrap_or_default(),
    };
    schedule.revision = crate::util::edit_revision(&schedule)?;
    Ok(schedule)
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
    revision: Option<String>,
    name: String,
    playlist_id: i64,
    priority: i64,
    enabled: bool,
    all_devices: bool,
    #[serde(default)]
    device_ids: Vec<i64>,
    #[serde(default)]
    group_ids: Vec<i64>,
    rule: Rule,
}

impl ScheduleInput {
    fn save(&self, tx: &Transaction, id: Option<i64>) -> ApiResult<i64> {
        if let (Some(id), Some(expected)) = (id, &self.revision) {
            crate::util::check_revision(expected, &find(tx, id)?.revision)?;
        }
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
        if !self.all_devices && self.device_ids.is_empty() && self.group_ids.is_empty() {
            return Err(ApiError::invalid(
                "device_ids",
                "Choose at least one display or group.",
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
                tx.execute("DELETE FROM schedule_groups WHERE schedule_id = ?1", [id])?;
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
            for group in &self.group_ids {
                let added = tx.execute(
                    "INSERT OR IGNORE INTO schedule_groups (schedule_id, group_id)
                     SELECT ?1, id FROM device_groups WHERE id = ?2",
                    [id, *group],
                )?;
                let known = added == 1
                    || tx.query_row(
                        "SELECT EXISTS (SELECT 1 FROM device_groups WHERE id = ?1)",
                        [group],
                        |r| r.get(0),
                    )?;
                if !known {
                    return Err(ApiError::invalid(
                        "device_ids",
                        "One of the groups no longer exists.",
                    ));
                }
            }
        }
        Ok(id)
    }
}

pub async fn create(
    State(app): State<Ctx>,
    admin: Admin,
    Input(input): Input<ScheduleInput>,
) -> ApiResult<(StatusCode, Json<Schedule>)> {
    let schedule = save(&app, admin, None, input).await?;
    Ok((StatusCode::CREATED, Json(schedule)))
}

pub async fn update(
    State(app): State<Ctx>,
    admin: Admin,
    Id(id): Id,
    Input(input): Input<ScheduleInput>,
) -> ApiResult<Json<Schedule>> {
    Ok(Json(save(&app, admin, Some(id), input).await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Enabled {
    enabled: bool,
}

/// A list toggle must not overwrite edits made since the list was loaded.
pub async fn set_enabled(
    State(app): State<Ctx>,
    admin: Admin,
    Id(id): Id,
    Input(input): Input<Enabled>,
) -> ApiResult<Json<Schedule>> {
    let updated = app
        .db
        .change(admin, "Updated schedule", Some(id), move |c| {
            let current = find(c, id)?;
            if input.enabled
                && !current.all_devices
                && current.device_ids.is_empty()
                && current.group_ids.is_empty()
            {
                return Err(ApiError::invalid(
                    "device_ids",
                    "Choose at least one display or group.",
                ));
            }
            c.execute(
                "UPDATE schedules SET enabled = ?1 WHERE id = ?2",
                params![input.enabled, id],
            )?;
            Ok(Json(find(c, id)?))
        })
        .await?;
    app.changed();
    Ok(updated)
}

async fn save(
    app: &Ctx,
    admin: Admin,
    id: Option<i64>,
    input: ScheduleInput,
) -> ApiResult<Schedule> {
    let schedule = app
        .db
        .change(
            admin,
            if id.is_some() {
                "Updated schedule"
            } else {
                "Created schedule"
            },
            id,
            move |conn| {
                let tx = conn.transaction()?;
                let id = input.save(&tx, id)?;
                tx.commit()?;
                find(conn, id)
            },
        )
        .await?;
    app.changed();
    Ok(schedule)
}

pub async fn remove(State(app): State<Ctx>, admin: Admin, Id(id): Id) -> ApiResult<StatusCode> {
    app.db
        .change(admin, "Removed schedule", Some(id), move |conn| match conn
            .execute("DELETE FROM schedules WHERE id = ?1", [id])?
        {
            0 => Err(ApiError::not_found("schedule")),
            _ => Ok(()),
        })
        .await?;
    app.changed();
    Ok(StatusCode::NO_CONTENT)
}
