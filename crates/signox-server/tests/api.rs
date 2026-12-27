//! Drives the complete router in process, with a real database and files.

use std::{path::Path, time::Duration};

use axum::{
    Router,
    body::{Body, Bytes},
    http::{HeaderMap, Request, StatusCode, header},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use signox_server::{
    alerts,
    app::{App, Ctx, router},
    backup,
    config::Config,
};
use tempfile::TempDir;
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";

#[test]
fn password_recovery_does_not_create_or_migrate_a_database() {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("signox.db");
    let reset = || {
        let mut child = Command::new(env!("CARGO_BIN_EXE_signox-server"))
            .args(["set-password", "operator"])
            .env_clear()
            .env("SIGNOX_DATA_DIR", dir.path())
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(child.stdin.take().unwrap(), "{PASSWORD}").unwrap();
        child.wait_with_output().unwrap()
    };
    assert!(!reset().status.success());
    assert!(!path.exists());
    let old = rusqlite::Connection::open(&path).unwrap();
    old.execute_batch(include_str!("../src/schema.sql"))
        .unwrap();
    old.pragma_update(None, "user_version", 1).unwrap();
    let result = reset();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("schema version"));
    let version: i64 = old
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, 1);
    drop(old);
    let _db = signox_server::db::Db::open(&path).unwrap();
    let result = reset();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Bytes,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }

    #[track_caller]
    fn expect(self, status: u16) -> Self {
        assert_eq!(
            self.status,
            status,
            "{}",
            String::from_utf8_lossy(&self.body)
        );
        self
    }

    #[track_caller]
    fn error(self, status: u16, code: &str) -> Value {
        let error = self.expect(status).json()["error"].clone();
        assert_eq!(error["code"], code);
        error
    }
}

struct Cms {
    app: Ctx,
    router: Router,
    cookie: String,
    dir: TempDir,
}

fn config(dir: &Path) -> Config {
    Config {
        listen: ([127, 0, 0, 1], 0).into(),
        data_dir: dir.join("data"),
        web_dir: dir.join("web"),
        tls: None,
        health_port: 0,
        secure_cookies: false,
        trust_proxy: true,
        max_upload_bytes: 1024 * 1024,
        min_free_bytes: 0,
        ffmpeg: None,
    }
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/../../testdata/media/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

async fn send(router: &Router, request: Request<Body>) -> Reply {
    let response = router.clone().oneshot(request).await.unwrap();
    let (parts, body) = response.into_parts();
    let body = body.collect().await.unwrap().to_bytes();
    Reply {
        status: parts.status,
        headers: parts.headers,
        body,
    }
}

impl Cms {
    async fn new() -> Self {
        Self::with(|_| {}).await
    }

    async fn with(change: impl FnOnce(&mut Config)) -> Self {
        let dir = TempDir::new().unwrap();
        let mut config = config(dir.path());
        change(&mut config);
        let (app, code) = App::open(config).unwrap();
        let mut cms = Self {
            router: router(app.clone()),
            app,
            cookie: String::new(),
            dir,
        };
        let input = json!({"setup_code": code, "username": "admin", "password": PASSWORD});
        let reply = cms.call("POST", "/api/setup", input).await.expect(200);
        cms.cookie = cookie(&reply);
        cms
    }

    fn request(&self, method: &str, path: &str) -> axum::http::request::Builder {
        Request::builder()
            .method(method)
            .uri(path)
            .header(header::COOKIE, &self.cookie)
            .header("x-signox-request", "1")
    }

    async fn call(&self, method: &str, path: &str, body: Value) -> Reply {
        let request = self
            .request(method, path)
            .header(header::CONTENT_TYPE, "application/json")
            .body(if body.is_null() {
                Body::empty()
            } else {
                body.to_string().into()
            })
            .unwrap();
        send(&self.router, request).await
    }

    async fn get(&self, path: &str) -> Reply {
        self.call("GET", path, Value::Null).await
    }

    async fn upload(&self, name: &str, data: Vec<u8>) -> Reply {
        let path = format!("/api/media?name={name}");
        send(
            &self.router,
            self.request("POST", &path).body(data.into()).unwrap(),
        )
        .await
    }

    async fn media(&self, name: &str) -> i64 {
        self.upload(name, fixture(name)).await.expect(201).json()["id"]
            .as_i64()
            .unwrap()
    }

    async fn playlist(&self, name: &str, media: &[i64]) -> i64 {
        let items: Vec<_> = media.iter().map(|id| json!({"media_id": id})).collect();
        self.call(
            "POST",
            "/api/playlists",
            json!({"name": name, "items": items}),
        )
        .await
        .expect(201)
        .json()["id"]
            .as_i64()
            .unwrap()
    }

    /// Pairs a player and returns the display id and its token.
    async fn pair(&self, name: &str) -> (i64, String) {
        let start = self
            .call("POST", "/api/device/pairing", json!({"model": "Test TV"}))
            .await
            .expect(201)
            .json();
        let device = self
            .call(
                "POST",
                "/api/devices/pair",
                json!({"code": start["code"], "name": name}),
            )
            .await
            .expect(201)
            .json();
        (
            device["id"].as_i64().unwrap(),
            start["secret"].as_str().unwrap().to_owned(),
        )
    }

    async fn device(&self, token: &str, path: &str, extra: &[(&str, &str)]) -> Reply {
        let mut request = Request::builder()
            .uri(path)
            .header("authorization", format!("Bearer {token}"));
        for (name, value) in extra {
            request = request.header(*name, *value);
        }
        send(&self.router, request.body(Body::empty()).unwrap()).await
    }

    async fn assign(&self, device: i64, playlist: Option<i64>) {
        self.call(
            "PUT",
            &format!("/api/devices/{device}"),
            json!({"name": "TV", "timezone": null, "default_playlist_id": playlist, "rotation": 0, "volume": 50}),
        )
        .await
        .expect(200);
    }
}

fn cookie(reply: &Reply) -> String {
    let set = reply.headers[header::SET_COOKIE].to_str().unwrap();
    set.split(';').next().unwrap().to_owned()
}

fn weekly(playlist: i64) -> Value {
    json!({"name": "Always", "playlist_id": playlist, "priority": 10, "enabled": true, "all_devices": true,
        "rule": {"kind": "weekly", "days": [1,2,3,4,5,6,7], "start_time": "00:00", "end_time": "00:00"}})
}

// ---- Authentication --------------------------------------------------------

#[tokio::test]
async fn setup_needs_the_code_and_works_once() {
    let dir = TempDir::new().unwrap();
    let (app, code) = App::open(config(dir.path())).unwrap();
    let cms = Cms {
        router: router(app.clone()),
        app,
        cookie: String::new(),
        dir,
    };
    assert_eq!(cms.get("/api/setup").await.json()["needed"], true);
    let mut input = json!({"setup_code": "WRONG", "username": "admin", "password": PASSWORD});
    assert_eq!(
        cms.call("POST", "/api/setup", input.clone())
            .await
            .error(422, "invalid")["field"],
        "setup_code"
    );
    input["setup_code"] = code.into();
    input["password"] = "".into();
    assert_eq!(
        cms.call("POST", "/api/setup", input.clone())
            .await
            .error(422, "invalid")["field"],
        "password"
    );
    input["password"] = PASSWORD.into();
    cms.call("POST", "/api/setup", input.clone())
        .await
        .expect(200);
    cms.call("POST", "/api/setup", input)
        .await
        .error(409, "already_set_up");
    assert_eq!(cms.get("/api/setup").await.json()["needed"], false);
}

#[tokio::test]
async fn login_sets_a_hardened_cookie_and_logout_ends_the_session() {
    let mut cms = Cms::new().await;
    cms.call(
        "POST",
        "/api/session",
        json!({"username": "admin", "password": "wrong password"}),
    )
    .await
    .error(401, "bad_credentials");
    cms.call(
        "POST",
        "/api/session",
        json!({"username": "nobody", "password": PASSWORD}),
    )
    .await
    .error(401, "bad_credentials");
    let reply = cms
        .call(
            "POST",
            "/api/session",
            json!({"username": "ADMIN", "password": PASSWORD}),
        )
        .await
        .expect(200);
    let set = reply.headers[header::SET_COOKIE].to_str().unwrap();
    assert!(
        set.contains("HttpOnly") && set.contains("SameSite=Strict"),
        "{set}"
    );
    cms.cookie = cookie(&reply);
    assert_eq!(
        cms.get("/api/session").await.expect(200).json()["username"],
        "admin"
    );
    cms.call("DELETE", "/api/session", Value::Null)
        .await
        .expect(204);
    cms.get("/api/session").await.error(401, "unauthenticated");
}

#[tokio::test]
async fn secure_mode_uses_a_host_only_secure_cookie() {
    let cms = Cms::with(|c| c.secure_cookies = true).await;
    let reply = cms
        .call(
            "POST",
            "/api/session",
            json!({"username": "admin", "password": PASSWORD}),
        )
        .await;
    let set = reply.headers[header::SET_COOKIE].to_str().unwrap();
    assert!(
        set.starts_with("__Host-signox=") && set.contains("; Secure"),
        "{set}"
    );
}

#[tokio::test]
async fn login_attempts_are_limited_per_address() {
    let cms = Cms::new().await;
    let attempt = |ip: &'static str| {
        let request = Request::post("/api/session")
            .header("content-type", "application/json")
            // Only the last entry is written by the trusted proxy.
            .header("x-forwarded-for", format!("1.2.3.4, {ip}"))
            .body(
                json!({"username": "admin", "password": "wrong password"})
                    .to_string()
                    .into(),
            )
            .unwrap();
        send(&cms.router, request)
    };
    // Send one burst. Waiting for five sequential Argon2 checks can take
    // longer than the 12-second refill interval on a busy machine.
    let (a, b, c, d, e, f, other) = tokio::join!(
        attempt("10.0.0.1"),
        attempt("10.0.0.1"),
        attempt("10.0.0.1"),
        attempt("10.0.0.1"),
        attempt("10.0.0.1"),
        attempt("10.0.0.1"),
        attempt("10.0.0.2"),
    );
    let mut blocked = 0;
    for reply in [a, b, c, d, e, f] {
        if reply.status == StatusCode::TOO_MANY_REQUESTS {
            blocked += 1;
            assert!(reply.headers.contains_key("retry-after"));
        } else {
            reply.error(401, "bad_credentials");
        }
    }
    assert_eq!(blocked, 1);
    other.error(401, "bad_credentials");
}

#[tokio::test]
async fn changing_the_password_ends_other_sessions() {
    let mut cms = Cms::new().await;
    let other = cms.cookie.clone();
    let login = json!({"username": "admin", "password": PASSWORD});
    cms.cookie = cookie(&cms.call("POST", "/api/session", login).await.expect(200));
    let path = "/api/account/password";
    let input =
        json!({"current_password": "not the password", "password": "another long password"});
    assert_eq!(
        cms.call("PUT", path, input).await.error(422, "invalid")["field"],
        "current_password"
    );
    // Any length is allowed; the choice is up to the administrator.
    let input = json!({"current_password": PASSWORD, "password": "x"});
    cms.call("PUT", path, input).await.expect(204);
    cms.get("/api/session").await.expect(200);
    cms.cookie = other;
    cms.get("/api/session").await.expect(401);
}

#[tokio::test]
async fn signing_out_while_uploading_prevents_publication() {
    use tokio_stream::StreamExt;
    let cms = Cms::new().await;
    let logout = cms
        .request("DELETE", "/api/session")
        .body(Body::empty())
        .unwrap();
    let router = cms.router.clone();
    let body = tokio_stream::once(logout).then(move |request| {
        let router = router.clone();
        async move {
            send(&router, request).await.expect(204);
            Ok::<_, std::io::Error>(fixture("poster.png"))
        }
    });
    let request = cms
        .request("POST", "/api/media?name=stale.png")
        .body(Body::from_stream(body))
        .unwrap();
    send(&cms.router, request)
        .await
        .error(401, "unauthenticated");
    assert_eq!(
        std::fs::read_dir(cms.dir.path().join("data/media"))
            .unwrap()
            .count(),
        0
    );
}

