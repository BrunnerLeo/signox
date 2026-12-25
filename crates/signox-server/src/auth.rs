use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{Arc, LazyLock},
};

use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use axum::{
    Json,
    extract::{ConnectInfo, FromRequestParts, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    app::{App, Ctx},
    error::{ApiError, ApiResult, Input},
    ratelimit::Limit,
    util::{clean_label, now_ms, secret, sha256_hex},
};

const DAY_MS: i64 = 86_400_000;
const SESSION_IDLE_MS: i64 = 7 * DAY_MS;
const SESSION_MAX_MS: i64 = 30 * DAY_MS;
const SESSION_TOUCH_MS: i64 = 5 * 60_000;

/// Browsers send custom headers across origins only after a CORS preflight,
/// which this server never grants.
const CSRF_HEADER: &str = "x-signox-request";

// ---- Passwords -----------------------------------------------------------

/// Argon2id with the crate defaults (19 MiB, 2 passes), as OWASP recommends.
fn hash(password: &str) -> ApiResult<String> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(ApiError::internal)
}

fn verify(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|h| {
        Argon2::default()
            .verify_password(password.as_bytes(), &h)
            .is_ok()
    })
}

/// Compared against when the username is unknown, so that response times do
/// not reveal which usernames exist.
static DUMMY_HASH: LazyLock<String> =
    LazyLock::new(|| hash(&secret()).expect("default parameters are valid"));

impl App {
    /// Runs password hashing off the async threads, at most two at a time to
    /// bound memory use.
    async fn hashing<T: Send + 'static>(
        &self,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> ApiResult<T> {
        let _slot = self
            .hash_slots
            .acquire()
            .await
            .map_err(ApiError::internal)?;
        tokio::task::spawn_blocking(f)
            .await
            .map_err(ApiError::internal)
    }
}

pub fn check_password_rules(password: &str) -> ApiResult<()> {
    match password.chars().count() {
        0..12 => Err(ApiError::invalid("password", "Use at least 12 characters.")),
        // Bounds the work for one request; Argon2 itself has no such limit.
        257.. => Err(ApiError::invalid("password", "Use at most 256 characters.")),
        _ => Ok(()),
    }
}

/// Creates the user or replaces the password, and ends all sessions.
pub fn set_password(conn: &mut Connection, username: &str, password: &str) -> ApiResult<()> {
    let username = clean_label(username, 64)
        .ok_or_else(|| ApiError::invalid("username", "Enter a username of up to 64 characters."))?;
    check_password_rules(password)?;
    let hash = hash(password)?;
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO users (username, password_hash, created_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (username) DO UPDATE SET password_hash = excluded.password_hash",
        params![username, hash, now_ms()],
    )?;
    tx.execute(
        "DELETE FROM sessions WHERE user_id = (SELECT id FROM users WHERE username = ?1)",
        [&username],
    )?;
    tx.commit()?;
    Ok(())
}

pub fn has_users(conn: &Connection) -> ApiResult<bool> {
    Ok(conn.query_row("SELECT EXISTS (SELECT 1 FROM users)", [], |r| r.get(0))?)
}

// ---- Client address ------------------------------------------------------

pub struct ClientIp(pub IpAddr);

impl FromRequestParts<Ctx> for ClientIp {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &Ctx) -> ApiResult<Self> {
        if app.config.trust_proxy {
            let forwarded = parts
                .headers
                .get_all("x-forwarded-for")
                .iter()
                .next_back()
                .and_then(|v| v.to_str().ok()?.rsplit(',').next()?.trim().parse().ok());
            if let Some(ip) = forwarded {
                return Ok(Self(ip));
            }
        }
        let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>();
        Ok(Self(
            peer.map_or(Ipv4Addr::UNSPECIFIED.into(), |c| c.0.ip()),
        ))
    }
}

// ---- Sessions ------------------------------------------------------------

/// An authenticated administrator. Every management handler takes this.
#[derive(Clone)]
pub struct Admin {
    pub user_id: i64,
    pub username: String,
    token_hash: String,
}

fn unauthenticated() -> ApiError {
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "unauthenticated",
        "Sign in to continue.",
    )
}

fn cookie_name(secure: bool) -> &'static str {
    // The __Host- prefix makes browsers insist on Secure, Path=/ and no Domain.
    if secure { "__Host-signox" } else { "signox" }
}

fn session_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.to_owned())
}

