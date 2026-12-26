//! Groups of displays, so that a schedule can name many displays at once.

use axum::{Json, extract::State, http::StatusCode};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::{
    app::Ctx,
    auth::Admin,
    db::is_unique_violation,
    error::{ApiError, ApiResult, Id, Input},
    schedules,
    util::{clean_label, now_ms},
};

#[derive(Serialize)]
pub struct Group {
    #[serde(skip_serializing_if = "String::is_empty")]
    revision: String,
    id: i64,
    name: String,
    device_ids: Vec<i64>,
}

const SELECT: &str = "SELECT id, name,
    (SELECT json_group_array(device_id ORDER BY device_id) FROM device_group_members WHERE group_id = device_groups.id)
    FROM device_groups";

fn from_row(r: &Row) -> rusqlite::Result<Group> {
    let mut group = Group {
        revision: String::new(),
        id: r.get(0)?,
        name: r.get(1)?,
        device_ids: serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default(),
    };
    group.revision = crate::util::edit_revision(&group)?;
    Ok(group)
}

fn find(conn: &Connection, id: i64) -> ApiResult<Group> {
    conn.prepare_cached(&format!("{SELECT} WHERE id = ?1"))?
        .query_row([id], from_row)
        .optional()?
        .ok_or_else(|| ApiError::not_found("group"))
}

pub async fn list(State(app): State<Ctx>, _: Admin) -> ApiResult<Json<Vec<Group>>> {
    app.db
        .call(|c| {
            let mut query = c.prepare_cached(&format!("{SELECT} ORDER BY name"))?;
            Ok(Json(
                query.query_map([], from_row)?.collect::<Result<_, _>>()?,
            ))
        })
        .await
}

#[derive(Deserialize)]
pub struct GroupInput {
    revision: Option<String>,
    name: String,
    #[serde(default)]
    device_ids: Vec<i64>,
}

impl GroupInput {
    fn save(&self, tx: &Transaction, id: Option<i64>) -> ApiResult<i64> {
        let name = clean_label(&self.name, 100)
            .ok_or_else(|| ApiError::invalid("name", "Enter a name of up to 100 characters."))?;
        let taken = |e: rusqlite::Error| match is_unique_violation(&e) {
            true => ApiError::invalid("name", "Another group has this name."),
            false => e.into(),
        };
        let id = match id {
            None => {
                tx.execute(
                    "INSERT INTO device_groups (name, created_at) VALUES (?1, ?2)",
                    params![name, now_ms()],
                )
                .map_err(taken)?;
                tx.last_insert_rowid()
            }
            Some(id) => {
                if let Some(expected) = &self.revision {
                    crate::util::check_revision(expected, &find(tx, id)?.revision)?;
                }
                let updated = tx
                    .execute(
                        "UPDATE device_groups SET name = ?2 WHERE id = ?1",
                        params![id, name],
                    )
                    .map_err(taken)?;
                if updated == 0 {
                    return Err(ApiError::not_found("group"));
                }
                tx.execute("DELETE FROM device_group_members WHERE group_id = ?1", [id])?;
                id
            }
        };
        for device in &self.device_ids {
            let known: bool = tx.query_row(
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
            tx.execute(
                "INSERT OR IGNORE INTO device_group_members (group_id, device_id) VALUES (?1, ?2)",
                [id, *device],
            )?;
        }
        Ok(id)
    }
}

async fn save(app: &Ctx, admin: Admin, id: Option<i64>, input: GroupInput) -> ApiResult<Group> {
    let group = app
        .db
        .change(
            admin,
            if id.is_some() {
                "Updated group"
            } else {
                "Created group"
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
    Ok(group)
}

pub async fn create(
    State(app): State<Ctx>,
    admin: Admin,
    Input(input): Input<GroupInput>,
) -> ApiResult<(StatusCode, Json<Group>)> {
    Ok((
        StatusCode::CREATED,
        Json(save(&app, admin, None, input).await?),
    ))
}

pub async fn update(
    State(app): State<Ctx>,
    admin: Admin,
    Id(id): Id,
    Input(input): Input<GroupInput>,
) -> ApiResult<Json<Group>> {
    Ok(Json(save(&app, admin, Some(id), input).await?))
}

/// Deletes a group, not its displays. Schedules that applied only to it are
/// switched off, so that they do not silently match nothing.
pub async fn remove(State(app): State<Ctx>, admin: Admin, Id(id): Id) -> ApiResult<StatusCode> {
    app.db
        .change(admin, "Removed group", Some(id), move |conn| {
            let tx = conn.transaction()?;
            if tx.execute("DELETE FROM device_groups WHERE id = ?1", [id])? == 0 {
                return Err(ApiError::not_found("group"));
            }
            schedules::disable_without_target(&tx)?;
            tx.commit()?;
            Ok(())
        })
        .await?;
    app.changed();
    Ok(StatusCode::NO_CONTENT)
}