#[tokio::test]
async fn administrator_removal_revokes_sessions_and_keeps_history_without_content_or_secrets() {
    let mut cms = Cms::new().await;
    let admins = "/api/admins";
    let first = cms.get(admins).await.expect(200).json();
    assert_eq!(first[0]["current"], true);
    let account =
        json!({"username":"operator","password":"testing password","current_password":PASSWORD});
    let created = cms.call("POST", admins, account).await.expect(201).json();
    let id = created["id"].as_i64().unwrap();
    let original = cms.cookie.clone();
    let login = json!({"username":"operator","password":"testing password"});
    let second = cookie(&cms.call("POST", "/api/session", login).await.expect(200));
    cms.cookie.clone_from(&second);
    cms.playlist("Private content label", &[]).await;
    cms.cookie = original;
    let confirmation = json!({"username":"operator","created_at":created["created_at"],"current_password":PASSWORD});
    cms.call("DELETE", &format!("{admins}/{id}"), confirmation)
        .await
        .expect(204);
    let listed = cms.get(admins).await.expect(200).json();
    assert_eq!(listed.as_array().unwrap().len(), 1);
    let history = cms.get("/api/activity").await.expect(200).json();
    assert_eq!(history[0]["action"], "Removed administrator");
    assert_eq!(history[1]["actor"], "operator");
    assert_eq!(history[1]["action"], "Created playlist");
    let before = history[1]["id"].as_i64().unwrap();
    let older = cms
        .get(&format!("/api/activity?before={before}"))
        .await
        .expect(200)
        .json();
    assert!(older[0]["id"].as_i64().unwrap() < before);
    let everything = format!("{created}{listed}{history}");
    for secret in [
        PASSWORD,
        "testing password",
        "Private content label",
        "password_hash",
        "$argon2",
        &second,
    ] {
        assert!(!everything.contains(secret));
    }
    cms.cookie = second;
    cms.get("/api/settings").await.error(401, "unauthenticated");
}

