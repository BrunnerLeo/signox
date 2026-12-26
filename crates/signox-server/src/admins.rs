//! Separate sign-ins for trusted operators of this installation. All accounts
//! have the same administrative authority. There is no tenant boundary here.

use axum::{Json, extract::State, http::StatusCode};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::{
    app::Ctx,
    auth::{self, Admin, ClientIp},
    db::is_unique_violation,
    error::{ApiError, ApiResult, Id, Input},
    ratelimit::Limit,
    util::{clean_label, now_ms},
};

#[derive(Serialize)]
pub struct Account {
    id: i64,
    username: String,
    created_at: i64,
    current: bool,
}

pub async fn list(State(app): State<Ctx>, admin: Admin) -> ApiResult<Json<Vec<Account>>> {
    app.db
        .call(move |conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT id, username, created_at FROM users ORDER BY username COLLATE NOCASE",
            )?;
            Ok(Json(
                stmt.query_map([], |r| {
                    let id = r.get(0)?;
                    Ok(Account {
                        id,
                        username: r.get(1)?,
                        created_at: r.get(2)?,
                        current: id == admin.user_id,
                    })
                })?
                .collect::<Result<_, _>>()?,
            ))
        })
        .await
}

#[derive(Deserialize)]
pub struct Create {
    username: String,
    password: String,
    current_password: String,
}

pub async fn create(
    State(app): State<Ctx>,
    admin: Admin,
    ClientIp(ip): ClientIp,
    Input(input): Input<Create>,
) -> ApiResult<(StatusCode, Json<Account>)> {
    app.limits.check(Limit::Password, ip)?;
    let username = clean_label(&input.username, 64)
        .ok_or_else(|| ApiError::invalid("username", "Enter a username of up to 64 characters."))?;
    auth::check_password_rules(&input.password)?;
    admin.confirm(&app, input.current_password).await?;
    let hash = app.hashing(move || auth::hash(&input.password)).await??;
    app.db
        .change(admin, "Added administrator", None, move |conn| {
            let created_at = now_ms();
            conn.execute(
                "INSERT INTO users (username,password_hash,created_at) VALUES (?1,?2,?3)",
                params![username, hash, created_at],
            )
            .map_err(|e| {
                if is_unique_violation(&e) {
                    ApiError::invalid("username", "This username is already in use.")
                } else {
                    e.into()
                }
            })?;
            let account = Account {
                id: conn.last_insert_rowid(),
                username,
                created_at,
                current: false,
            };
            Ok((StatusCode::CREATED, Json(account)))
        })
        .await
}

#[derive(Deserialize)]
pub struct Remove {
    current_password: String,
    username: String,
    created_at: i64,
}

pub async fn remove(
    State(app): State<Ctx>,
    admin: Admin,
    ClientIp(ip): ClientIp,
    Id(id): Id,
    Input(input): Input<Remove>,
) -> ApiResult<StatusCode> {
    if id == admin.user_id {
        return Err(ApiError::conflict(
            "cannot_remove_self",
            "You cannot remove your own account.",
        ));
    }
    app.limits.check(Limit::Password, ip)?;
    admin.confirm(&app, input.current_password).await?;
    // The acting account must still exist inside the lock. Deleting the
    // other account cascades to its sessions. Guard against SQLite id reuse.
    app.db
        .change(admin, "Removed administrator", Some(id), move |conn| {
            if conn.execute(
                "DELETE FROM users WHERE id = ?1 AND username = ?2 AND created_at = ?3",
                params![id, input.username, input.created_at],
            )? != 1
            {
                return Err(ApiError::conflict(
                    "account_changed",
                    "This account changed. Refresh the list and try again.",
                ));
            }
            Ok(StatusCode::NO_CONTENT)
        })
        .await
}
