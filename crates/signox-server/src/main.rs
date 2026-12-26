use std::{
    io::{Read, Write},
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream},
    path::Path,
    process::ExitCode,
    time::Duration,
};

use axum_server::{Handle, tls_rustls::RustlsConfig};
use hyper_util::rt::TokioTimer;
use signox_server::{
    alerts,
    app::{App, Ctx, health_router, router},
    auth, backup,
    config::{self, Config},
    db::Db,
};

const USAGE: &str = "\
Signox CMS

Usage: signox-server [COMMAND]

Commands:
  serve                          Run the server (default)
  healthcheck                    Exit with 0 if the local server is healthy
  backup <DIR> [--keep N]        Write a backup, optionally rotating dated snapshots
  verify-backup <DIR>            Check a backup without restoring it
  restore <DIR> [--replace]      Restore a backup while the server is stopped
  set-password <USER>            Read a password from standard input and set it

Configuration is read from SIGNOX_* environment variables; see docs/installation.md.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        [] | ["serve"] => serve(),
        ["healthcheck"] => healthcheck(),
        ["backup", dir] => config().and_then(|c| {
            let files = backup::create(&c.data_dir, Path::new(dir))?;
            println!("Backup with {files} media files written to {dir}");
            Ok(())
        }),
        ["backup", dir, "--keep", keep] => config().and_then(|c| {
            let keep = keep
                .parse()
                .map_err(|_| "Use a positive retention count.")?;
            let files = backup::rotate(&c.data_dir, Path::new(dir), keep)?;
            println!("Backup with {files} media files written to {dir}");
            Ok(())
        }),
        ["verify-backup", dir] => backup::verify(Path::new(dir)).map(|count| {
            println!("Verified the database, {count} media files and any player APK.");
        }),
        ["restore", dir] => restore(dir, false),
        ["restore", dir, "--replace"] | ["restore", "--replace", dir] => restore(dir, true),
        ["set-password", user] => set_password(user),
        ["help" | "-h" | "--help"] => {
            println!("{USAGE}");
            Ok(())
        }
        ["-V" | "--version"] => {
            println!("signox-server {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        _ => Err(format!("unknown command\n\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn config() -> Result<Config, String> {
    Config::from_env()
}

fn restore(dir: &str, replace: bool) -> Result<(), String> {
    let files = backup::restore(&config()?.data_dir, Path::new(dir), replace)?;
    println!("Restored {files} media files from {dir}");
    Ok(())
}

fn set_password(user: &str) -> Result<(), String> {
    let mut password = String::new();
    std::io::stdin()
        .read_line(&mut password)
        .map_err(|e| e.to_string())?;
    let password = password.trim_end_matches(['\r', '\n']).to_owned();
    let dir = config()?.data_dir;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let _guard = backup::online_access(&dir)?;
    let db = Db::open_current(&dir.join("signox.db"))?;
    let user = user.to_owned();
    runtime()?
        .block_on(db.call(move |c| auth::set_password(c, &user, &password)))
        .map_err(|e| e.message)?;
    println!("Password set. All sessions of this user have ended.");
    Ok(())
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_multi_thread()
        // Requests wait for disks and networks, not for CPUs.
        .worker_threads(std::thread::available_parallelism().map_or(2, |n| n.get().min(4)))
        .max_blocking_threads(32)
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
}

fn healthcheck() -> Result<(), String> {
    let config = config()?;
    let address = if config.tls.is_some() {
        SocketAddr::from((Ipv4Addr::LOCALHOST, config.health_port))
    } else if !config.listen.ip().is_unspecified() {
        config.listen
    } else if config.listen.is_ipv6() {
        SocketAddr::from((Ipv6Addr::LOCALHOST, config.listen.port()))
    } else {
        SocketAddr::from((Ipv4Addr::LOCALHOST, config.listen.port()))
    };
    let timeout = Duration::from_secs(4);
    let request = || -> std::io::Result<String> {
        let mut stream = TcpStream::connect_timeout(&address, timeout)?;
        stream.set_read_timeout(Some(timeout))?;
        stream
            .write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
        let mut response = String::new();
        stream.read_to_string(&mut response)?;
        Ok(response)
    };
    match request() {
        Ok(response) if response.starts_with("HTTP/1.1 200") => Ok(()),
        Ok(response) => Err(response.lines().next().unwrap_or("empty response").into()),
        Err(e) => Err(e.to_string()),
    }
}

fn serve() -> Result<(), String> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("SIGNOX_LOG")
                .unwrap_or_else(|_| "info".into()),
        )
        .init();
    let config = config()?;
    let (app, setup_code) = App::open(config)?;
    runtime()?.block_on(run(app, setup_code))
}