#[tokio::test]
async fn managing_administrators_needs_password_confirmation_and_cannot_remove_self() {
    let cms = Cms::new().await;
    let admins = "/api/admins";
    let account =
        json!({"username":"operator","password":"new password","current_password":"wrong"});
    assert_eq!(
        cms.call("POST", admins, account)
            .await
            .error(422, "invalid")["field"],
        "current_password"
    );
    let account = json!({"username":"ADMIN","password":"new password","current_password":PASSWORD});
    assert_eq!(
        cms.call("POST", admins, account)
            .await
            .error(422, "invalid")["field"],
        "username"
    );
    let me = &cms.get(admins).await.json()[0];
    let input = json!({"username":me["username"],"created_at":me["created_at"],"current_password":PASSWORD});
    cms.call("DELETE", &format!("{admins}/{}", me["id"]), input)
        .await
        .error(409, "cannot_remove_self");
    assert_eq!(cms.get(admins).await.json().as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn every_management_endpoint_needs_a_session() {
    let mut cms = Cms::new().await;
    let (_, token) = cms.pair("TV").await;
    cms.cookie = String::new();
    let endpoints = [
        ("GET", "/api/session"),
        ("DELETE", "/api/session"),
        ("PUT", "/api/account/password"),
        ("GET", "/api/admins"),
        ("POST", "/api/admins"),
        ("DELETE", "/api/admins/1"),
        ("GET", "/api/activity"),
        ("DELETE", "/api/account/other-sessions"),
        ("GET", "/api/overview"),
        ("GET", "/api/settings"),
        ("PUT", "/api/settings"),
        ("POST", "/api/settings/alert-test"),
        ("GET", "/api/media"),
        ("POST", "/api/media?name=a"),
        ("PATCH", "/api/media/1"),
        ("DELETE", "/api/media/1"),
        ("GET", "/api/media/1/content"),
        ("GET", "/api/media/1/thumbnail"),
        ("PUT", "/api/media/1/thumbnail"),
        ("GET", "/api/playlists"),
        ("POST", "/api/playlists"),
        ("GET", "/api/playlists/1"),
        ("PUT", "/api/playlists/1"),
        ("DELETE", "/api/playlists/1"),
        ("GET", "/api/schedules"),
        ("POST", "/api/schedules"),
        ("PUT", "/api/schedules/1"),
        ("PATCH", "/api/schedules/1"),
        ("DELETE", "/api/schedules/1"),
        ("GET", "/api/player-app"),
        ("PUT", "/api/player-app?name=a.apk"),
        ("DELETE", "/api/player-app"),
        ("POST", "/api/player-app/promote"),
        ("GET", "/api/groups"),
        ("POST", "/api/groups"),
        ("PUT", "/api/groups/1"),
        ("DELETE", "/api/groups/1"),
        ("GET", "/api/devices"),
        ("GET", "/api/devices/timelines"),
        ("POST", "/api/devices/pair"),
        ("GET", "/api/devices/1"),
        ("PUT", "/api/devices/1"),
        ("DELETE", "/api/devices/1"),
        ("DELETE", "/api/devices/1/credential"),
        ("GET", "/api/devices/1/events"),
        ("GET", "/api/devices/1/timeline"),
        ("GET", "/api/device/manifest"),
        ("GET", "/api/device/media/1"),
        ("GET", "/api/device/app"),
        ("POST", "/api/device/status"),
    ];
    for (method, path) in endpoints {
        let reply = cms.call(method, path, json!({})).await;
        assert_eq!(reply.status, 401, "{method} {path} without credentials");
        if !path.starts_with("/api/device/") {
            let request = Request::builder()
                .method(method)
                .uri(path)
                .header("authorization", format!("Bearer {token}"))
                .header("x-signox-request", "1");
            let reply = send(&cms.router, request.body(Body::empty()).unwrap()).await;
            assert_eq!(reply.status, 401, "{method} {path} with a device token");
        }
    }
}

#[tokio::test]
async fn changes_need_the_csrf_header() {
    let cms = Cms::new().await;
    let request = Request::post("/api/playlists")
        .header("cookie", &cms.cookie)
        .header("content-type", "application/json")
        .body(json!({"name": "X"}).to_string().into())
        .unwrap();
    send(&cms.router, request).await.error(403, "csrf");
}

// ---- Media -----------------------------------------------------------------

#[tokio::test]
async fn uploads_are_checked_and_stored_once() {
    let cms = Cms::new().await;
    let media = cms
        .upload("..%2F..%2Fevil.mp4", fixture("red-2s.mp4"))
        .await
        .expect(201)
        .json();
    assert_eq!(
        (&media["kind"], &media["width"], &media["codec"]),
        (&json!("video"), &json!(320), &json!("avc1"))
    );
    let stored: Vec<_> = std::fs::read_dir(cms.dir.path().join("data/media"))
        .unwrap()
        .collect();
    assert_eq!(stored.len(), 1);
    assert_eq!(
        stored[0].as_ref().unwrap().file_name().to_str(),
        media["sha256"].as_str()
    );

    cms.upload("again.mp4", fixture("red-2s.mp4"))
        .await
        .error(409, "duplicate_media");
    cms.upload("page.mp4", b"<html>not a video at all</html>".to_vec())
        .await
        .error(422, "unsupported_media");
    let mut cut = fixture("blue-3s.mp4");
    cut.truncate(cut.len() / 2);
    cms.upload("cut.mp4", cut)
        .await
        .error(422, "unsupported_media");
    cms.upload("big.mp4", vec![0; 1024 * 1024 + 1])
        .await
        .error(413, "too_large");
    cms.upload("", fixture("blue-3s.mp4"))
        .await
        .error(422, "invalid");
    assert_eq!(
        std::fs::read_dir(cms.dir.path().join("data/tmp"))
            .unwrap()
            .count(),
        0
    );
}

#[tokio::test]
async fn uploads_without_a_declared_length_are_limited_too() {
    let cms = Cms::new().await;
    let chunks = (0..20).map(|_| Ok::<_, std::io::Error>(Bytes::from(vec![0u8; 100_000])));
    let body = Body::from_stream(tokio_stream::iter(chunks));
    send(
        &cms.router,
        cms.request("POST", "/api/media?name=a").body(body).unwrap(),
    )
    .await
    .error(413, "too_large");
    let broken = [
        Ok(Bytes::from(fixture("red-2s.mp4"))),
        Err(std::io::Error::other("connection lost")),
    ];
    let body = Body::from_stream(tokio_stream::iter(broken));
    send(
        &cms.router,
        cms.request("POST", "/api/media?name=a").body(body).unwrap(),
    )
    .await
    .error(400, "upload_interrupted");
    assert_eq!(cms.get("/api/media").await.json(), json!([]));
    assert_eq!(
        std::fs::read_dir(cms.dir.path().join("data/tmp"))
            .unwrap()
            .count(),
        0
    );
}

#[tokio::test]
async fn media_and_previews_recheck_authorization_before_reuse() {
    let cms = Cms::new().await;
    let id = cms.media("poster.jpg").await;
    let path = format!("/api/media/{id}/content");
    let thumb = format!("/api/media/{id}/thumbnail");
    send(
        &cms.router,
        cms.request("PUT", &thumb)
            .body(fixture("poster.jpg").into())
            .unwrap(),
    )
    .await
    .expect(204);
    let first = cms.get(&path).await.expect(200);
    assert_eq!(first.headers["cache-control"], "private, no-cache");
    assert_eq!(
        cms.get(&thumb).await.expect(200).headers["cache-control"],
        "no-store"
    );
    let revalidate = || {
        send(
            &cms.router,
            cms.request("GET", &path)
                .header("if-none-match", &first.headers["etag"])
                .body(Body::empty())
                .unwrap(),
        )
    };
    assert!(revalidate().await.expect(304).body.is_empty());
    cms.call("DELETE", "/api/session", Value::Null)
        .await
        .expect(204);
    revalidate().await.expect(401);
    cms.get(&thumb).await.expect(401);
}

#[tokio::test]
async fn damaged_media_metadata_and_redirected_files_are_not_served() {
    let cms = Cms::new().await;
    let id = cms.media("poster.jpg").await;
    let path = format!("/api/media/{id}/content");
    let storage = &cms.app.config.data_dir;
    let db = rusqlite::Connection::open(storage.join("signox.db")).unwrap();
    let saved = cms.dir.path().join("archive");
    db.execute("UPDATE media SET mime='application/octet-stream'", [])
        .unwrap();
    cms.get(&path).await.expect(500);
    assert!(backup::create(storage, &saved).is_err());
    db.execute("UPDATE media SET mime='image/jpeg'", [])
        .unwrap();
    let hash: String = db
        .query_row("SELECT sha256 FROM media", [], |row| row.get(0))
        .unwrap();
    let file = storage.join("media").join(&hash);
    std::fs::remove_file(&file).unwrap();
    let unrelated = cms.dir.path().join("unrelated");
    std::fs::write(&unrelated, fixture("poster.jpg")).unwrap();
    std::os::unix::fs::symlink(&unrelated, &file).unwrap();
    cms.get(&path).await.expect(404);
    std::os::unix::fs::symlink(&unrelated, storage.join(format!("thumbs/{id}.jpg"))).unwrap();
    cms.get(&format!("/api/media/{id}/thumbnail"))
        .await
        .expect(404);
    db.execute("UPDATE media SET sha256='broken'", []).unwrap();
    cms.get(&path).await.expect(500);
    cms.call("DELETE", &format!("/api/media/{id}"), Value::Null)
        .await
        .expect(500);
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM media", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn reupload_repairs_lost_or_damaged_content_without_breaking_playlists() {
    let cms = Cms::new().await;
    let original = fixture("red-2s.mp4");
    let media = cms
        .upload("Main%20video", original.clone())
        .await
        .expect(201)
        .json();
    let id = media["id"].as_i64().unwrap();
    cms.playlist("Lobby", &[id]).await;
    let file = cms
        .app
        .config
        .data_dir
        .join("media")
        .join(media["sha256"].as_str().unwrap());
    std::fs::remove_file(&file).unwrap();
    cms.get(&format!("/api/media/{id}/content"))
        .await
        .error(404, "file_missing");
    for damage in [None, Some(vec![0; 1]), Some(vec![0; original.len()])] {
        if let Some(bad) = damage {
            std::fs::write(&file, bad).unwrap();
        }
        let repaired = cms
            .upload("Other%20name", original.clone())
            .await
            .expect(201)
            .json();
        assert_eq!(repaired["id"], id);
        assert_eq!(repaired["name"], "Main video");
        assert_eq!(repaired["used_in"], json!(["Lobby"]));
        assert_eq!(std::fs::read(&file).unwrap(), original);
    }
    cms.upload("duplicate", original)
        .await
        .error(409, "duplicate_media");
}

#[tokio::test]
async fn uploads_respect_the_storage_reserve() {
    let cms = Cms::with(|c| c.min_free_bytes = u64::MAX / 2).await;
    cms.upload("a.mp4", fixture("red-2s.mp4"))
        .await
        .error(507, "storage_full");
}

#[tokio::test]
async fn media_supports_ranges_and_safe_headers() {
    let cms = Cms::new().await;
    let id = cms.media("red-2s.mp4").await;
    let path = format!("/api/media/{id}/content");
    let request = cms
        .request("GET", &path)
        .header("range", "bytes=100-199")
        .body(Body::empty())
        .unwrap();
    let part = send(&cms.router, request).await.expect(206);
    assert_eq!(&part.body[..], &fixture("red-2s.mp4")[100..200]);
    assert_eq!(part.headers["content-type"], "video/mp4");
    assert_eq!(part.headers["x-content-type-options"], "nosniff");
    assert!(
        part.headers["content-security-policy"]
            .to_str()
            .unwrap()
            .contains("default-src 'none'")
    );
}

#[tokio::test]
async fn thumbnails_must_be_small_jpegs() {
    let cms = Cms::new().await;
    let id = cms.media("red-2s.mp4").await;
    let path = format!("/api/media/{id}/thumbnail");
    let put = |data: Vec<u8>| {
        send(
            &cms.router,
            cms.request("PUT", &path).body(data.into()).unwrap(),
        )
    };
    put(b"<svg onload=alert(1)>".to_vec())
        .await
        .error(422, "invalid");
    put(fixture("poster.png")).await.error(422, "invalid");
    put(fixture("poster.jpg")).await.expect(204);
    assert_eq!(
        cms.get(&path).await.expect(200).headers["content-type"],
        "image/jpeg"
    );
}

#[tokio::test]
async fn paths_cannot_leave_the_web_directory() {
    let cms = Cms::new().await;
    std::fs::create_dir_all(cms.dir.path().join("web")).unwrap();
    std::fs::write(cms.dir.path().join("web/index.html"), "dashboard").unwrap();
    std::fs::write(cms.dir.path().join("secret"), "secret").unwrap();
    assert_eq!(&cms.get("/").await.expect(200).body[..], b"dashboard");
    for path in [
        "/../secret",
        "/%2e%2e/secret",
        "/..%2fsecret",
        "/%2e%2e%2fdata/signox.db",
        "/./../secret",
        "//../secret",
    ] {
        let reply = cms.get(path).await;
        assert_ne!(reply.status, 200, "{path}");
    }
    cms.get("/api/media/..%2f..%2fsignox.db/content")
        .await
        .expect(404);
}

// ---- Playlists, schedules, settings ------------------------------------------

#[tokio::test]
async fn playlists_keep_order_and_protect_used_content() {
    let cms = Cms::new().await;
    let (video, image) = (cms.media("red-2s.mp4").await, cms.media("poster.png").await);
    let id = cms.playlist("Lobby", &[image, video, image]).await;
    let shown = cms.get(&format!("/api/playlists/{id}")).await.json();
    let order: Vec<_> = shown["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["media_id"].as_i64().unwrap())
        .collect();
    assert_eq!(order, [image, video, image]);
    assert_eq!(shown["items"][0]["duration_ms"], 10_000);
    assert_eq!(shown["items"][1]["duration_ms"], Value::Null);
    assert_eq!(shown["duration_ms"], 22_000);
    let listed = cms.get("/api/playlists").await.json();
    assert_eq!(listed[0]["preview"], json!([image, video, image]));

    cms.call("DELETE", &format!("/api/media/{video}"), Value::Null)
        .await
        .error(409, "in_use");
    let taken = cms
        .call("POST", "/api/playlists", json!({"name": "lobby"}))
        .await;
    assert_eq!(taken.error(422, "invalid")["field"], "name");
    let bad = json!({"name": "B", "items": [{"media_id": 999}]});
    cms.call("POST", "/api/playlists", bad)
        .await
        .error(422, "invalid");
    let bad = json!({"name": "B", "items": [{"media_id": image, "duration_ms": 5}]});
    cms.call("POST", "/api/playlists", bad)
        .await
        .error(422, "invalid");
    assert_eq!(
        cms.get("/api/playlists")
            .await
            .json()
            .as_array()
            .unwrap()
            .len(),
        1
    );

    cms.call(
        "PUT",
        "/api/settings",
        json!({"timezone": "Europe/Berlin", "default_playlist_id": id}),
    )
    .await
    .expect(200);
    cms.call("DELETE", &format!("/api/playlists/{id}"), Value::Null)
        .await
        .error(409, "in_use");
    cms.call(
        "PUT",
        "/api/settings",
        json!({"timezone": "Europe/Berlin", "default_playlist_id": null}),
    )
    .await
    .expect(200);
    cms.call("DELETE", &format!("/api/playlists/{id}"), Value::Null)
        .await
        .expect(204);
    cms.call("DELETE", &format!("/api/media/{video}"), Value::Null)
        .await
        .expect(204);
    assert_eq!(
        std::fs::read_dir(cms.dir.path().join("data/media"))
            .unwrap()
            .count(),
        1
    );
}

#[tokio::test]
async fn invalid_schedules_are_rejected_with_the_field() {
    let cms = Cms::new().await;
    let playlist = cms.playlist("P", &[]).await;
    let cases = [
        ("priority", json!(101), "priority"),
        ("playlist_id", json!(77), "playlist_id"),
        ("name", json!("  "), "name"),
        ("all_devices", json!(false), "device_ids"),
        (
            "rule",
            json!({"kind": "weekly", "days": [], "start_time": "08:00", "end_time": "09:00"}),
            "days",
        ),
        (
            "rule",
            json!({"kind": "weekly", "days": [1], "start_time": "24:00", "end_time": "09:00"}),
            "start_time",
        ),
        (
            "rule",
            json!({"kind": "once", "start": "2026-02-30T10:00", "end": "2026-03-01T10:00"}),
            "start",
        ),
        (
            "rule",
            json!({"kind": "once", "start": "2026-03-01T10:00", "end": "2026-03-01T10:00"}),
            "end",
        ),
    ];
    for (key, value, field) in cases {
        let mut input = weekly(playlist);
        input[key] = value;
        let error = cms
            .call("POST", "/api/schedules", input)
            .await
            .error(422, "invalid");
        assert_eq!(error["field"], field);
        if field == "days" {
            assert_eq!(error["message"], "Select at least one weekday.");
        }
    }
    let mut input = weekly(playlist);
    input["all_devices"] = false.into();
    input["device_ids"] = json!([42]);
    cms.call("POST", "/api/schedules", input)
        .await
        .error(422, "invalid");
    assert_eq!(cms.get("/api/schedules").await.json(), json!([]));
    cms.call(
        "PUT",
        "/api/settings",
        json!({"timezone": "Mars/Base", "default_playlist_id": null}),
    )
    .await
    .error(422, "invalid");
}

#[tokio::test]
async fn timeline_shows_overlaps_by_priority_in_the_display_timezone() {
    let cms = Cms::new().await;
    let media = cms.media("red-2s.mp4").await;
    let (low, high, base) = (
        cms.playlist("Low", &[media]).await,
        cms.playlist("High", &[media]).await,
        cms.playlist("Base", &[media]).await,
    );
    let (device, _) = cms.pair("TV").await;
    cms.call("PUT", &format!("/api/devices/{device}"),
        json!({"name": "TV", "timezone": "Asia/Tokyo", "default_playlist_id": base, "rotation": 90, "volume": 0}))
        .await.expect(200);
    for (playlist, priority, start, end) in
        [(low, 10, "09:00", "17:00"), (high, 20, "12:00", "13:00")]
    {
        let mut input = weekly(playlist);
        input["priority"] = priority.into();
        input["rule"]["start_time"] = start.into();
        input["rule"]["end_time"] = end.into();
        cms.call("POST", "/api/schedules", input).await.expect(201);
    }
    // 2026-03-01T15:00Z is midnight in Tokyo.
    let from = 1_772_377_200_000_i64;
    let t = cms
        .get(&format!(
            "/api/devices/{device}/timeline?from={from}&hours=24"
        ))
        .await
        .expect(200)
        .json();
    let plan: Vec<_> = t["segments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                (s["start_ms"].as_i64().unwrap() - from) / 3_600_000,
                s["playlist_id"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        plan,
        [(0, base), (9, low), (12, high), (13, low), (17, base)]
    );
    let (other, _) = cms.pair("Other").await;
    let wall = cms
        .get(&format!("/api/devices/timelines?from={from}&hours=24"))
        .await
        .expect(200)
        .json();
    assert_eq!(wall[device.to_string()], t);
    assert_eq!(wall[other.to_string()]["timezone"], "UTC");
    cms.get("/api/devices/timelines?hours=745")
        .await
        .expect(422);
    cms.get("/api/devices/999999/timeline").await.expect(404);
}

#[tokio::test]
async fn many_schedules_are_resolved_once_for_equivalent_displays() {
    let cms = Cms::new().await;
    let media = cms.media("poster.png").await;
    let playlist = cms.playlist("Shared", &[media]).await;
    let (a, _) = cms.pair("First").await;
    let (b, _) = cms.pair("Second").await;
    let rule = weekly(playlist)["rule"].to_string();
    cms.app.db.call(move |conn| {
        conn.execute(
            "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<500)
            INSERT INTO schedules (name, playlist_id, priority, enabled, all_devices, rule, created_at)
            SELECT 'Scheduled ' || x, ?1, 50, 1, 1, ?2, 0 FROM n",
            rusqlite::params![playlist, rule],
        )?;
        Ok(())
    }).await.unwrap();
    let wall = cms
        .get("/api/devices/timelines?hours=24")
        .await
        .expect(200)
        .json();
    assert_eq!(wall[a.to_string()], wall[b.to_string()]);
    assert_eq!(wall[a.to_string()]["segments"][0]["schedule_id"], 500);
}

// ---- Players -----------------------------------------------------------------

#[tokio::test]
async fn pairing_turns_the_players_secret_into_its_credential() {
    let cms = Cms::new().await;
    let start = cms
        .call("POST", "/api/device/pairing", json!({"model": "Box"}))
        .await
        .expect(201)
        .json();
    let poll = json!({"secret": start["secret"]});
    let path = "/api/device/pairing/poll";
    assert_eq!(
        cms.call("POST", path, poll.clone()).await.json()["status"],
        "pending"
    );
    let token = start["secret"].as_str().unwrap();
    cms.device(token, "/api/device/manifest", &[])
        .await
        .error(401, "device_revoked");

    cms.call(
        "POST",
        "/api/devices/pair",
        json!({"code": "AAAAAA", "name": "X"}),
    )
    .await
    .error(422, "invalid");
    let typed = start["code"].as_str().unwrap().to_lowercase();
    let typed = format!("{} {}", &typed[..3], &typed[3..]);
    let device = cms
        .call(
            "POST",
            "/api/devices/pair",
            json!({"code": typed, "name": "Lobby"}),
        )
        .await
        .expect(201)
        .json();
    assert_eq!(device["model"], "Box");
    // The answer may get lost, so polling again gives the same result.
    for _ in 0..2 {
        assert_eq!(
            cms.call("POST", path, poll.clone()).await.json()["status"],
            "paired"
        );
    }
    cms.device(token, "/api/device/manifest", &[])
        .await
        .expect(200);
    cms.call(
        "POST",
        "/api/devices/pair",
        json!({"code": start["code"], "name": "Y"}),
    )
    .await
    .error(422, "invalid");
    assert_eq!(
        cms.call("POST", path, json!({"secret": "x"})).await.json()["status"],
        "expired"
    );
}

#[tokio::test]
async fn devices_reach_only_their_own_content() {
    let cms = Cms::new().await;
    let (red, blue) = (
        cms.media("red-2s.mp4").await,
        cms.media("blue-3s.mp4").await,
    );
    let (a, token_a) = cms.pair("A").await;
    let (b, token_b) = cms.pair("B").await;
    cms.assign(a, Some(cms.playlist("Red", &[red]).await)).await;
    cms.assign(b, Some(cms.playlist("Blue", &[blue]).await))
        .await;
    let manifest = cms
        .device(&token_a, "/api/device/manifest", &[])
        .await
        .expect(200)
        .json();
    assert_eq!(manifest["media"].as_array().unwrap().len(), 1);
    assert_eq!(manifest["media"][0]["id"], red);
    let file = |id| format!("/api/device/media/{id}");
    assert_eq!(
        cms.device(&token_a, &file(red), &[]).await.expect(200).body,
        fixture("red-2s.mp4")
    );
    cms.device(&token_a, &file(blue), &[])
        .await
        .error(404, "not_found");
    cms.device(&token_b, &file(red), &[])
        .await
        .error(404, "not_found");
    let rest = cms
        .device(&token_a, &file(red), &[("range", "bytes=1000-")])
        .await
        .expect(206);
    assert_eq!(&rest.body[..], &fixture("red-2s.mp4")[1000..]);
}

#[tokio::test]
async fn a_revoked_device_loses_access_and_can_be_replaced() {
    let cms = Cms::new().await;
    let (id, old) = cms.pair("TV").await;
    let (_, other) = cms.pair("Other").await;
    cms.call(
        "DELETE",
        &format!("/api/devices/{id}/credential"),
        Value::Null,
    )
    .await
    .expect(204);
    cms.device(&old, "/api/device/manifest", &[])
        .await
        .error(401, "device_revoked");
    cms.device(&other, "/api/device/manifest", &[])
        .await
        .expect(200);
    assert_eq!(
        cms.get(&format!("/api/devices/{id}")).await.json()["paired"],
        false
    );

    let start = cms
        .call("POST", "/api/device/pairing", json!({}))
        .await
        .json();
    let replaced = cms
        .call(
            "POST",
            "/api/devices/pair",
            json!({"code": start["code"], "device_id": id}),
        )
        .await
        .expect(201)
        .json();
    assert_eq!(
        (&replaced["id"], &replaced["name"]),
        (&json!(id), &json!("TV"))
    );
    cms.device(
        start["secret"].as_str().unwrap(),
        "/api/device/manifest",
        &[],
    )
    .await
    .expect(200);
}

#[tokio::test]
async fn revocation_during_a_slow_status_upload_rejects_the_body() {
    use tokio_stream::StreamExt;
    let cms = Cms::new().await;
    let (id, token) = cms.pair("Lobby").await;
    let revoke = cms
        .request("DELETE", &format!("/api/devices/{id}/credential"))
        .body(Body::empty())
        .unwrap();
    let router = cms.router.clone();
    // Axum authenticates the request before reading the first byte.
    let report = tokio_stream::once(revoke).then(move |request| {
        let router = router.clone();
        async move {
            send(&router, request).await.expect(204);
            Ok::<_, std::io::Error>(
                json!({"app_version":"stale","os_version":"14",
                "playback":"idle","cache_bytes":1,"free_bytes":2,"pending_bytes":0,
                "clock_ms":0,"events":[{"at":1,"code":"late","message":"stale"}]})
                .to_string(),
            )
        }
    });
    let request = Request::post("/api/device/status")
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from_stream(report))
        .unwrap();
    send(&cms.router, request)
        .await
        .error(401, "device_revoked");
    assert!(cms.get(&format!("/api/devices/{id}")).await.json()["status"].is_null());
}

#[tokio::test]
async fn original_player_contract_is_still_supported() {
    // Allow extra keys but require old keys (including nulls) and values.
    fn contains(actual: &Value, expected: &Value) {
        match expected {
            Value::Object(entries) => {
                for (key, value) in entries {
                    contains(
                        actual.get(key).unwrap_or_else(|| panic!("missing {key}")),
                        value,
                    );
                }
            }
            Value::Array(items) => {
                let values = actual.as_array().unwrap();
                assert_eq!(values.len(), items.len());
                for (value, wanted) in values.iter().zip(items) {
                    contains(value, wanted);
                }
            }
            _ => assert_eq!(actual, expected),
        }
    }

    let contract: Value =
        serde_json::from_str(include_str!("../../../testdata/device-v0.1.0.json")).unwrap();
    let cms = Cms::new().await;
    let mut offer = cms
        .call("POST", "/api/device/pairing", json!({"model":"TV"}))
        .await
        .expect(201)
        .json();
    let token = offer["secret"].as_str().unwrap().to_string();
    let code = offer["code"].as_str().unwrap().to_string();
    assert_eq!(token.len(), 64);
    assert_eq!(code.len(), 6);
    for key in ["secret", "code"] {
        offer[key] = contract["pairing"][key].clone();
    }
    contains(&offer, &contract["pairing"]);
    let poll = "/api/device/pairing/poll";
    contains(
        &cms.call("POST", poll, json!({"secret":token}))
            .await
            .expect(200)
            .json(),
        &contract["pending"],
    );
    cms.call(
        "POST",
        "/api/devices/pair",
        json!({"code":code,"name":"TV"}),
    )
    .await
    .expect(201);
    contains(
        &cms.call("POST", poll, json!({"secret":token}))
            .await
            .expect(200)
            .json(),
        &contract["paired"],
    );
    let image = cms.media("poster.png").await;
    let video = cms.media("red-2s.mp4").await;
    let playlist = cms.playlist("Lobby", &[image, video]).await;
    cms.assign(1, Some(playlist)).await;
    cms.call("POST", "/api/schedules", weekly(playlist))
        .await
        .expect(201);
    contains(
        &cms.device(&token, "/api/device/manifest", &[])
            .await
            .expect(200)
            .json(),
        &contract["manifest"],
    );
    let request = Request::post("/api/device/status")
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(contract["status"].to_string().into())
        .unwrap();
    send(&cms.router, request).await.expect(204);
}

/// A plain GET cannot catch a handler that committed a change without
/// notifying the displays already waiting for that change.
async fn while_waiting(
    cms: &Cms,
    token: &str,
    change: impl Future<Output = Reply>,
    expected: u16,
) -> (Value, Value) {
    let before = cms
        .device(token, "/api/device/manifest", &[])
        .await
        .expect(200);
    let etag = before.headers["etag"].to_str().unwrap();
    let headers = [("if-none-match", etag)];
    let poll = cms.device(token, "/api/device/manifest?wait=30", &headers);
    let act = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        change.await.expect(expected).json()
    };
    let (after, result) =
        tokio::time::timeout(Duration::from_secs(5), async { tokio::join!(poll, act) })
            .await
            .expect("waiting player was not notified");
    let after = after.expect(200);
    assert_ne!(after.headers["etag"], etag);
    (after.json(), result)
}

#[tokio::test]
async fn schedules_and_group_membership_wake_waiting_players() {
    let cms = Cms::new().await;
    let (id, token) = cms.pair("Group member").await;
    let media = cms.media("poster.png").await;
    let mut rule = weekly(cms.playlist("Poster", &[media]).await);
    let members = json!({"name":"Front","device_ids":[id]});
    let group = cms
        .call("POST", "/api/groups", members.clone())
        .await
        .expect(201)
        .json();
    let group_path = format!("/api/groups/{}", group["id"]);
    rule["all_devices"] = false.into();
    rule["group_ids"] = json!([group["id"]]);
    let (manifest, created) = while_waiting(
        &cms,
        &token,
        cms.call("POST", "/api/schedules", rule.clone()),
        201,
    )
    .await;
    assert_eq!(manifest["schedules"].as_array().unwrap().len(), 1);
    let path = format!("/api/schedules/{}", created["id"]);
    rule["priority"] = 76.into();
    for (method, url, body, count) in [
        ("PUT", &path, rule, 1),
        ("PATCH", &path, json!({"enabled":false}), 0),
        ("PATCH", &path, json!({"enabled":true}), 1),
        (
            "PUT",
            &group_path,
            json!({"name":"Front","device_ids":[]}),
            0,
        ),
        ("PUT", &group_path, members, 1),
        ("DELETE", &group_path, Value::Null, 0),
        (
            "PUT",
            &path,
            weekly(created["playlist_id"].as_i64().unwrap()),
            1,
        ),
        ("DELETE", &path, Value::Null, 0),
    ] {
        let status = if method == "DELETE" { 204 } else { 200 };
        let (manifest, _) = while_waiting(&cms, &token, cms.call(method, url, body), status).await;
        assert_eq!(
            manifest["schedules"].as_array().unwrap().len(),
            count,
            "{method} {url}"
        );
    }
}

#[tokio::test]
async fn long_polling_answers_on_change_revocation_and_shutdown() {
    let cms = Cms::new().await;
    let (id, token) = cms.pair("TV").await;
    let first = cms
        .device(&token, "/api/device/manifest", &[])
        .await
        .expect(200);
    let etag = first.headers["etag"].to_str().unwrap().to_owned();
    cms.device(&token, "/api/device/manifest", &[("if-none-match", &etag)])
        .await
        .expect(304);

    let wait = "/api/device/manifest?wait=30";
    let limit = Duration::from_secs(5);
    let delayed = async |action: std::pin::Pin<Box<dyn Future<Output = ()> + '_>>, etag: &str| {
        let headers = [("if-none-match", etag)];
        let poll = cms.device(&token, wait, &headers);
        let act = async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            action.await;
        };
        tokio::time::timeout(limit, async { tokio::join!(poll, act).0 })
            .await
            .expect("answers at once")
    };
    let file = cms.media("poster.png").await;
    let playlist = cms.playlist("P", &[file]).await;
    let changed = delayed(Box::pin(cms.assign(id, Some(playlist))), &etag)
        .await
        .expect(200);
    assert_eq!(changed.json()["default_playlist"], playlist);
    let etag = changed.headers["etag"].to_str().unwrap().to_owned();
    let rename = async {
        cms.call(
            "PATCH",
            &format!("/api/media/{file}"),
            json!({"name":"New poster"}),
        )
        .await
        .expect(200);
    };
    let changed = delayed(Box::pin(rename), &etag).await.expect(200);
    assert_eq!(changed.json()["media"][0]["name"], "New poster");
    let etag = changed.headers["etag"].to_str().unwrap().to_owned();
    let revoke = async {
        drop(
            cms.call(
                "DELETE",
                &format!("/api/devices/{id}/credential"),
                Value::Null,
            )
            .await,
        )
    };
    delayed(Box::pin(revoke), &etag)
        .await
        .error(401, "device_revoked");

    let (_, token) = cms.pair("Second").await;
    let first = cms.device(&token, "/api/device/manifest", &[]).await;
    let etag = first.headers["etag"].to_str().unwrap();
    let headers = [("if-none-match", etag)];
    let poll = cms.device(&token, wait, &headers);
    let stop = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        cms.app.stop();
    };
    let reply = tokio::time::timeout(limit, async { tokio::join!(poll, stop).0 })
        .await
        .unwrap();
    assert_eq!(reply.status, 304);
}