fn set_cookie(app: &App, value: &str, max_age: i64) -> HeaderValue {
    let secure = app.config.secure_cookies;
    format!(
        "{}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{}",
        cookie_name(secure),
        if secure { "; Secure" } else { "" }
    )
    .parse()
    .expect("the cookie contains only visible ASCII")
}

impl FromRequestParts<Ctx> for Admin {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &Ctx) -> ApiResult<Self> {
        if !matches!(parts.method, Method::GET | Method::HEAD)
            && !parts.headers.contains_key(CSRF_HEADER)
        {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "csrf",
                format!("Requests that change data need the {CSRF_HEADER} header."),
            ));
        }
        let token = session_cookie(&parts.headers, cookie_name(app.config.secure_cookies))
            .ok_or_else(unauthenticated)?;
        let token_hash = sha256_hex(token.as_bytes());
        app.db
            .call(move |conn| {
                let now = now_ms();
                let row = conn
                    .prepare_cached(
                        "SELECT u.id, u.username, s.created_at, s.last_used_at
                         FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.token_hash = ?1",
                    )?
                    .query_row([&token_hash], |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get::<_, i64>(2)?,
                            r.get::<_, i64>(3)?,
                        ))
                    })
                    .optional()?;
                let Some((user_id, username, created, used)) = row else {
                    return Err(unauthenticated());
                };
                if now - created > SESSION_MAX_MS || now - used > SESSION_IDLE_MS {
                    conn.execute("DELETE FROM sessions WHERE token_hash = ?1", [&token_hash])?;
                    return Err(unauthenticated());
                }
                if now - used > SESSION_TOUCH_MS {
                    conn.execute(
                        "UPDATE sessions SET last_used_at = ?2 WHERE token_hash = ?1",
                        params![token_hash, now],
                    )?;
                }
                Ok(Admin {
                    user_id,
                    username,
                    token_hash,
                })
            })
            .await
    }
}

/// Starts a session and returns the response that carries its cookie.
async fn start_session(app: &App, user_id: i64, username: String) -> ApiResult<Response> {
    let token = secret();
    let token_hash = sha256_hex(token.as_bytes());
    app.db
        .call(move |conn| {
            let now = now_ms();
            conn.execute(
                "DELETE FROM sessions WHERE created_at < ?1 OR last_used_at < ?2",
                [now - SESSION_MAX_MS, now - SESSION_IDLE_MS],
            )?;
            conn.execute(
                "INSERT INTO sessions (token_hash, user_id, created_at, last_used_at)
                 VALUES (?1, ?2, ?3, ?3)",
                params![token_hash, user_id, now],
            )?;
            Ok(())
        })
        .await?;
    let cookie = set_cookie(app, &token, SESSION_MAX_MS / 1000);
    Ok((
        [(header::SET_COOKIE, cookie)],
        Json(json!({ "username": username })),
    )
        .into_response())
}

// ---- Handlers ------------------------------------------------------------

#[derive(Serialize)]
pub struct SetupStatus {
    needed: bool,
}

pub async fn setup_status(State(app): State<Ctx>) -> ApiResult<Json<SetupStatus>> {
    let needed = app.db.call(|c| Ok(!has_users(c)?)).await?;
    Ok(Json(SetupStatus { needed }))
}

#[derive(Deserialize)]
pub struct SetupInput {
    setup_code: String,
    username: String,
    password: String,
}

/// Creates the first administrator. Needs the code from the server log, so
/// that whoever reaches a fresh installation first cannot take it over.
pub async fn setup(
    State(app): State<Ctx>,
    ClientIp(ip): ClientIp,
    Input(input): Input<SetupInput>,
) -> ApiResult<Response> {
    app.limits.check(Limit::Password, ip)?;
    if sha256_hex(input.setup_code.trim().as_bytes()) != app.setup_code_hash {
        return Err(ApiError::invalid(
            "setup_code",
            "This is not the setup code from the server log.",
        ));
    }
    let name = clean_label(&input.username, 64)
        .ok_or_else(|| ApiError::invalid("username", "Enter a username of up to 64 characters."))?;
    check_password_rules(&input.password)?;
    let password_hash = app.hashing(move || hash(&input.password)).await??;
    let stored = name.clone();
    let user_id = app
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            if has_users(&tx)? {
                return Err(ApiError::conflict(
                    "already_set_up",
                    "Signox is already set up. Sign in instead.",
                ));
            }
            tx.execute(
                "INSERT INTO users (username, password_hash, created_at) VALUES (?1, ?2, ?3)",
                params![stored, password_hash, now_ms()],
            )?;
            let id = tx.last_insert_rowid();
            tx.commit()?;
            Ok(id)
        })
        .await?;
    start_session(&app, user_id, name).await
}

