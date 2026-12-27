use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderName, HeaderValue, header},
    response::IntoResponse,
    routing::{delete, get, patch, post, put},
};
use rustix::fs::{FlockOperation, flock};
use serde_json::json;
use tokio::sync::{Semaphore, watch};
use tower::ServiceExt;
use tower_http::{services::ServeDir, set_header::SetResponseHeaderLayer};

use crate::{
    activity, admins, auth,
    config::Config,
    db::Db,
    device_api, devices,
    error::{ApiError, ApiResult},
    groups, media, player_app, playlists,
    ratelimit::RateLimiter,
    schedules, settings,
    util::{is_hex_256, now_ms, pairing_code, sha256_hex},
};

pub type Ctx = Arc<App>;

/// State shared by all requests.
pub struct App {
    pub config: Config,
    pub db: Db,
    pub(crate) limits: RateLimiter,
    pub(crate) hash_slots: Arc<Semaphore>,
    pub(crate) setup_code_hash: String,
    /// Incremented after every change that could affect a player.
    changes: watch::Sender<u64>,
    /// Set once the server begins to shut down, to release long polls.
    pub(crate) stopping: watch::Sender<bool>,
    /// Last contact per device. Kept in memory because players make contact
    /// far more often than is worth writing to disk.
    last_seen: Mutex<HashMap<i64, i64>>,
    pub(crate) started_at: i64,
    _lock: fs::File,
}

/// Takes the exclusive lock on a data directory, so that a second server or a
/// restore cannot run on files that are in use.
pub fn lock_data_dir(dir: &Path) -> Result<fs::File, String> {
    let describe = |e: io::Error| format!("cannot use the data directory {}: {e}", dir.display());
    fs::create_dir_all(dir).map_err(describe)?;
    let file = fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(".lock"))
        .map_err(describe)?;
    flock(&file, FlockOperation::NonBlockingLockExclusive)
        .map_err(|_| format!("another Signox process is using {}", dir.display()))?;
    Ok(file)
}

impl App {
    /// Opens the data directory. The second value is the setup code, which works
    /// only while no administrator exists.
    pub fn open(config: Config) -> Result<(Ctx, String), String> {
        let lock = lock_data_dir(&config.data_dir)?;
        let dir = &config.data_dir;
        let tmp = dir.join("tmp");
        crate::backup::recover(dir)?;
        // A folder may be a link to a larger disk, but two of them must never be
        // the same: clearing old uploads would then delete the library.
        let mut folders = Vec::new();
        for sub in [
            tmp.clone(),
            dir.join("media"),
            dir.join("thumbs"),
            dir.join("app"),
        ] {
            fs::create_dir_all(&sub)
                .map_err(|e| format!("cannot create {}: {e}", sub.display()))?;
            let real = sub
                .canonicalize()
                .map_err(|e| format!("cannot use {}: {e}", sub.display()))?;
            if folders.contains(&real) {
                return Err(format!("{} needs a directory of its own", sub.display()));
            }
            folders.push(real);
        }
        // Only unfinished uploads have these random names. Never recursively
        // clear a directory that may contain other files.
        let describe = |e| format!("cannot clear {}: {e}", tmp.display());
        for entry in fs::read_dir(&tmp).map_err(describe)? {
            let entry = entry.map_err(describe)?;
            if entry.file_name().to_str().is_some_and(is_hex_256)
                && entry.file_type().map_err(describe)?.is_file()
            {
                fs::remove_file(entry.path()).map_err(describe)?;
            }
        }
        let db = Db::open(&dir.join("signox.db"))?;
        let setup_code = format!("{}{}", pairing_code(), pairing_code());
        let app = Arc::new(Self {
            limits: RateLimiter::default(),
            hash_slots: Arc::new(Semaphore::new(2)),
            setup_code_hash: sha256_hex(setup_code.as_bytes()),
            changes: watch::Sender::new(0),
            stopping: watch::Sender::new(false),
            last_seen: Mutex::default(),
            started_at: now_ms(),
            _lock: lock,
            db,
            config,
        });
        Ok((app, setup_code))
    }

    pub(crate) fn media_path(&self, sha256: &str) -> ApiResult<PathBuf> {
        if !is_hex_256(sha256) {
            return Err(ApiError::internal("invalid stored content hash"));
        }
        Ok(self.config.data_dir.join("media").join(sha256))
    }

    pub(crate) fn player_app_path(&self, sha256: &str) -> PathBuf {
        self.config
            .data_dir
            .join("app")
            .join(format!("{sha256}.apk"))
    }

    pub(crate) fn thumb_path(&self, media_id: i64) -> PathBuf {
        self.config
            .data_dir
            .join("thumbs")
            .join(format!("{media_id}.jpg"))
    }

    /// Wakes every waiting player so it can compare its content.
    pub(crate) fn changed(&self) {
        self.changes.send_modify(|n| *n += 1);
    }

    pub(crate) fn watch_changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    pub(crate) fn seen(&self, device: i64) {
        self.last_seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(device, now_ms());
    }

    pub(crate) fn last_seen(&self, device: i64) -> Option<i64> {
        self.last_seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&device)
            .copied()
    }

    pub(crate) fn forget_device(&self, device: i64) {
        self.last_seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&device);
    }

    /// Ends long polls so that a graceful shutdown completes quickly.
    pub fn stop(&self) {
        self.stopping.send_replace(true);
    }

    pub(crate) fn free_bytes(&self) -> ApiResult<(u64, u64)> {
        let stat = rustix::fs::statvfs(&self.config.data_dir).map_err(io::Error::from)?;
        Ok((stat.f_bavail * stat.f_frsize, stat.f_blocks * stat.f_frsize))
    }
}