#[tokio::test]
async fn status_reports_feed_monitoring() {
    let cms = Cms::new().await;
    let media = cms.media("red-2s.mp4").await;
    let (id, token) = cms.pair("TV").await;
    cms.assign(id, Some(cms.playlist("P", &[media]).await))
        .await;
    let manifest = cms.device(&token, "/api/device/manifest", &[]).await;
    let revision = manifest.headers["etag"]
        .to_str()
        .unwrap()
        .trim_matches('"')
        .to_owned();
    let mut report = json!({"app_version": "1", "os_version": "14", "revision": revision, "playback": "playing",
        "playlist_id": 1, "schedule_id": null, "media_id": media, "cache_bytes": 1, "free_bytes": 2,
        "pending_bytes": 0, "sync_error": null, "clock_ms": 0,
        "events": [{"at": 5, "code": "playback", "message": "x".repeat(9000)}]});
    let post = |body: String| {
        let request = Request::post("/api/device/status")
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json");
        send(&cms.router, request.body(body.into()).unwrap())
    };
    post(report.to_string()).await.expect(204);
    let shown = cms.get(&format!("/api/devices/{id}")).await.json();
    assert_eq!(
        (&shown["online"], &shown["in_sync"]),
        (&json!(true), &json!(true))
    );
    assert_eq!(shown["status"]["playback"], "playing");
    assert_eq!(
        shown["preview"],
        json!({"id": media, "kind":"video", "has_thumbnail":false})
    );
    assert!(shown["clock_skew_ms"].as_i64().unwrap() < -1_000_000);
    let events = cms.get(&format!("/api/devices/{id}/events")).await.json();
    assert_eq!(events[0]["message"].as_str().unwrap().len(), 500);

    // Future players can add states without losing heartbeats and events.
    report["playback"] = "paused".into();
    post(report.to_string()).await.expect(204);
    let updated = cms.get(&format!("/api/devices/{id}")).await.json();
    assert_eq!(updated["status"]["playback"], "unknown");
    report["playback"] = json!(false);
    post(report.to_string()).await.expect(422);
    post("x".repeat(600 * 1024)).await.expect(413);
}