async fn run(app: Ctx, setup_code: String) -> Result<(), String> {
    let config = app.config.clone();
    if app
        .db
        .call(|c| auth::has_users(c))
        .await
        .map_err(|e| e.message)?
    {
        // Nothing to do; the configured password applies to the first start only.
    } else if let Some((user, password)) = config::initial_admin()? {
        app.db
            .call(move |c| auth::set_password(c, &user, &password))
            .await
            .map_err(|e| format!("cannot create the administrator: {}", e.message))?;
        tracing::info!("created the administrator from the configuration");
    } else {
        tracing::info!(
            "no administrator exists yet; open the dashboard and enter setup code {setup_code}"
        );
    }
    match &config.ffmpeg {
        Some(path) => {
            tracing::info!(ffmpeg = %path.display(), "videos that do not play are converted")
        }
        None => tracing::info!("ffmpeg not found; videos that do not play are refused"),
    }
    if !config.web_dir.join("index.html").is_file() {
        tracing::warn!(dir = %config.web_dir.display(), "dashboard files not found; only the API is available");
    }

    let handle = Handle::new();
    tokio::spawn(shutdown(app.clone(), handle.clone()));
    tokio::spawn(alerts::run(app.clone()));
    let service = router(app.clone()).into_make_service_with_connect_info::<SocketAddr>();
    let scheme = if config.tls.is_some() {
        "https"
    } else {
        "http"
    };
    // Let the OS choose and reserve a port when asked for port zero. Only
    // advertise the actual address after all required sockets have bound.
    let listener = TcpListener::bind(config.listen)
        .map_err(|e| format!("cannot bind {}: {e}", config.listen))?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    let outcome = if let Some((cert, key)) = &config.tls {
        let tls = RustlsConfig::from_pem_file(cert, key)
            .await
            .map_err(|e| format!("cannot load the TLS certificate: {e}"))?;
        let health = SocketAddr::from((Ipv4Addr::LOCALHOST, config.health_port));
        // Bind before reporting a healthy TLS service. Otherwise a port
        // conflict can leave the probe querying an unrelated process.
        let health_server = TcpListener::bind(health)
            .and_then(axum_server::from_tcp)
            .map_err(|e| format!("cannot bind the health check at {health}: {e}"))?;
        tokio::spawn(health_server.serve(health_router(app).into_make_service()));
        let mut server = axum_server::from_tcp_rustls(listener, tls)
            .map_err(|e| e.to_string())?
            .handle(handle);
        limit_headers(server.http_builder());
        tracing::info!("listening on {scheme}://{address}");
        server.serve(service).await
    } else {
        let mut server = axum_server::from_tcp(listener)
            .map_err(|e| e.to_string())?
            .handle(handle);
        limit_headers(server.http_builder());
        tracing::info!("listening on {scheme}://{address}");
        server.serve(service).await
    };
    outcome.map_err(|e| format!("cannot serve on {}: {e}", config.listen))?;
    tracing::info!("stopped");
    Ok(())
}

/// Drops connections that never finish sending their request headers.
fn limit_headers(
    builder: &mut hyper_util::server::conn::auto::Builder<hyper_util::rt::TokioExecutor>,
) {
    builder
        .http1()
        .timer(TokioTimer::new())
        .header_read_timeout(Duration::from_secs(20))
        .max_buf_size(64 * 1024);
}

async fn shutdown(app: Ctx, handle: Handle<SocketAddr>) {
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("signal handlers can be installed");
    tokio::select! {
        _ = terminate.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
    tracing::info!("shutting down");
    app.stop();
    handle.graceful_shutdown(Some(Duration::from_secs(8)));
}