#[derive(Deserialize)]
pub struct LoginInput {
    username: String,
    password: String,
}

pub async fn login(
    State(app): State<Ctx>,
    ClientIp(ip): ClientIp,
    Input(input): Input<LoginInput>,
) -> ApiResult<Response> {
    app.limits.check(Limit::Password, ip)?;
    let username = input.username.trim().to_owned();
    let user = app
        .db
        .call(move |conn| {
            Ok(conn
                .query_row(
                    "SELECT id, username, password_hash FROM users WHERE username = ?1",
                    [username],
                    |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    },
                )
                .optional()?)
        })
        .await?;
    let verified = app
        .hashing(move || {
            if input.password.len() > 1024 {
                return None;
            }
            let hash = user.as_ref().map_or(DUMMY_HASH.as_str(), |u| u.2.as_str());
            let ok = verify(&input.password, hash);
            user.filter(|_| ok)
        })
        .await?;
    let Some((id, name, _)) = verified else {
        tracing::warn!(%ip, "failed login");
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "bad_credentials",
            "The username or password is wrong.",
        ));
    };
    start_session(&app, id, name).await
}

pub async fn session(admin: Admin) -> Json<serde_json::Value> {
    Json(json!({ "username": admin.username }))
}

pub async fn logout(State(app): State<Ctx>, admin: Admin) -> ApiResult<Response> {
    app.db
        .call(move |c| {
            Ok(c.execute(
                "DELETE FROM sessions WHERE token_hash = ?1",
                [admin.token_hash],
            )?)
        })
        .await?;
    Ok((
        StatusCode::NO_CONTENT,
        [(header::SET_COOKIE, set_cookie(&app, "", 0))],
    )
        .into_response())
}

#[derive(Deserialize)]
pub struct PasswordInput {
    current_password: String,
    password: String,
}

/// Changes the password and signs out every other session.
pub async fn change_password(
    State(app): State<Ctx>,
    admin: Admin,
    ClientIp(ip): ClientIp,
    Input(input): Input<PasswordInput>,
) -> ApiResult<StatusCode> {
    app.limits.check(Limit::Password, ip)?;
    check_password_rules(&input.password)?;
    let user_id = admin.user_id;
    let current: String = app
        .db
        .call(move |c| {
            Ok(c.query_row(
                "SELECT password_hash FROM users WHERE id = ?1",
                [user_id],
                |r| r.get(0),
            )?)
        })
        .await?;
    let new_hash = app
        .hashing(move || {
            if !verify(&input.current_password, &current) {
                return Err(ApiError::invalid(
                    "current_password",
                    "The current password is wrong.",
                ));
            }
            hash(&input.password)
        })
        .await??;
    app.db
        .call(move |conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "UPDATE users SET password_hash = ?2 WHERE id = ?1",
                params![user_id, new_hash],
            )?;
            tx.execute(
                "DELETE FROM sessions WHERE user_id = ?1 AND token_hash <> ?2",
                params![user_id, admin.token_hash],
            )?;
            tx.commit()?;
            Ok(())
        })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Devices -------------------------------------------------------------

/// An authenticated player.
pub struct Device {
    pub id: i64,
    pub token_hash: Arc<str>,
}

/// Tells a player that its credential is gone for good, as opposed to a 401
/// that some proxy in between might produce.
pub fn device_revoked() -> ApiError {
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "device_revoked",
        "This display is no longer paired.",
    )
}

impl FromRequestParts<Ctx> for Device {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &Ctx) -> ApiResult<Self> {
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()?.strip_prefix("Bearer "))
            .ok_or_else(unauthenticated)?;
        let token_hash: Arc<str> = sha256_hex(token.as_bytes()).into();
        let lookup = token_hash.clone();
        let id = app
            .db
            .call(move |c| {
                Ok(
                    c.prepare_cached("SELECT id FROM devices WHERE token_hash = ?1")?
                        .query_row([&*lookup], |r| r.get(0))
                        .optional()?,
                )
            })
            .await?
            .ok_or_else(device_revoked)?;
        app.seen(id);
        Ok(Self { id, token_hash })
    }
}