#[tokio::test]
async fn saving_an_older_schedule_does_not_reverse_a_toggle() {
    let cms = Cms::new().await;
    let playlist = cms.playlist("Original", &[]).await;
    let mut stale = cms
        .call("POST", "/api/schedules", weekly(playlist))
        .await
        .expect(201)
        .json();
    let path = format!("/api/schedules/{}", stale["id"]);
    cms.call("PATCH", &path, json!({"enabled":false}))
        .await
        .expect(200);
    stale["name"] = "Outdated edit".into();
    cms.call("PUT", &path, stale).await.error(409, "stale_edit");
    let mut latest = cms.get("/api/schedules").await.json()[0].clone();
    assert_eq!(latest["enabled"], false);
    assert_eq!(latest["name"], "Always");
    latest["name"] = "Updated without enabling".into();
    let saved = cms.call("PUT", &path, latest).await.expect(200).json();
    assert_eq!(saved["enabled"], false);
    assert_eq!(saved["name"], "Updated without enabling");
}

#[tokio::test]
async fn stale_edits_do_not_overwrite_newer_changes() {
    let cms = Cms::new().await;
    let (device, _) = cms.pair("Screen").await;
    let display = format!("/api/devices/{device}");
    let playlist = cms.playlist("Playlist", &[]).await;
    let playlist = format!("/api/playlists/{playlist}");
    let group = cms
        .call(
            "POST",
            "/api/groups",
            json!({"name":"Group", "device_ids":[device]}),
        )
        .await
        .expect(201)
        .json();
    for (path, mut old, field, value) in [
        (
            display.clone(),
            cms.get(&display).await.json(),
            "volume",
            json!(44),
        ),
        (
            playlist.clone(),
            cms.get(&playlist).await.json(),
            "name",
            json!("Updated list"),
        ),
        (
            format!("/api/groups/{}", group["id"]),
            group,
            "device_ids",
            json!([]),
        ),
        (
            "/api/settings".to_owned(),
            cms.get("/api/settings").await.json(),
            "timezone",
            json!("Europe/Vienna"),
        ),
    ] {
        let mut current = old.clone();
        current[field] = value.clone();
        let updated = cms.call("PUT", &path, current).await.expect(200).json();
        assert_eq!(updated[field], value);
        assert_ne!(updated["revision"], old["revision"], "{path}");
        cms.call("PUT", &path, old.clone())
            .await
            .error(409, "stale_edit");
        // API clients predating revisions may still submit unconditional edits.
        old.as_object_mut().unwrap().remove("revision");
        cms.call("PUT", &path, old).await.expect(200);
    }
}

#[tokio::test]
async fn toggling_a_schedule_preserves_a_concurrent_edit() {
    let cms = Cms::new().await;
    let playlist = cms.playlist("Original", &[]).await;
    let mut input = weekly(playlist);
    let id = cms
        .call("POST", "/api/schedules", input.clone())
        .await
        .expect(201)
        .json()["id"]
        .as_i64()
        .unwrap();
    let path = format!("/api/schedules/{id}");
    input["name"] = "Edited in another window".into();
    input["priority"] = 82.into();
    input["rule"]["start_time"] = "10:00".into();
    let mut edited = cms.call("PUT", &path, input).await.expect(200).json();
    let updated = cms
        .call("PATCH", &path, json!({"enabled":false}))
        .await
        .expect(200)
        .json();
    edited["enabled"] = false.into();
    assert_ne!(edited["revision"], updated["revision"]);
    edited["revision"] = updated["revision"].clone();
    assert_eq!(updated, edited);
    cms.call("PATCH", &path, json!({"enabled":true, "name":"lost"}))
        .await
        .expect(422);
    cms.call("PATCH", "/api/schedules/999999", json!({"enabled":true}))
        .await
        .expect(404);
}

#[tokio::test]
async fn deleting_a_display_disables_schedules_that_only_it_had() {
    let cms = Cms::new().await;
    let playlist = cms.playlist("P", &[]).await;
    let (id, token) = cms.pair("TV").await;
    let mut input = weekly(playlist);
    input["all_devices"] = false.into();
    input["device_ids"] = json!([id, id]);
    cms.call("POST", "/api/schedules", input).await.expect(201);
    cms.call("DELETE", &format!("/api/devices/{id}"), Value::Null)
        .await
        .expect(204);
    cms.device(&token, "/api/device/manifest", &[])
        .await
        .error(401, "device_revoked");
    assert_eq!(cms.get("/api/schedules").await.json()[0]["enabled"], false);
    cms.call("PATCH", "/api/schedules/1", json!({"enabled":true}))
        .await
        .error(422, "invalid");
}

// ---- Operations ----------------------------------------------------------------

#[tokio::test]
async fn data_survives_a_restart_and_only_one_server_may_run() {
    let cms = Cms::new().await;
    let media = cms.media("red-2s.mp4").await;
    let config = cms.app.config.clone();
    assert!(
        App::open(config.clone())
            .err()
            .unwrap()
            .contains("another Signox process")
    );
    let (dir, cookie) = (cms.dir, cms.cookie);
    drop((cms.router, cms.app));
    // A real interrupted upload uses a 64-digit random hexadecimal name.
    // Other files in the temporary directory must survive startup.
    let tmp = config.data_dir.join("tmp");
    let partial = tmp.join("a".repeat(64));
    std::fs::write(&partial, "x").unwrap();
    std::fs::write(tmp.join("partial"), "unrelated").unwrap();
    let (app, _) = App::open(config).unwrap();
    let cms = Cms {
        router: router(app.clone()),
        app,
        cookie,
        dir,
    };
    assert_eq!(
        cms.get("/api/media").await.expect(200).json()[0]["id"],
        media
    );
    assert!(!partial.exists());
    assert_eq!(
        std::fs::read_to_string(tmp.join("partial")).unwrap(),
        "unrelated"
    );
}

#[tokio::test]
async fn backups_restore_completely_and_reject_damage() {
    let cms = Cms::new().await;
    let media = cms.media("red-2s.mp4").await;
    cms.playlist("Saved", &[media]).await;
    let (_, token) = cms.pair("TV").await;
    let saved = cms.dir.path().join("backup");
    assert_eq!(backup::create(&cms.app.config.data_dir, &saved).unwrap(), 1);
    assert!(
        backup::create(&cms.app.config.data_dir, &saved).is_err(),
        "never overwrites"
    );
    assert!(
        backup::restore(&cms.app.config.data_dir, &saved, true)
            .unwrap_err()
            .contains("another Signox process")
    );

    let other = TempDir::new().unwrap();
    let config = config(other.path());
    backup::restore(&config.data_dir, &saved, false).unwrap();
    assert!(
        backup::restore(&config.data_dir, &saved, false)
            .unwrap_err()
            .contains("already contains data")
    );
    backup::restore(&config.data_dir, &saved, true).unwrap();
    let (app, _) = App::open(config.clone()).unwrap();
    let mut restored = Cms {
        router: router(app.clone()),
        app,
        cookie: cms.cookie.clone(),
        dir: other,
    };
    restored.get("/api/session").await.expect(401);
    let login = json!({"username": "admin", "password": PASSWORD});
    restored.cookie = cookie(
        &restored
            .call("POST", "/api/session", login)
            .await
            .expect(200),
    );
    assert_eq!(
        restored.get("/api/playlists").await.json()[0]["name"],
        "Saved"
    );
    assert_eq!(
        restored
            .get(&format!("/api/media/{media}/content"))
            .await
            .expect(200)
            .body,
        fixture("red-2s.mp4")
    );
    restored
        .device(&token, "/api/device/manifest", &[])
        .await
        .expect(200);

    let file = std::fs::read_dir(saved.join("media"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(backup::verify(&saved).unwrap(), 1);
    std::fs::write(&file, "damaged").unwrap();
    assert!(backup::verify(&saved).unwrap_err().contains("damaged"));
    let fresh = TempDir::new().unwrap();
    assert!(
        backup::restore(fresh.path(), &saved, false)
            .unwrap_err()
            .contains("damaged")
    );
    assert!(!fresh.path().join("signox.db").exists());
}

#[tokio::test]
async fn dashboard_revalidates_its_entry_point_and_caches_fingerprinted_assets_only() {
    let cms = Cms::new().await;
    let dir = &cms.app.config.web_dir;
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    for path in [
        "index.html",
        "assets/index-X7Jn2_-A.js",
        "assets/manifest.json",
    ] {
        std::fs::write(dir.join(path), "example").unwrap();
    }
    for path in ["/", "/index.html", "/assets/manifest.json"] {
        let response = cms.get(path).await.expect(200);
        assert_eq!(response.headers[header::CACHE_CONTROL], "no-cache");
        assert_eq!(response.headers[header::VARY], "Accept-Encoding");
    }
    let asset = cms.get("/assets/index-X7Jn2_-A.js").await.expect(200);
    assert_eq!(
        asset.headers[header::CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );
    let missing = cms.get("/assets/index-00000000.js").await.expect(404);
    assert_ne!(
        missing.headers.get(header::CACHE_CONTROL),
        asset.headers.get(header::CACHE_CONTROL)
    );
}

#[tokio::test]
async fn health_and_unknown_endpoints() {
    let cms = Cms::new().await;
    assert_eq!(cms.get("/healthz").await.expect(200).json()["status"], "ok");
    cms.get("/api/nope").await.error(404, "not_found");
    cms.call("PATCH", "/api/playlists", json!({}))
        .await
        .expect(405);
}

// ---- Alerts ------------------------------------------------------------------

/// Answers every request with `status` and passes on the bodies it received.
async fn webhook_receiver(status: u16) -> (String, tokio::sync::mpsc::UnboundedReceiver<Value>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "http://{}/hook?token=secret",
        listener.local_addr().unwrap()
    );
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let body = loop {
                let mut buffer = [0; 4096];
                let n = stream.read(&mut buffer).await.unwrap();
                request.extend_from_slice(&buffer[..n]);
                let text = String::from_utf8_lossy(&request).into_owned();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    assert!(
                        head.starts_with("POST /hook?token=secret HTTP/1.1\r\n"),
                        "{head}"
                    );
                    let length: usize = head
                        .lines()
                        .find_map(|l| l.strip_prefix("Content-Length: "))
                        .unwrap()
                        .parse()
                        .unwrap();
                    if body.len() >= length {
                        break body.to_owned();
                    }
                }
            };
            let answer = format!("HTTP/1.1 {status} X\r\nContent-Length: 0\r\n\r\n");
            stream.write_all(answer.as_bytes()).await.unwrap();
            let _ = sender.send(serde_json::from_str(&body).unwrap());
        }
    });
    (url, receiver)
}

