use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

struct ChildGuard {
    child: Child,
    data_dir: PathBuf,
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.data_dir);
    }
}

fn find_free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind free port");
    listener.local_addr().unwrap().port()
}

fn spawn_real_sensr() -> (ChildGuard, u16) {
    let port = find_free_port();
    let data_dir = std::env::temp_dir().join(format!(
        "sensr_e2e_{}_{}",
        std::process::id(),
        port
    ));
    let _ = fs::remove_dir_all(&data_dir);
    fs::create_dir_all(&data_dir).expect("create temp data dir");

    let bin = env!("CARGO_BIN_EXE_sensr");
    let child = Command::new(bin)
        .arg("--silent")
        .env("PORT", port.to_string())
        .env("SENSR_DATA_DIR", &data_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn real sensr binary");

    let guard = ChildGuard { child, data_dir };

    // Wait up to 8s for real HTTP server to listen
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut ready = false;
    while Instant::now() < deadline {
        if let Ok(resp) = send_raw_http(
            "127.0.0.1",
            port,
            &format!("GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"),
        ) {
            if resp.starts_with("HTTP/1.1 200 OK") {
                ready = true;
                break;
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
    assert!(ready, "real sensr binary did not become healthy on port {port}");
    (guard, port)
}

fn send_raw_http(ip: &str, port: u16, raw: &str) -> std::io::Result<String> {
    let mut s = TcpStream::connect((ip, port))?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(4)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(4)));
    s.write_all(raw.as_bytes())?;
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    Ok(out)
}

fn split_headers_body(resp: &str) -> (&str, &str) {
    resp.split_once("\r\n\r\n").unwrap_or((resp, ""))
}

fn extract_set_cookie_value(headers: &str) -> Option<String> {
    for line in headers.split("\r\n") {
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("set-cookie:") {
            if let Some(pos) = line.find("sensr_auth=") {
                let rest = &line[pos + 11..];
                let val = rest.split(';').next().unwrap_or("").trim();
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

#[test]
fn e2e_real_binary_security_framing_pairing_and_lan_isolation() {
    let (mut srv, port) = spawn_real_sensr();

    // 1. /api/health succeeds on loopback, includes security headers, and NEVER leaks auth.token or pairUrl
    let tok_disk = fs::read_to_string(srv.data_dir.join("auth.token"))
        .expect("auth.token created")
        .trim()
        .to_string();
    assert_eq!(tok_disk.len(), 32);

    let health_resp = send_raw_http(
        "127.0.0.1",
        port,
        &format!("GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"),
    )
    .expect("health req");
    let (hhdr, hbody) = split_headers_body(&health_resp);
    assert!(hhdr.starts_with("HTTP/1.1 200 OK"), "hhdr={hhdr}");
    assert!(hhdr.contains("X-Frame-Options: DENY"), "missing XFO: {hhdr}");
    assert!(hhdr.contains("X-Content-Type-Options: nosniff"), "missing nosniff: {hhdr}");
    assert!(
        hhdr.contains("Content-Security-Policy: frame-ancestors 'none'"),
        "missing CSP: {hhdr}"
    );
    assert!(!hbody.contains(&tok_disk), "health leaked raw auth.token!");
    assert!(!hbody.contains("pairUrl"), "health must not contain pairUrl!");
    let health_json: serde_json::Value = serde_json::from_str(hbody).expect("health json");
    assert_eq!(health_json["authEnabled"], true);

    // 2. DNS rebinding blocked on loopback (evil.com Host + matching Origin)
    let rebind_get = send_raw_http(
        "127.0.0.1",
        port,
        &format!(
            "GET /api/health HTTP/1.1\r\nHost: evil.com:{port}\r\nOrigin: http://evil.com:{port}\r\nConnection: close\r\n\r\n"
        ),
    )
    .unwrap();
    assert!(rebind_get.starts_with("HTTP/1.1 403 Forbidden"), "rebind_get={rebind_get}");

    let rebind_elev = send_raw_http(
        "127.0.0.1",
        port,
        &format!(
            "POST /api/elevate HTTP/1.1\r\nHost: evil.com:{port}\r\nOrigin: http://evil.com:{port}\r\nX-Sensr-Requested: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        ),
    )
    .unwrap();
    assert!(rebind_elev.starts_with("HTTP/1.1 403 Forbidden"), "rebind_elev={rebind_elev}");

    // 3. Cross-site GET /api/health & non-JSON POST CSRF blocked on loopback
    let xs_get = send_raw_http(
        "127.0.0.1",
        port,
        &format!(
            "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nSec-Fetch-Site: cross-site\r\nConnection: close\r\n\r\n"
        ),
    )
    .unwrap();
    assert!(xs_get.starts_with("HTTP/1.1 403 Forbidden"), "xs_get={xs_get}");

    let form_csrf = send_raw_http(
        "127.0.0.1",
        port,
        &format!(
            "POST /api/action HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: text/plain\r\nContent-Length: 17\r\nConnection: close\r\n\r\n{{\"action\":\"lock\"}}"
        ),
    )
    .unwrap();
    assert!(
        form_csrf.starts_with("HTTP/1.1 415 Unsupported Media Type"),
        "form_csrf={form_csrf}"
    );

    // 4. UTF-8 boundary hostile headers MUST NOT crash the real binary
    let utf8_origin = send_raw_http(
        "127.0.0.1",
        port,
        &format!(
            "POST /api/action HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nOrigin: éééééééé\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
        ),
    )
    .unwrap();
    assert!(utf8_origin.starts_with("HTTP/1.1 403 Forbidden"), "utf8_origin={utf8_origin}");
    assert!(srv.child.try_wait().unwrap().is_none(), "server crashed on UTF-8 Origin!");

    // 5. HTTP framing / request smuggling defenses on the real binary
    let oversized = send_raw_http(
        "127.0.0.1",
        port,
        &format!(
            "POST /api/layout HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: 70000\r\n\r\n"
        ),
    )
    .unwrap();
    assert!(oversized.starts_with("HTTP/1.1 413 Payload Too Large"), "oversized={oversized}");

    let chunked = send_raw_http(
        "127.0.0.1",
        port,
        &format!(
            "POST /api/layout HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n"
        ),
    )
    .unwrap();
    assert!(chunked.starts_with("HTTP/1.1 501 Not Implemented"), "chunked={chunked}");

    let dup_cl = send_raw_http(
        "127.0.0.1",
        port,
        &format!(
            "POST /api/layout HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 2\r\nContent-Length: 4\r\n\r\n{{}}"
        ),
    )
    .unwrap();
    assert!(dup_cl.starts_with("HTTP/1.1 400 Bad Request"), "dup_cl={dup_cl}");

    let head_sse = send_raw_http(
        "127.0.0.1",
        port,
        &format!("HEAD /api/stream HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"),
    )
    .unwrap();
    assert!(head_sse.starts_with("HTTP/1.1 405 Method Not Allowed"), "head_sse={head_sse}");

    // 6. Ephemeral single-use QR pairing code via POST /api/pair-code
    let pair_mint = send_raw_http(
        "127.0.0.1",
        port,
        &format!(
            "POST /api/pair-code HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
        ),
    )
    .unwrap();
    let (pm_hdr, pm_body) = split_headers_body(&pair_mint);
    assert!(pm_hdr.starts_with("HTTP/1.1 200 OK"), "pair_mint={pair_mint}");
    let pm_json: serde_json::Value = serde_json::from_str(pm_body).unwrap();
    let pair_url = pm_json["pairUrl"].as_str().expect("pairUrl");
    let code = pair_url.split("?pair=").nth(1).expect("pair query param");
    assert_eq!(code.len(), 32);
    assert_ne!(code, tok_disk, "ephemeral pair code must differ from session token");

    // 7. Real non-loopback LAN tests if host has a routable LAN IPv4
    let lan_url = health_json["lanUrl"].as_str().unwrap_or("");
    let lan_ip = lan_url
        .strip_prefix("http://")
        .and_then(|s| s.split(':').next())
        .unwrap_or("");
    if !lan_ip.is_empty() && lan_ip != "127.0.0.1" && TcpStream::connect((lan_ip, port)).is_ok() {
        // 7a. Unpaired LAN UTF-8 Authorization exploit -> 401 + Connection: close, server stays alive!
        let lan_utf8 = send_raw_http(
            lan_ip,
            port,
            &format!(
                "GET /api/health HTTP/1.1\r\nHost: {lan_ip}:{port}\r\nAuthorization: aaaaaaé\r\nConnection: keep-alive\r\n\r\n"
            ),
        )
        .unwrap();
        assert!(lan_utf8.starts_with("HTTP/1.1 401 Unauthorized"), "lan_utf8={lan_utf8}");
        assert!(
            lan_utf8.to_ascii_lowercase().contains("connection: close"),
            "401 MUST close connection (no unauth keep-alive): {lan_utf8}"
        );
        assert!(srv.child.try_wait().unwrap().is_none(), "server crashed on LAN UTF-8!");

        // 7b. Redeem ephemeral single-use pair code over real LAN IP -> 302 + HttpOnly cookie
        let redeem1 = send_raw_http(
            lan_ip,
            port,
            &format!("GET /?pair={code} HTTP/1.1\r\nHost: {lan_ip}:{port}\r\nConnection: close\r\n\r\n"),
        )
        .unwrap();
        let (r1_hdr, _) = split_headers_body(&redeem1);
        assert!(r1_hdr.starts_with("HTTP/1.1 302 Found"), "redeem1={redeem1}");
        assert!(r1_hdr.contains("HttpOnly") && r1_hdr.contains("SameSite=Lax"));
        let cookie_val = extract_set_cookie_value(r1_hdr).expect("sensr_auth cookie");

        // 7c. Replaying the same single-use code MUST fail with 401!
        let redeem2 = send_raw_http(
            lan_ip,
            port,
            &format!("GET /?pair={code} HTTP/1.1\r\nHost: {lan_ip}:{port}\r\nConnection: close\r\n\r\n"),
        )
        .unwrap();
        assert!(
            redeem2.starts_with("HTTP/1.1 401 Unauthorized"),
            "single-use code replayed! {redeem2}"
        );

        // 7d. Paired LAN client can read /api/health, CANNOT call /api/elevate or /api/pair-code
        let lan_ok = send_raw_http(
            lan_ip,
            port,
            &format!(
                "GET /api/health HTTP/1.1\r\nHost: {lan_ip}:{port}\r\nCookie: sensr_auth={cookie_val}\r\nConnection: close\r\n\r\n"
            ),
        )
        .unwrap();
        assert!(lan_ok.starts_with("HTTP/1.1 200 OK"), "lan_ok={lan_ok}");

        let lan_elev = send_raw_http(
            lan_ip,
            port,
            &format!(
                "POST /api/elevate HTTP/1.1\r\nHost: {lan_ip}:{port}\r\nCookie: sensr_auth={cookie_val}\r\nOrigin: http://{lan_ip}:{port}\r\nX-Sensr-Requested: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            ),
        )
        .unwrap();
        assert!(lan_elev.starts_with("HTTP/1.1 403 Forbidden"), "lan_elev={lan_elev}");

        let lan_mint = send_raw_http(
            lan_ip,
            port,
            &format!(
                "POST /api/pair-code HTTP/1.1\r\nHost: {lan_ip}:{port}\r\nCookie: sensr_auth={cookie_val}\r\nOrigin: http://{lan_ip}:{port}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
            ),
        )
        .unwrap();
        assert!(lan_mint.starts_with("HTTP/1.1 403 Forbidden"), "lan_mint={lan_mint}");

        // 7e. Hold 12 idle sockets on LAN IP -> loopback 127.0.0.1 MUST stay 100% responsive!
        let mut held = Vec::new();
        for _ in 0..12 {
            if let Ok(s) = TcpStream::connect((lan_ip, port)) {
                held.push(s);
            }
        }
        let lb_during_flood = send_raw_http(
            "127.0.0.1",
            port,
            &format!("GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"),
        )
        .unwrap();
        assert!(
            lb_during_flood.starts_with("HTTP/1.1 200 OK"),
            "loopback starved by LAN sockets: {lb_during_flood}"
        );
        drop(held);

        // Wait briefly for server threads to observe EOF and release per-IP LAN slots (CI-safe)
        let mut sse_stream = None;
        let sse_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < sse_deadline {
            if let Ok(mut s) = TcpStream::connect((lan_ip, port)) {
                let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
                let req = format!(
                    "GET /api/stream HTTP/1.1\r\nHost: {lan_ip}:{port}\r\nCookie: sensr_auth={cookie_val}\r\n\r\n"
                );
                if s.write_all(req.as_bytes()).is_ok() {
                    let mut hdr_buf = [0u8; 512];
                    if let Ok(n) = s.read(&mut hdr_buf) {
                        if hdr_buf[..n].starts_with(b"HTTP/1.1 200 OK") {
                            sse_stream = Some(s);
                            break;
                        }
                    }
                }
            }
            thread::sleep(Duration::from_millis(50));
        }
        let mut active_lan_sse = sse_stream.expect("paired LAN SSE stream should connect");

        // 7f. Token rotation from loopback IMMEDIATELY disconnects active LAN SSE AND revokes cookie!
        let rot = send_raw_http(
            "127.0.0.1",
            port,
            &format!(
                "POST /api/auth/rotate HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
            ),
        )
        .unwrap();
        assert!(rot.starts_with("HTTP/1.1 200 OK"), "rotate={rot}");

        // Active LAN SSE socket must hit EOF promptly after token rotation
        let _ = active_lan_sse.set_read_timeout(Some(Duration::from_secs(2)));
        let mut drain_buf = [0u8; 4096];
        let mut eof_seen = false;
        let eof_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < eof_deadline {
            match active_lan_sse.read(&mut drain_buf) {
                Ok(0) => {
                    eof_seen = true;
                    break;
                }
                Ok(_) => continue,
                Err(_) => break,
            }
        }
        assert!(eof_seen, "active LAN SSE stream was NOT closed on token rotation!");

        let mut lan_revoked = String::new();
        let rev_deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < rev_deadline {
            if let Ok(resp) = send_raw_http(
                lan_ip,
                port,
                &format!(
                    "GET /api/health HTTP/1.1\r\nHost: {lan_ip}:{port}\r\nCookie: sensr_auth={cookie_val}\r\nConnection: close\r\n\r\n"
                ),
            ) {
                if !resp.is_empty() {
                    lan_revoked = resp;
                    break;
                }
            }
            thread::sleep(Duration::from_millis(50));
        }
        assert!(
            lan_revoked.starts_with("HTTP/1.1 401 Unauthorized"),
            "old cookie still worked after rotation: {lan_revoked}"
        );
    }

    // 8. Unknown GET /api/* returns 404 JSON (NEVER 200 SPA index.html)
    let unknown_api = send_raw_http(
        "127.0.0.1",
        port,
        &format!("GET /api/does-not-exist HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"),
    )
    .unwrap();
    assert!(
        unknown_api.starts_with("HTTP/1.1 404 Not Found")
            && unknown_api.contains("application/json"),
        "unknown /api/* fell through to SPA: {unknown_api}"
    );

    // 9. POST /api/layout rejects malformed/overlapping/unknown widgets with 400
    let bad_layout = r#"{"pages":[{"id":"p1","items":[{"id":"totally-made-up","col":-5,"row":1,"colSpan":2,"rowSpan":"x"}]}]}"#;
    let bad_layout_resp = send_raw_http(
        "127.0.0.1",
        port,
        &format!(
            "POST /api/layout HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{bad_layout}",
            bad_layout.len()
        ),
    )
    .unwrap();
    assert!(
        bad_layout_resp.starts_with("HTTP/1.1 400 Bad Request"),
        "invalid layout was accepted: {bad_layout_resp}"
    );

    assert!(srv.child.try_wait().unwrap().is_none(), "server died during E2E suite!");
}
