//! Sends one JSON document to an address that the administrator configured.
//! Small on purpose: one request, no redirects, no connection reuse.

use std::{sync::Arc, time::Duration};

use axum::http::Uri;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpStream,
};
use tokio_rustls::{
    TlsConnector,
    rustls::{ClientConfig, RootCertStore, pki_types::ServerName},
};

const TIMEOUT: Duration = Duration::from_secs(10);

struct Target {
    tls: bool,
    host: String,
    port: u16,
    /// As it goes into the `Host` header.
    authority: String,
    path: String,
}

fn target(url: &str) -> Option<Target> {
    let uri: Uri = url.trim().parse().ok()?;
    let tls = match uri.scheme_str()? {
        "https" => true,
        "http" => false,
        _ => return None,
    };
    let authority = uri.authority()?;
    // Credentials in the address would end up in the request line of a proxy.
    if authority.as_str().contains('@') || authority.host().is_empty() {
        return None;
    }
    // http::Uri accepts authorities such as "host:invalid". Default only
    // when the port was omitted, never when the supplied port is unusable.
    let port = if authority.as_str() == authority.host() {
        if tls { 443 } else { 80 }
    } else {
        authority.port_u16().filter(|port| *port != 0)?
    };
    Some(Target {
        tls,
        host: authority
            .host()
            .trim_matches(|c| c == '[' || c == ']')
            .to_owned(),
        port,
        authority: authority.as_str().to_owned(),
        path: uri.path_and_query().map_or("/", |p| p.as_str()).to_owned(),
    })
}

/// Whether `url` is an address this module can call.
pub fn is_valid(url: &str) -> bool {
    url.len() <= 2000 && target(url).is_some()
}

async fn exchange(
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    request: &[u8],
) -> std::io::Result<Vec<u8>> {
    stream.write_all(request).await?;
    stream.flush().await?;
    // The status line is all that matters.
    let mut answer = Vec::with_capacity(64);
    let mut buffer = [0; 64];
    while answer.len() < 64 && !answer.contains(&b'\n') {
        match stream.read(&mut buffer).await? {
            0 => break,
            n => answer.extend_from_slice(&buffer[..n]),
        }
    }
    Ok(answer)
}

/// Posts `body` and succeeds on a 2xx answer. The messages are meant for the
/// administrator and never contain the address, which may hold a secret.
pub async fn post_json(url: &str, body: &serde_json::Value) -> Result<(), String> {
    post_with_roots(url, body, || {
        RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned())
    })
    .await
}

async fn post_with_roots(
    url: &str,
    body: &serde_json::Value,
    roots: impl FnOnce() -> RootCertStore,
) -> Result<(), String> {
    let target = target(url).ok_or("The webhook address is not valid.")?;
    let body = body.to_string();
    let request = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: Signox/{}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        target.path,
        target.authority,
        env!("CARGO_PKG_VERSION"),
        body.len(),
    );
    let call = async {
        let stream = TcpStream::connect((target.host.as_str(), target.port)).await?;
        if !target.tls {
            return exchange(stream, request.as_bytes()).await;
        }
        // ring is what the server side of TLS uses too. The newer default
        // would need a C compiler and CMake for every build.
        #[expect(deprecated)]
        let provider = tokio_rustls::rustls::crypto::ring::default_provider();
        let config = ClientConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .map_err(std::io::Error::other)?
            .with_root_certificates(roots())
            .with_no_client_auth();
        let name = ServerName::try_from(target.host.clone()).map_err(std::io::Error::other)?;
        let stream = TlsConnector::from(Arc::new(config))
            .connect(name, stream)
            .await?;
        exchange(stream, request.as_bytes()).await
    };
    let answer = match tokio::time::timeout(TIMEOUT, call).await {
        Err(_) => return Err("The webhook did not answer within 10 seconds.".into()),
        Ok(Err(e)) => return Err(format!("The webhook cannot be reached: {e}.")),
        Ok(Ok(answer)) => answer,
    };
    let status = String::from_utf8_lossy(&answer)
        .split(' ')
        .nth(1)
        .and_then(|s| s.trim().parse::<u16>().ok())
        .ok_or("The webhook gave an answer that is not HTTP.")?;
    match status {
        200..=299 => Ok(()),
        _ => Err(format!("The webhook answered with status {status}.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let t = target("https://hooks.example.com/services/T0/B0?x=1").unwrap();
        assert_eq!(
            (t.tls, t.host.as_str(), t.port),
            (true, "hooks.example.com", 443)
        );
        assert_eq!(t.path, "/services/T0/B0?x=1");
        let t = target("http://[::1]:8123/api").unwrap();
        assert_eq!(
            (t.tls, t.host.as_str(), t.port, t.authority.as_str()),
            (false, "::1", 8123, "[::1]:8123")
        );
        assert_eq!(target("http://example.com").unwrap().path, "/");
        for bad in [
            "",
            "example.com/hook",
            "ftp://example.com/",
            "https://user:pw@example.com/",
            "https://example.com:invalid/hook",
            "https://example.com:0/hook",
            "https://example.com:65536/hook",
            "https://example.com:/hook",
            "/hook",
            "https://",
        ] {
            assert!(!is_valid(bad), "{bad}");
        }
    }

    /// Exercise the real certificate verifier without sending any external
    /// webhook or installing a trust anchor on the host.
    #[tokio::test]
    async fn https_with_a_verified_certificate() {
        use tokio_rustls::{
            TlsAcceptor,
            rustls::{
                ServerConfig,
                pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
            },
        };
        let dir = tempfile::tempdir().unwrap();
        let generated = std::process::Command::new("openssl")
            .current_dir(dir.path())
            .args([
                "req",
                "-x509",
                "-newkey",
                "ec",
                "-pkeyopt",
                "ec_paramgen_curve:prime256v1",
                "-nodes",
                "-days",
                "1",
                "-subj",
                "/CN=localhost",
                "-addext",
                "subjectAltName=IP:127.0.0.1",
                "-addext",
                "basicConstraints=critical,CA:FALSE",
                "-out",
                "cert.pem",
                "-keyout",
                "key.pem",
            ])
            .output()
            .unwrap();
        assert!(
            generated.status.success(),
            "{}",
            String::from_utf8_lossy(&generated.stderr)
        );
        let cert = CertificateDer::from_pem_file(dir.path().join("cert.pem")).unwrap();
        let key = PrivateKeyDer::from_pem_file(dir.path().join("key.pem")).unwrap();
        let mut roots = RootCertStore::empty();
        roots.add(cert.clone()).unwrap();
        #[expect(deprecated)]
        let provider = tokio_rustls::rustls::crypto::ring::default_provider();
        let config = ServerConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("https://{}/hook", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let acceptor = TlsAcceptor::from(Arc::new(config));
            let (stream, _) = listener.accept().await.unwrap();
            assert!(acceptor.accept(stream).await.is_err());
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = acceptor.accept(stream).await.unwrap();
            let mut request = [0; 19];
            socket.read_exact(&mut request).await.unwrap();
            assert_eq!(&request, b"POST /hook HTTP/1.1");
            socket
                .write_all(b"HTTP/1.1 204 No Content\r\n\r\n")
                .await
                .unwrap();
            socket.shutdown().await.unwrap();
        });
        let body = serde_json::json!({ "text": "test" });
        assert!(
            post_json(&url, &body)
                .await
                .is_err_and(|e| e.contains("cannot be reached"))
        );
        post_with_roots(&url, &body, || roots).await.unwrap();
        tokio::time::timeout(TIMEOUT, server)
            .await
            .unwrap()
            .unwrap();
    }
}