#[tokio::test]
async fn a_missing_display_is_reported_once_and_again_when_it_returns() {
    let cms = Cms::new().await;
    let (url, mut received) = webhook_receiver(200).await;
    let now = signox_server::util::now_ms();
    let minutes = |n: i64| now + n * 60_000;
    let (id, token) = cms.pair("Entrance").await;
    cms.pair("Never seen").await;

    // Nothing is sent without an address.
    cms.device(&token, "/api/device/manifest", &[])
        .await
        .expect(200);
    assert_eq!(alerts::check(&cms.app, minutes(60)).await.unwrap(), 0);

    let settings = json!({"timezone": "UTC", "default_playlist_id": null, "alert_webhook_url": url, "alert_after_minutes": 10});
    cms.call("PUT", "/api/settings", settings).await.expect(200);
    cms.call("POST", "/api/settings/alert-test", Value::Null)
        .await
        .expect(204);
    assert_eq!(received.recv().await.unwrap()["event"], "test");

    assert_eq!(alerts::check(&cms.app, minutes(9)).await.unwrap(), 0);
    assert_eq!(
        alerts::check(&cms.app, minutes(11) + 30_000).await.unwrap(),
        1
    );
    let alert = received.recv().await.unwrap();
    assert_eq!(alert["event"], "display_offline");
    assert_eq!(alert["display"], json!({"id": id, "name": "Entrance"}));
    assert_eq!(
        alert["text"],
        "Display “Entrance” has been offline for 11 minutes."
    );
    assert_eq!(alerts::check(&cms.app, minutes(500)).await.unwrap(), 0);

    // Contact at the real time: the display is back.
    cms.device(&token, "/api/device/manifest", &[])
        .await
        .expect(200);
    assert_eq!(alerts::check(&cms.app, now + 1000).await.unwrap(), 1);
    let alert = received.recv().await.unwrap();
    assert_eq!(alert["event"], "display_online");
    assert!(
        alert["text"]
            .as_str()
            .unwrap()
            .starts_with("Display “Entrance” is back online.")
    );
    assert_eq!(alerts::check(&cms.app, now + 2000).await.unwrap(), 0);

    // An unpaired display is not missing.
    cms.call(
        "DELETE",
        &format!("/api/devices/{id}/credential"),
        Value::Null,
    )
    .await
    .expect(204);
    assert_eq!(alerts::check(&cms.app, minutes(60)).await.unwrap(), 0);
}

#[tokio::test]
async fn an_alert_that_fails_is_sent_again_and_bad_addresses_are_rejected() {
    let cms = Cms::new().await;
    let (failing, _received) = webhook_receiver(500).await;
    let (working, mut received) = webhook_receiver(204).await;
    let now = signox_server::util::now_ms();
    let (_, token) = cms.pair("TV").await;
    cms.device(&token, "/api/device/manifest", &[])
        .await
        .expect(200);
    let save = |url: Value, minutes: i64| {
        let settings = json!({"timezone": "UTC", "default_playlist_id": null, "alert_webhook_url": url, "alert_after_minutes": minutes});
        cms.call("PUT", "/api/settings", settings)
    };

    cms.call("POST", "/api/settings/alert-test", Value::Null)
        .await
        .error(422, "invalid");
    for bad in [
        "hooks.example.com",
        "ftp://example.com/x",
        "https://user:pw@example.com/",
    ] {
        assert_eq!(
            save(bad.into(), 5).await.error(422, "invalid")["field"],
            "alert_webhook_url"
        );
    }
    assert_eq!(
        save(Value::Null, 1).await.error(422, "invalid")["field"],
        "alert_after_minutes"
    );

    save(failing.into(), 5).await.expect(200);
    let failed = cms
        .call("POST", "/api/settings/alert-test", Value::Null)
        .await
        .error(502, "webhook_failed");
    assert_eq!(failed["message"], "The webhook answered with status 500.");
    assert_eq!(alerts::check(&cms.app, now + 600_000).await.unwrap(), 0);

    save(working.into(), 5).await.expect(200);
    assert_eq!(alerts::check(&cms.app, now + 600_000).await.unwrap(), 1);
    assert_eq!(received.recv().await.unwrap()["event"], "display_offline");

    // Old dashboards do not send the new fields; the alerts stay as they are.
    let saved = cms
        .call(
            "PUT",
            "/api/settings",
            json!({"timezone": "UTC", "default_playlist_id": null}),
        )
        .await
        .expect(200)
        .json();
    assert!(
        saved["alert_webhook_url"]
            .as_str()
            .is_some_and(|url| url.ends_with("/hook?token=secret")),
        "{saved}"
    );
    assert_eq!(saved["alert_after_minutes"], 5);
}

#[tokio::test]
async fn the_menu_pin_reaches_the_players_and_must_be_digits() {
    let cms = Cms::new().await;
    let (_, token) = cms.pair("TV").await;
    let manifest = cms
        .device(&token, "/api/device/manifest", &[])
        .await
        .expect(200);
    assert!(manifest.json()["device"].get("menu_pin").is_none());
    let etag = manifest.headers["etag"].to_str().unwrap().to_owned();
    let save = |pin: Value| {
        cms.call(
            "PUT",
            "/api/settings",
            json!({"timezone": "UTC", "default_playlist_id": null, "menu_pin": pin}),
        )
    };
    for bad in ["123", "123456789", "12a4", "١٢٣٤"] {
        assert_eq!(
            save(bad.into()).await.error(422, "invalid")["field"],
            "menu_pin"
        );
    }
    save("0420".into()).await.expect(200);
    // The player has other content now, so it is told at once.
    let manifest = cms
        .device(
            &token,
            "/api/device/manifest?wait=30",
            &[("if-none-match", &etag)],
        )
        .await
        .expect(200);
    assert_eq!(manifest.json()["device"]["menu_pin"], "0420");
    // A client that knows only the older settings removes neither the PIN nor
    // the alerts, and each part can be saved alone.
    let alerts =
        json!({"alert_webhook_url": "https://chat.example/hook", "alert_after_minutes": 9});
    let saved = cms.call("PUT", "/api/settings", alerts).await.expect(200);
    assert_eq!(saved.json()["menu_pin"], "0420");
    let older = json!({"timezone": "Europe/Berlin", "default_playlist_id": null});
    let saved = cms.call("PUT", "/api/settings", older).await.expect(200);
    assert_eq!(
        saved.json(),
        json!({"revision":saved.json()["revision"], "timezone": "Europe/Berlin", "default_playlist_id": null, "menu_pin": "0420",
               "alert_webhook_url": "https://chat.example/hook", "alert_after_minutes": 9})
    );
    let saved = cms
        .call("PUT", "/api/settings", json!({}))
        .await
        .expect(200);
    assert_eq!(saved.json()["timezone"], "Europe/Berlin");
    // Null and an empty text remove a value.
    let saved = cms
        .call("PUT", "/api/settings", json!({"alert_webhook_url": null}))
        .await
        .expect(200);
    assert_eq!(saved.json()["alert_webhook_url"], Value::Null);
    assert_eq!(
        save("".into()).await.expect(200).json()["menu_pin"],
        Value::Null
    );
}

// ---- Groups ------------------------------------------------------------------

#[tokio::test]
async fn a_schedule_for_a_group_reaches_exactly_its_displays() {
    let cms = Cms::new().await;
    let media = cms.media("red-2s.mp4").await;
    let playlist = cms.playlist("Windows", &[media]).await;
    let (first, first_token) = cms.pair("Window 1").await;
    let (second, second_token) = cms.pair("Window 2").await;
    let playlists = async |token: &str| {
        let manifest = cms
            .device(token, "/api/device/manifest", &[])
            .await
            .expect(200)
            .json();
        (
            manifest["playlists"].as_array().unwrap().len(),
            manifest["schedules"].as_array().unwrap().len(),
        )
    };

    let group = cms
        .call(
            "POST",
            "/api/groups",
            json!({"name": "Shop windows", "device_ids": [first, first]}),
        )
        .await
        .expect(201)
        .json();
    assert_eq!(group["device_ids"], json!([first]));
    let id = group["id"].as_i64().unwrap();
    assert_eq!(
        cms.call("POST", "/api/groups", json!({"name": "shop WINDOWS"}))
            .await
            .error(422, "invalid")["field"],
        "name"
    );
    assert_eq!(
        cms.call(
            "POST",
            "/api/groups",
            json!({"name": "X", "device_ids": [99]})
        )
        .await
        .error(422, "invalid")["field"],
        "device_ids"
    );

    let mut input = weekly(playlist);
    input["all_devices"] = false.into();
    assert_eq!(
        cms.call("POST", "/api/schedules", input.clone())
            .await
            .error(422, "invalid")["field"],
        "device_ids"
    );
    input["group_ids"] = json!([99]);
    cms.call("POST", "/api/schedules", input.clone())
        .await
        .error(422, "invalid");
    input["group_ids"] = json!([id]);
    let schedule = cms
        .call("POST", "/api/schedules", input)
        .await
        .expect(201)
        .json();
    assert_eq!(
        (&schedule["group_ids"], &schedule["device_ids"]),
        (&json!([id]), &json!([]))
    );

    assert_eq!(playlists(&first_token).await, (1, 1));
    assert_eq!(playlists(&second_token).await, (0, 0));
    // Only a member may download the files.
    cms.device(&first_token, &format!("/api/device/media/{media}"), &[])
        .await
        .expect(200);
    cms.device(&second_token, &format!("/api/device/media/{media}"), &[])
        .await
        .expect(404);

    // Moving the displays moves the schedule with them.
    let path = format!("/api/groups/{id}");
    let updated = cms
        .call(
            "PUT",
            &path,
            json!({"name": "Windows", "device_ids": [second]}),
        )
        .await
        .expect(200)
        .json();
    assert_eq!(playlists(&first_token).await, (0, 0));
    assert_eq!(playlists(&second_token).await, (1, 1));
    assert_eq!(
        cms.get("/api/groups").await.json(),
        json!([{"revision": updated["revision"], "id": id, "name": "Windows", "device_ids": [second]}])
    );

    // Without its group the schedule would match nothing, so it is switched off.
    cms.call("DELETE", &path, Value::Null).await.expect(204);
    cms.call("DELETE", &path, Value::Null).await.expect(404);
    let schedule = &cms.get("/api/schedules").await.json()[0];
    assert_eq!(
        (&schedule["enabled"], &schedule["group_ids"]),
        (&json!(false), &json!([]))
    );
    assert_eq!(playlists(&second_token).await, (0, 0));
}

// ---- App for the players -------------------------------------------------------

/// A real ZIP, with a different payload per build. Only Android can verify
/// that a particular APK is an installable upgrade for the paired player.
fn apk(tag: &str) -> Vec<u8> {
    use std::io::Write;
    let mut out = Vec::new();
    let mut zip = rawzip::ZipArchiveWriter::new(&mut out);
    for path in ["AndroidManifest.xml", "classes.dex"] {
        let (mut file, config) = zip.new_file(path).start().unwrap();
        let mut writer = config.wrap(&mut file);
        writer.write_all(tag.as_bytes()).unwrap();
        let (_, desc) = writer.finish().unwrap();
        file.finish(desc).unwrap();
    }
    zip.finish().unwrap();
    out
}

#[tokio::test]
async fn invalid_apks_cannot_replace_the_last_offer() {
    let cms = Cms::new().await;
    let put = async |data: Vec<u8>| {
        let request = cms
            .request("PUT", "/api/player-app?name=test.apk")
            .body(data.into())
            .unwrap();
        send(&cms.router, request).await
    };
    let first = put(apk("original")).await.expect(200).json();
    let mut truncated = apk("truncated");
    truncated.truncate(truncated.len() - 10);
    let mut mismatched = apk("different local and directory names");
    mismatched[30] = b'Z';
    for bytes in [
        b"PK\x03\x04 AndroidManifest.xml classes.dex".to_vec(),
        truncated,
        mismatched,
        apk(""),
    ] {
        put(bytes).await.error(422, "unsupported_media");
    }
    assert_eq!(cms.get("/api/player-app").await.json(), first);
}

