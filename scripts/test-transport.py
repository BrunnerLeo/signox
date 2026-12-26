#!/usr/bin/env python3
"""Exercise the server's real TLS listener, file secrets and narrow bind addresses."""
import concurrent.futures
import http.client
import json
import os
import re
from pathlib import Path
import secrets
import socket
import ssl
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
BINARY = os.environ.get("SIGNOX_SERVER_BINARY", str(ROOT / "target/release/signox-server"))


def free_port(host):
    with socket.socket(socket.AF_INET6 if ":" in host else socket.AF_INET) as sock:
        sock.bind((host, 0))
        return sock.getsockname()[1]


def exercise(tls):
    host = "127.0.0.1" if tls else "::1"
    try:
        port = free_port(host)
    except OSError:
        if tls or os.environ.get("SIGNOX_REQUIRE_IPV6") == "1":
            raise
        print("IPv6 loopback unavailable, skipped IPv6")
        return
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        password = secrets.token_urlsafe(24)
        secret = folder / "first-password"
        secret.write_text(password + "\n")
        secret.chmod(0o600)
        env = {
            "SIGNOX_LISTEN": "127.0.0.1:0" if tls else "[::1]:0",
            "SIGNOX_ADMIN_PASSWORD_FILE": str(secret),
            "SIGNOX_DATA_DIR": str(folder / "data"),
            "SIGNOX_WEB_DIR": str(ROOT / "web/dist"),
            "SIGNOX_FFMPEG": "off",
            "SIGNOX_LOG": "info",
        }
        if tls:
            cert, key = folder / "cert.pem", folder / "key.pem"
            subprocess.run(["openssl", "req", "-x509", "-nodes", "-newkey", "rsa:2048",
                            "-days", "1", "-subj", "/CN=localhost", "-addext", "subjectAltName=IP:127.0.0.1",
                            "-keyout", str(key), "-out", str(cert)], check=True, capture_output=True, timeout=15)
            ctx = ssl.create_default_context(cafile=str(cert))
            health = port
            env.update(SIGNOX_TLS_CERT=str(cert), SIGNOX_TLS_KEY=str(key), SIGNOX_HEALTH_PORT=str(health))
        log = folder / "startup.log"
        with log.open("wb") as stream, subprocess.Popen([BINARY], env=env, stdout=stream, stderr=stream) as server:
            try:
                address = env["SIGNOX_LISTEN"][:-1]
                scheme = "https" if tls else "http"
                for _ in range(160):
                    if server.poll() is not None:
                        raise RuntimeError("The CMS did not start")
                    line = re.search(re.escape(f"listening on {scheme}://{address}") + r"(\d+)", log.read_text())
                    if line:
                        port = int(line[1])
                        assert port > 0, "Startup must report the bound port"
                        env["SIGNOX_LISTEN"] = address + str(port)
                        break
                    time.sleep(0.05)
                else:
                    raise RuntimeError("No listener address in the CMS log")
                for _ in range(120):
                    if server.poll() is not None:
                        raise RuntimeError("The CMS did not start")
                    try:
                        connection = (http.client.HTTPSConnection(host, port, context=ctx, timeout=3) if tls
                                      else http.client.HTTPConnection(host, port, timeout=3))
                        connection.request("GET", "/healthz")
                        response = connection.getresponse()
                        assert response.status == 200 and json.load(response)["status"] == "ok"
                        break
                    except ConnectionRefusedError:
                        time.sleep(0.05)
                else:
                    raise RuntimeError("Timed out waiting for the CMS")
                subprocess.run([BINARY, "healthcheck"], env=env, check=True, timeout=6)
                body = json.dumps({"username": "admin", "password": password})
                connection.request("POST", "/api/session", body, {"content-type": "application/json", "x-signox-request": "1"})
                response = connection.getresponse()
                assert response.status == 200 and json.load(response)["username"] == "admin"
                cookie = response.headers["Set-Cookie"]
                assert "HttpOnly" in cookie and "SameSite=Strict" in cookie
                if tls:
                    assert "Secure" in cookie and cookie.startswith("__Host-signox=")
                    assert "max-age=" in response.headers["Strict-Transport-Security"]
                    probe = http.client.HTTPConnection(host, health, timeout=3)
                    probe.request("GET", "/api/session")
                    assert probe.getresponse().status == 404
                    probe.close()
                    # The first CMS owns the health port. A second instance
                    # must not silently report the first one's health.
                    conflict = dict(env, SIGNOX_DATA_DIR=str(folder / "other"),
                                    SIGNOX_LISTEN=f"127.0.0.1:{free_port(host)}")
                    other = subprocess.run([BINARY], env=conflict, capture_output=True, timeout=10)
                    assert other.returncode != 0 and b"cannot bind the health check" in other.stderr
                    assert b"listening on " not in other.stdout + other.stderr
                    print("Verified HTTPS, secure cookie, HSTS, password file, health-only port and bind conflict")
                else:
                    conflict = dict(env, SIGNOX_DATA_DIR=str(folder / "same-port"))
                    other = subprocess.run([BINARY], env=conflict, capture_output=True, timeout=10)
                    assert other.returncode != 0 and b"listening on " not in other.stdout + other.stderr
                    print("Verified IPv6-only HTTP, authentication and health check")
                connection.close()
            finally:
                server.terminate()
                server.wait(timeout=10)


if __name__ == "__main__":
    with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
        list(pool.map(exercise, [True, False]))