async fn health(State(app): State<Ctx>) -> ApiResult<Json<serde_json::Value>> {
    app.db
        .call(|c| Ok(c.query_row("SELECT count(*) FROM settings", [], |r| r.get::<_, i64>(0))?))
        .await?;
    Ok(Json(
        json!({ "status": "ok", "version": env!("CARGO_PKG_VERSION") }),
    ))
}

pub fn health_router(app: Ctx) -> Router {
    Router::new().route("/healthz", get(health)).with_state(app)
}

/// Vite appends an eight-character digest to generated asset names. The
/// index and unversioned resources must be revalidated after every upgrade.
fn fingerprinted(path: &str) -> bool {
    let Some((stem, _)) = path
        .strip_prefix("/assets/")
        .and_then(|p| p.rsplit_once('.'))
    else {
        return false;
    };
    stem.get(stem.len().saturating_sub(9)..)
        .is_some_and(|suffix| {
            suffix.len() == 9
                && suffix.starts_with('-')
                && suffix
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
}

pub fn router(app: Ctx) -> Router {
    let uploads = Router::new()
        .route("/api/media", post(media::upload))
        .route("/api/player-app", put(player_app::upload))
        .layer(DefaultBodyLimit::disable());

    let api = Router::new()
        .route("/api/setup", get(auth::setup_status).post(auth::setup))
        .route(
            "/api/session",
            get(auth::session).post(auth::login).delete(auth::logout),
        )
        .route("/api/account/password", put(auth::change_password))
        .route("/api/account/other-sessions", delete(auth::logout_others))
        .route("/api/admins", get(admins::list).post(admins::create))
        .route("/api/admins/{id}", delete(admins::remove))
        .route("/api/activity", get(activity::list))
        .route("/api/overview", get(settings::overview))
        .route("/api/settings", get(settings::show).put(settings::update))
        .route("/api/settings/alert-test", post(settings::test_alert))
        .route(
            "/api/player-app",
            get(player_app::show).delete(player_app::remove),
        )
        .route("/api/player-app/promote", post(player_app::promote))
        .route("/api/media", get(media::list))
        .route(
            "/api/media/{id}",
            patch(media::rename).delete(media::remove),
        )
        .route("/api/media/{id}/content", get(media::content))
        .route(
            "/api/media/{id}/thumbnail",
            get(media::thumbnail).put(media::set_thumbnail),
        )
        .route(
            "/api/playlists",
            get(playlists::list).post(playlists::create),
        )
        .route(
            "/api/playlists/{id}",
            get(playlists::show)
                .put(playlists::update)
                .delete(playlists::remove),
        )
        .route(
            "/api/schedules",
            get(schedules::list).post(schedules::create),
        )
        .route(
            "/api/schedules/{id}",
            put(schedules::update)
                .patch(schedules::set_enabled)
                .delete(schedules::remove),
        )
        .route("/api/groups", get(groups::list).post(groups::create))
        .route(
            "/api/groups/{id}",
            put(groups::update).delete(groups::remove),
        )
        .route("/api/devices", get(devices::list))
        .route("/api/devices/timelines", get(devices::timelines))
        .route("/api/devices/pair", post(devices::pair))
        .route(
            "/api/devices/{id}",
            get(devices::show)
                .put(devices::update)
                .delete(devices::remove),
        )
        .route("/api/devices/{id}/credential", delete(devices::revoke))
        .route("/api/devices/{id}/events", get(devices::events))
        .route("/api/devices/{id}/timeline", get(devices::timeline))
        .route("/api/device/pairing", post(device_api::pair_start))
        .route("/api/device/pairing/poll", post(device_api::pair_poll))
        .route("/api/device/manifest", get(device_api::manifest))
        .route("/api/device/media/{id}", get(device_api::media))
        .route("/api/device/app", get(player_app::download))
        .route("/api/device/status", post(device_api::status))
        .route(
            "/api/{*rest}",
            axum::routing::any(|| async { ApiError::not_found("API endpoint") }),
        )
        .layer(DefaultBodyLimit::max(512 * 1024))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ));

    let web = ServeDir::new(&app.config.web_dir).precompressed_gzip();
    let static_files = tower::service_fn(move |request: Request| {
        let web = web.clone();
        async move {
            let versioned = fingerprinted(request.uri().path());
            let mut response = web.oneshot(request).await?.into_response();
            let cache = if versioned && response.status().is_success() {
                "public, max-age=31536000, immutable"
            } else {
                "no-cache"
            };
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
            response
                .headers_mut()
                .insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
            Ok::<_, std::convert::Infallible>(response)
        }
    });

    let mut router = Router::new()
        .merge(uploads)
        .merge(api)
        .route("/healthz", get(health))
        .fallback_service(static_files)
        .with_state(app.clone());

    // Media, scripts and styles come only from this server. blob: is needed to
    // read a frame from a file before it is uploaded.
    let headers = [
        (
            "content-security-policy",
            "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; \
             img-src 'self' blob:; media-src 'self' blob:; font-src 'self'; manifest-src 'self'; \
             base-uri 'none'; form-action 'self'; frame-ancestors 'none'",
        ),
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "no-referrer"),
        ("cross-origin-opener-policy", "same-origin"),
        ("cross-origin-resource-policy", "same-origin"),
    ];
    for (name, value) in headers {
        router = router.layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static(name),
            HeaderValue::from_static(value),
        ));
    }
    if app.config.tls.is_some() {
        router = router.layer(SetResponseHeaderLayer::overriding(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000"),
        ));
    }
    router
}