#[tokio::test]
async fn an_update_can_be_tried_on_one_display_before_rollout() {
    let cms = Cms::new().await;
    let (pilot, first) = cms.pair("Workshop").await;
    let (_, second) = cms.pair("Lobby").await;
    let put = async |query: &str| {
        let path = format!("/api/player-app?name=upgrade.apk&{query}");
        let request = cms.request("PUT", &path).body(apk("pilot").into()).unwrap();
        send(&cms.router, request).await
    };
    let promote = async |revision: &Value| {
        cms.call(
            "POST",
            "/api/player-app/promote",
            json!({"revision":revision}),
        )
        .await
    };
    put("pilot_device_id=999").await.error(422, "invalid");
    put("pilot_devce_id=1").await.expect(400);
    let allowed = put(&format!("pilot_device_id={pilot}&expected=none"))
        .await
        .expect(200)
        .json();
    assert_eq!(allowed["displays"], 1);
    assert_eq!(allowed["targets"][0]["name"], "Workshop");
    assert_eq!(allowed["pilot_device_id"], pilot);
    let endpoint = "/api/device/manifest";
    let manifest = cms.device(&first, endpoint, &[]).await.expect(200).json();
    assert_eq!(manifest["app"]["sha256"], allowed["sha256"]);
    cms.device(&first, "/api/device/app", &[]).await.expect(200);
    let withheld = cms.device(&second, endpoint, &[]).await.expect(200);
    assert!(withheld.json().get("app").is_none());
    cms.device(&second, "/api/device/app", &[])
        .await
        .expect(404);
    promote(&allowed["revision"])
        .await
        .error(409, "pilot_not_ready");
    put("expected=none").await.error(409, "offer_changed");

    let post_status = Request::post("/api/device/status")
        .header("authorization", format!("Bearer {first}"))
        .header("content-type", "application/json")
        .body(
            json!({"app_version":"0.2.0","app_sha256":allowed["sha256"],"os_version":"14",
          "playback":"idle","cache_bytes":1,"free_bytes":2,"pending_bytes":0,"clock_ms":0})
            .to_string()
            .into(),
        )
        .unwrap();
    send(&cms.router, post_status).await.expect(204);
    promote(&json!("stale")).await.error(409, "offer_changed");
    let (rolled_out, all) = while_waiting(&cms, &second, promote(&allowed["revision"]), 200).await;
    assert_eq!(rolled_out["app"], manifest["app"]);
    assert_eq!(all["displays"], 2);
    assert_eq!(all["installed"], 1);
    assert_eq!(all["sha256"], allowed["sha256"]);
    assert_ne!(all["revision"], allowed["revision"]);
    let etag = withheld.headers["etag"].to_str().unwrap();
    let now = cms
        .device(&second, endpoint, &[("if-none-match", etag)])
        .await
        .expect(200);
    assert_eq!(now.json()["app"], manifest["app"]);
    cms.device(&second, "/api/device/app", &[])
        .await
        .expect(200);
    let old = format!(
        "/api/player-app?expected={}",
        allowed["revision"].as_str().unwrap()
    );
    cms.call("DELETE", &old, Value::Null)
        .await
        .error(409, "offer_changed");
    assert_eq!(cms.get("/api/player-app").await.json(), all);
    let (removed, _) = while_waiting(
        &cms,
        &second,
        cms.call("DELETE", "/api/player-app", Value::Null),
        204,
    )
    .await;
    assert!(removed.get("app").is_none());
}

