//! A bounded history for operators. The action is a fixed description from a
//! handler. Never store request bodies, URLs, credentials or uploaded names.

use axum::{
    Json,
    extract::{Query, State},
};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use crate::{app::Ctx, auth::Admin, db::Db, error::ApiResult, util::now_ms};

pub(crate) fn record(
    conn: &Connection,
    actor: &str,
    action: &'static str,
    subject_id: Option<i64>,
) {
    // The edit may already be committed. A failure to save its history must
    // not prompt a client to retry an operation which already succeeded.
    if let Err(error) = conn.execute(
        "INSERT INTO activity(at, actor, action, subject_id) VALUES (?1, ?2, ?3, ?4)",
        params![now_ms(), actor, action, subject_id],
    ) {
        tracing::warn!(%error, "could not record dashboard activity");
    }
}

impl Db {
    /// Check the session under the same lock as the write. It may have been
    /// invalidated during an upload, conversion or password check.
    pub(crate) async fn change<T: Send + 'static>(
        &self,
        admin: Admin,
        action: &'static str,
        subject_id: Option<i64>,
        write: impl FnOnce(&mut Connection) -> ApiResult<T> + Send + 'static,
    ) -> ApiResult<T> {
        self.call(move |conn| {
            admin.check(conn)?;
            let result = write(conn)?;
            record(conn, &admin.username, action, subject_id);
            Ok(result)
        })
        .await
    }
}

#[derive(Deserialize)]
pub struct Page {
    before: Option<i64>,
}

#[derive(Serialize)]
pub struct Entry {
    id: i64,
    at: i64,
    actor: String,
    action: String,
    subject_id: Option<i64>,
}

pub async fn list(
    State(app): State<Ctx>,
    _: Admin,
    Query(page): Query<Page>,
) -> ApiResult<Json<Vec<Entry>>> {
    app.db
        .call(move |conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT id, at, actor, action, subject_id FROM activity
             WHERE id < ?1 ORDER BY id DESC LIMIT 50",
            )?;
            Ok(Json(
                stmt.query_map([page.before.unwrap_or(i64::MAX)], |r| {
                    Ok(Entry {
                        id: r.get(0)?,
                        at: r.get(1)?,
                        actor: r.get(2)?,
                        action: r.get(3)?,
                        subject_id: r.get(4)?,
                    })
                })?
                .collect::<Result<_, _>>()?,
            ))
        })
        .await
}