#[tokio::test]
async fn an_uploaded_app_is_offered_to_the_players_and_survives_a_backup() {
    let cms = Cms::new().await;
    let (id, token) = cms.pair("TV").await;
    let put = async |name: &str, data: Vec<u8>| {
        let path = format!("/api/player-app?name={name}");
        send(
            &cms.router,
            cms.request("PUT", &path).body(data.into()).unwrap(),
        )
        .await
    };
    let manifest = cms
        .device(&token, "/api/device/manifest", &[])
        .await
        .expect(200);
    assert!(manifest.json().get("app").is_none());
    let etag = manifest.headers["etag"].to_str().unwrap().to_owned();
    assert_eq!(
        cms.get("/api/player-app").await.expect(200).json(),
        Value::Null
    );
    cms.device(&token, "/api/device/app", &[]).await.expect(404);

    put("photo.apk", fixture("poster.png"))
        .await
        .error(422, "unsupported_media");
    put("empty.apk", Vec::new())
        .await
        .error(422, "unsupported_media");
    let first = put("signox-1.apk", apk("one")).await.expect(200).json();
    assert_eq!(
        (
            &first["name"],
            &first["size"],
            &first["displays"],
            &first["installed"]
        ),
        (
            &json!("signox-1.apk"),
            &json!(apk("one").len()),
            &json!(1),
            &json!(0)
        )
    );
    let sha = first["sha256"].as_str().unwrap().to_owned();

    // The player hears of it at once and can fetch it in parts.
    let manifest = cms
        .device(
            &token,
            "/api/device/manifest?wait=30",
            &[("if-none-match", &etag)],
        )
        .await
        .expect(200)
        .json();
    assert_eq!(
        manifest["app"],
        json!({"sha256": sha, "size": apk("one").len()})
    );
    let file = cms.device(&token, "/api/device/app", &[]).await.expect(200);
    assert_eq!(file.headers["cache-control"], "no-store");
    assert_eq!(file.body, apk("one"));
    assert_eq!(
        cms.device(&token, "/api/device/app", &[("range", "bytes=4-")])
            .await
            .expect(206)
            .body,
        apk("one")[4..]
    );
    cms.device("wrong", "/api/device/app", &[])
        .await
        .expect(401);

    // Once the player reports this file, it counts as installed.
    let report = Request::builder()
        .method("POST")
        .uri("/api/device/status")
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(
            json!({"app_version": "0.2.0", "os_version": "14", "revision": null, "playback": "idle",
            "playlist_id": null, "schedule_id": null, "media_id": null, "cache_bytes": 1, "free_bytes": 2,
            "pending_bytes": 0, "sync_error": null, "clock_ms": 0, "events": [], "app_sha256": sha})
                .to_string()
                .into(),
        )
        .unwrap();
    send(&cms.router, report).await.expect(204);
    assert_eq!(cms.get("/api/player-app").await.json()["installed"], 1);
    assert_eq!(
        cms.get(&format!("/api/devices/{id}")).await.json()["status"]["app_sha256"],
        sha
    );

    // A newer file replaces the old one on disk.
    put("signox-2.apk", apk("two")).await.expect(200);
    let stored = || {
        std::fs::read_dir(cms.dir.path().join("data/app"))
            .unwrap()
            .count()
    };
    assert_eq!(
        (
            stored(),
            cms.get("/api/player-app").await.json()["installed"].clone()
        ),
        (1, json!(0))
    );

    let saved = cms.dir.path().join("backup");
    backup::create(&cms.app.config.data_dir, &saved).unwrap();
    let fresh = TempDir::new().unwrap();
    backup::restore(fresh.path(), &saved, false).unwrap();
    assert_eq!(
        std::fs::read_dir(fresh.path().join("app")).unwrap().count(),
        1
    );
    // A backup with a damaged app is refused.
    let file = std::fs::read_dir(saved.join("app"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    std::fs::write(file, "damaged").unwrap();
    assert!(backup::verify(&saved).unwrap_err().contains("damaged"));
    assert!(
        backup::restore(TempDir::new().unwrap().path(), &saved, false)
            .unwrap_err()
            .contains("is damaged")
    );

    cms.call("DELETE", "/api/player-app", Value::Null)
        .await
        .expect(204);
    assert_eq!(stored(), 0);
    assert!(
        cms.device(&token, "/api/device/manifest", &[])
            .await
            .json()
            .get("app")
            .is_none()
    );
}

// ---- Conversion ----------------------------------------------------------------

/// Stands in for ffmpeg: writes the given file where the result is expected,
/// or fails like ffmpeg does. The real program is not part of the tests.
#[cfg(unix)]
fn stand_in(dir: &Path, script: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(format!("ffmpeg-{}", script.len()));
    std::fs::write(
        &path,
        format!("#!/bin/sh\nfor last; do :; done\n{script}\n"),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[cfg(unix)]
#[tokio::test]
async fn converted_files_obey_the_upload_limit_even_if_the_source_is_small() {
    let scripts = TempDir::new().unwrap();
    let ffmpeg = stand_in(
        scripts.path(),
        &format!(
            "cp '{}/../../testdata/media/red-2s.mp4' \"$last\"",
            env!("CARGO_MANIFEST_DIR")
        ),
    );
    let cms = Cms::with(|config| {
        config.ffmpeg = Some(ffmpeg);
        config.max_upload_bytes = 1024;
    })
    .await;
    let avi = b"RIFF\x10\0\0\0AVI LIST\0\0\0\0 a short file".to_vec();
    cms.upload("old.avi", avi).await.error(413, "too_large");
    assert_eq!(cms.get("/api/media").await.json(), json!([]));
    assert_eq!(
        std::fs::read_dir(cms.dir.path().join("data/tmp"))
            .unwrap()
            .count(),
        0
    );
}

#[cfg(unix)]
#[tokio::test]
async fn videos_that_do_not_play_are_converted_when_ffmpeg_is_there() {
    let avi = || b"RIFF\x10\0\0\0AVI LIST\0\0\0\0 a video that Android cannot play".to_vec();
    let scripts = TempDir::new().unwrap();
    let with = async |script: &str| {
        let ffmpeg = stand_in(scripts.path(), script);
        Cms::with(|config| config.ffmpeg = Some(ffmpeg)).await
    };

    // Without ffmpeg the file is refused as before.
    let cms = Cms::new().await;
    cms.upload("old.avi", avi())
        .await
        .error(422, "unsupported_media");
    assert_eq!(
        cms.get("/api/overview").await.json()["converts_videos"],
        false
    );

    let good = format!(
        "echo \"$*\" > '{}/arguments'; cp '{}/../../testdata/media/red-2s.mp4' \"$last\"",
        scripts.path().display(),
        env!("CARGO_MANIFEST_DIR")
    );
    let cms = with(&good).await;
    assert_eq!(
        cms.get("/api/overview").await.json()["converts_videos"],
        true
    );
    let media = cms.upload("old.avi", avi()).await.expect(201).json();
    assert_eq!(
        (&media["converted"], &media["codec"], &media["name"]),
        (&json!(true), &json!("avc1"), &json!("old.avi"))
    );
    assert_eq!(media["size"], fixture("red-2s.mp4").len());
    // ffmpeg is told the container, so that it does not guess one.
    let arguments = std::fs::read_to_string(scripts.path().join("arguments")).unwrap();
    assert!(arguments.contains(" -f avi -i "), "{arguments}");
    // Stored and served is the result, under its own hash.
    let token = cms.pair("TV").await.1;
    let playlist = cms.playlist("P", &[media["id"].as_i64().unwrap()]).await;
    cms.call(
        "PUT",
        "/api/settings",
        json!({"timezone": "UTC", "default_playlist_id": playlist}),
    )
    .await
    .expect(200);
    let served = cms
        .device(&token, &format!("/api/device/media/{}", media["id"]), &[])
        .await
        .expect(200);
    assert_eq!(served.body, fixture("red-2s.mp4"));
    // Playable files are left alone, and text never reaches ffmpeg.
    assert_eq!(
        cms.upload("poster.png", fixture("poster.png"))
            .await
            .expect(201)
            .json()["converted"],
        false
    );
    let playlist = b"#EXTM3U\n#EXTINF:1,\nfile:///etc/passwd\n".to_vec();
    let message = cms
        .upload("list.m3u8", playlist)
        .await
        .error(422, "unsupported_media")["message"]
        .to_string();
    assert!(!message.contains("Converting"), "{message}");
    // Neither does a playlist that looks binary, nor what was refused for
    // another reason than its format.
    std::fs::remove_file(scripts.path().join("arguments")).unwrap();
    let hidden = b"#EXTM3U\n#EXTINF:1,\nfile:///etc/passwd\n#\0\xff".to_vec();
    cms.upload("list.avi", hidden)
        .await
        .error(422, "unsupported_media");
    let video = fixture("red-2s.mp4");
    let message = cms
        .upload("cut.mp4", video[..video.len() / 2].to_vec())
        .await
        .error(422, "unsupported_media")["message"]
        .to_string();
    assert!(message.contains("incomplete or damaged"), "{message}");
    let mut large = fixture("poster.png");
    large[16..24].copy_from_slice(&[0, 1, 0, 0, 0, 1, 0, 0]);
    let message = cms
        .upload("large.png", large)
        .await
        .error(422, "unsupported_media")["message"]
        .to_string();
    assert!(message.contains("64 megapixels"), "{message}");
    assert!(!scripts.path().join("arguments").exists());
    let left = || {
        std::fs::read_dir(cms.dir.path().join("data/tmp"))
            .unwrap()
            .count()
    };
    assert_eq!(left(), 0);

    // A failure of ffmpeg is passed on, without the name of the temporary file.
    let cms = with("echo \"${11}: Invalid data found when processing input\" >&2; exit 1").await;
    let message = cms
        .upload("old.avi", avi())
        .await
        .error(422, "unsupported_media")["message"]
        .to_string();
    assert!(
        message.contains("Converting it did not work either")
            && message.contains("Invalid data found"),
        "{message}"
    );
    assert!(!message.contains("/tmp/"), "{message}");
    // A result that is no video either is refused as well.
    let cms = with("echo nothing > \"$last\"").await;
    cms.upload("old.avi", avi())
        .await
        .error(422, "unsupported_media");
    assert_eq!(
        std::fs::read_dir(cms.dir.path().join("data/tmp"))
            .unwrap()
            .count(),
        0
    );
    assert_eq!(cms.get("/api/media").await.json(), json!([]));
}

/// Exercise the actual encoder, filters and container parser together.
#[tokio::test]
#[ignore = "requires ffmpeg with libx264"]
async fn real_ffmpeg_converts_avi_without_upscaling() {
    let ffmpeg = std::env::var_os("SIGNOX_FFMPEG").unwrap_or_else(|| "ffmpeg".into());
    let dir = TempDir::new().unwrap();
    let avi = dir.path().join("small.avi");
    let status = std::process::Command::new(&ffmpeg)
        .args(["-nostdin", "-loglevel", "error", "-f", "lavfi", "-i"])
        .arg("color=blue:size=320x180:duration=1")
        .args(["-c:v", "mpeg4"])
        .arg(&avi)
        .status()
        .unwrap();
    assert!(status.success());
    let cms = Cms::with(|config| config.ffmpeg = Some(ffmpeg.into())).await;
    let media = cms
        .upload("small.avi", std::fs::read(avi).unwrap())
        .await
        .expect(201)
        .json();
    assert_eq!(media["converted"], true);
    assert_eq!(media["codec"], "avc1");
    assert_eq!(media["width"], 320);
    assert_eq!(media["height"], 180);
}

#[tokio::test]
async fn restore_never_installs_a_database_over_unclaimed_files() {
    let cms = Cms::new().await;
    let base = TempDir::new().unwrap();
    let saved = base.path().join("archive");
    backup::create(&cms.app.config.data_dir, &saved).unwrap();
    let data = base.path().join("data");
    std::fs::create_dir_all(data.join("media")).unwrap();
    std::fs::write(data.join("media/keep"), "original").unwrap();
    assert!(backup::restore(&data, &saved, false).is_err());
    assert!(!data.join("signox.db").exists());
    assert_eq!(std::fs::read(data.join("media/keep")).unwrap(), b"original");
    backup::restore(&data, &saved, true).unwrap();
    let old = std::fs::read_dir(&data)
        .unwrap()
        .flatten()
        .find(|f| {
            f.file_name()
                .to_string_lossy()
                .starts_with("before-restore-")
        })
        .unwrap();
    assert_eq!(
        std::fs::read(old.path().join("media/keep")).unwrap(),
        b"original"
    );
}

#[tokio::test]
async fn incomplete_or_redirected_backups_do_not_pass_verification() {
    let cms = Cms::new().await;
    cms.media("poster.png").await;
    let saved = cms.dir.path().join("archive");
    backup::create(&cms.app.config.data_dir, &saved).unwrap();
    let db = rusqlite::Connection::open(saved.join("signox.db")).unwrap();
    let hash: String = db
        .query_row("SELECT sha256 FROM media", [], |row| row.get(0))
        .unwrap();
    let file = saved.join("media").join(&hash);
    std::fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink(cms.app.config.data_dir.join("media").join(&hash), &file).unwrap();
    assert!(backup::verify(&saved).is_err());
    std::fs::remove_file(&file).unwrap();
    std::fs::write(file, fixture("poster.png")).unwrap();
    db.execute("UPDATE media SET size = size + 1", []).unwrap();
    assert!(backup::verify(&saved).is_err());
    db.execute("UPDATE media SET size = size - 1", []).unwrap();
    backup::verify(&saved).unwrap();
    db.execute("DROP TABLE activity", []).unwrap();
    assert!(backup::verify(&saved).is_err());
    let fresh = TempDir::new().unwrap();
    assert!(backup::restore(fresh.path(), &saved, false).is_err());
    assert!(!fresh.path().join("signox.db").exists());
}

#[tokio::test]
async fn a_lost_or_damaged_preview_does_not_prevent_backup_or_restore() {
    let cms = Cms::new().await;
    let id = cms.media("poster.jpg").await;
    let path = format!("/api/media/{id}/thumbnail");
    let request = cms.request("PUT", &path).body(fixture("poster.jpg").into());
    send(&cms.router, request.unwrap()).await.expect(204);
    let data = &cms.app.config.data_dir;
    let previews = |db: &Path| -> i64 {
        rusqlite::Connection::open(db.join("signox.db"))
            .unwrap()
            .query_row("SELECT SUM(has_thumb) FROM media", [], |r| r.get(0))
            .unwrap()
    };
    let intact = cms.dir.path().join("intact");
    backup::create(data, &intact).unwrap();
    assert_eq!(previews(&intact), 1);

    // A power cut can leave an empty file behind.
    let live = data.join(format!("thumbs/{id}.jpg"));
    std::fs::write(&live, []).unwrap();
    for name in ["empty", "missing"] {
        let saved = cms.dir.path().join(name);
        assert_eq!(backup::create(data, &saved).unwrap(), 1);
        assert_eq!(backup::verify(&saved).unwrap(), 1);
        assert_eq!(previews(&saved), 0);
        let _ = std::fs::remove_file(&live);
    }

    // An older archive that lacks the preview still has all of its content.
    std::fs::remove_file(intact.join(format!("thumbs/{id}.jpg"))).unwrap();
    assert_eq!(backup::verify(&intact).unwrap(), 1);
    let fresh = TempDir::new().unwrap();
    assert_eq!(backup::restore(fresh.path(), &intact, false).unwrap(), 1);
    assert_eq!(previews(fresh.path()), 0);
}

#[tokio::test]
async fn media_on_a_linked_disk_can_be_served_and_backed_up() {
    let cms = Cms::new().await;
    cms.media("poster.png").await;
    let base = TempDir::new().unwrap();
    let saved = base.path().join("archive");
    backup::create(&cms.app.config.data_dir, &saved).unwrap();
    let config = config(base.path());
    let data = config.data_dir.clone();
    backup::restore(&data, &saved, false).unwrap();
    let disk = base.path().join("disk");
    std::fs::rename(data.join("media"), &disk).unwrap();
    std::os::unix::fs::symlink(&disk, data.join("media")).unwrap();
    drop(App::open(config).unwrap());
    let copy = base.path().join("copy");
    assert_eq!(backup::create(&data, &copy).unwrap(), 1);
    assert_eq!(backup::verify(&copy).unwrap(), 1);
    assert!(!copy.join("media").is_symlink());

    // An archive with a redirected folder is still refused.
    std::fs::remove_dir_all(copy.join("media")).unwrap();
    std::os::unix::fs::symlink(&disk, copy.join("media")).unwrap();
    assert!(backup::verify(&copy).is_err());
}

#[test]
fn startup_refuses_to_clear_uploads_inside_the_library() {
    let dir = TempDir::new().unwrap();
    let config = config(dir.path());
    let media = config.data_dir.join("media");
    std::fs::create_dir_all(&media).unwrap();
    let file = media.join("a".repeat(64));
    std::fs::write(&file, "content").unwrap();
    std::os::unix::fs::symlink(&media, config.data_dir.join("tmp")).unwrap();
    assert!(App::open(config).is_err());
    assert!(file.exists());
}

#[test]
fn startup_preserves_unrelated_files_in_the_temporary_directory() {
    let dir = TempDir::new().unwrap();
    let config = config(dir.path());
    let tmp = config.data_dir.join("tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::write(tmp.join("keep"), "document").unwrap();
    let interrupted = tmp.join("a".repeat(64));
    std::fs::write(&interrupted, "interrupted").unwrap();
    let _cms = App::open(config).unwrap();
    assert!(!interrupted.exists());
    assert_eq!(std::fs::read(tmp.join("keep")).unwrap(), b"document");
}

#[tokio::test]
async fn backup_does_not_remove_existing_staging_directories_or_replace_with_a_newer_database() {
    let cms = Cms::new().await;
    let base = TempDir::new().unwrap();
    let path = base.path().join("archive");
    let other = base.path().join("archive.partial");
    std::fs::create_dir(&other).unwrap();
    std::fs::write(other.join("keep"), "original").unwrap();
    backup::create(&cms.app.config.data_dir, &path).unwrap();
    assert_eq!(
        std::fs::read_to_string(other.join("keep")).unwrap(),
        "original"
    );

    let data = base.path().join("destination");
    backup::restore(&data, &path, false).unwrap();
    let original = std::fs::read(data.join("signox.db")).unwrap();
    rusqlite::Connection::open(path.join("signox.db"))
        .unwrap()
        .pragma_update(None, "user_version", 100_000)
        .unwrap();
    assert!(backup::restore(&data, &path, true).is_err());
    assert_eq!(std::fs::read(data.join("signox.db")).unwrap(), original);
}

#[tokio::test]
async fn rotation_keeps_the_newest_valid_snapshots_and_skips_unrelated_directories() {
    let cms = Cms::new().await;
    let data = &cms.app.config.data_dir;
    let root = TempDir::new().unwrap();
    let snapshot = |n: u32| root.path().join(format!("signox-20261226-{n:06}"));
    let staging = |c: &str| {
        root.path()
            .join(format!("signox-20261226-000000.partial-{}", c.repeat(64)))
    };
    let owned = staging("a");
    let unrelated = staging("b");
    std::fs::create_dir(&owned).unwrap();
    std::fs::write(owned.join(".signox-rotation-v1"), []).unwrap();
    std::fs::create_dir(&unrelated).unwrap();
    std::fs::write(unrelated.join("keep"), "mine").unwrap();
    std::fs::create_dir(snapshot(0)).unwrap();
    assert!(backup::rotate(data, &snapshot(1), 0).is_err());
    assert!(backup::rotate(data, &root.path().join("custom"), 1).is_err());
    backup::rotate(data, &snapshot(1), 2).unwrap();
    assert!(!owned.exists());
    assert_eq!(std::fs::read(unrelated.join("keep")).unwrap(), b"mine");
    backup::rotate(data, &snapshot(2), 2).unwrap();
    assert!(backup::rotate(data, &snapshot(2), 1).is_err());
    assert!(snapshot(1).exists());
    backup::rotate(data, &snapshot(3), 2).unwrap();
    assert!(snapshot(0).exists());
    assert!(!snapshot(1).exists());
    assert_eq!(backup::verify(&snapshot(2)).unwrap(), 0);
    assert_eq!(backup::verify(&snapshot(3)).unwrap(), 0);
}

#[tokio::test]
async fn administrators_can_end_other_sessions_without_losing_their_own() {
    let mut cms = Cms::new().await;
    let original = cms.cookie.clone();
    let login = json!({"username": "admin", "password": PASSWORD});
    cms.cookie = cookie(&cms.call("POST", "/api/session", login).await.expect(200));
    assert_eq!(cms.get("/api/session").await.json()["other_sessions"], 1);
    cms.call("DELETE", "/api/account/other-sessions", Value::Null)
        .await
        .expect(204);
    assert_eq!(
        cms.get("/api/session").await.expect(200).json()["other_sessions"],
        0
    );
    cms.cookie = original;
    cms.get("/api/session").await.expect(401);
}
