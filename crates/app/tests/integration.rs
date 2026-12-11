#![cfg(feature = "server")]

use std::fs;
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use reqwest::Client;
use serde_json::json;

struct RunningServer {
    child: Child,
    public_base: String,
    internal_base: String,
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind ephemeral port")
        .local_addr()
        .expect("local addr")
        .port()
}

async fn spawn_memory_server() -> RunningServer {
    let public_port = free_port();
    let internal_port = free_port();
    let public_base = format!("http://127.0.0.1:{public_port}");
    let internal_base = format!("http://127.0.0.1:{internal_port}");

    let bin = PathBuf::from(env!("CARGO_BIN_EXE_buh"));
    if let Some(dir) = bin.parent() {
        let _ = fs::create_dir_all(dir.join("public"));
    }

    let child = Command::new(&bin)
        .env("IP", "127.0.0.1")
        .env("PORT", public_port.to_string())
        .env("BUH_BACKEND", "memory")
        .env("BUH_COOKIE_SECURE", "false")
        .env("BUH_PUBLIC_BASE_URL", &public_base)
        .env("BUH_INTERNAL_BIND", format!("127.0.0.1:{internal_port}"))
        .env("OTEL_SDK_DISABLED", "true")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn buh server binary");

    let server = RunningServer {
        child,
        public_base,
        internal_base,
    };

    let client = Client::new();
    let mut ready = false;

    for _ in 0..50 {
        if let Ok(resp) = client
            .get(format!("{}/ready", server.public_base))
            .send()
            .await
            && resp.status().is_success()
        {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    assert!(ready, "buh server did not become ready on /ready");

    server
}

#[tokio::test]
async fn server_exposes_health_console_and_gates_subscriptions_and_hy2_auth() {
    let server = spawn_memory_server().await;
    let client = Client::new();

    // Public health & readiness
    let health = client
        .get(format!("{}/health", server.public_base))
        .send()
        .await
        .expect("GET /health");
    assert_eq!(health.status(), 200);

    let ready = client
        .get(format!("{}/ready", server.public_base))
        .send()
        .await
        .expect("GET /ready");
    assert_eq!(ready.status(), 200);

    // Root returns 404 by design; /console serves HTML
    let root = client
        .get(format!("{}/", server.public_base))
        .send()
        .await
        .expect("GET /");
    assert_eq!(root.status(), 404);

    let console = client
        .get(format!("{}/console", server.public_base))
        .send()
        .await
        .expect("GET /console");
    assert_eq!(console.status(), 200);
    let html = console.text().await.expect("console html");
    assert!(
        html.contains("buh-theme"),
        "expected theme init script in SSR HTML"
    );

    // Unknown subscription token returns 404 for both browsers and Clash clients
    let browser_sub = client
        .get(format!("{}/p/nonexistent", server.public_base))
        .header("User-Agent", "Mozilla/5.0")
        .send()
        .await
        .expect("GET /p/nonexistent");
    assert_eq!(browser_sub.status(), 404);

    let clash_sub = client
        .get(format!("{}/p/nonexistent", server.public_base))
        .header("User-Agent", "clash-verge/v2.0")
        .send()
        .await
        .expect("GET /p/nonexistent clash");
    assert_eq!(clash_sub.status(), 404);

    // Internal Hysteria 2 HTTP auth callback rejects wrong secret with 403 and rejects unknown credentials
    let bad_secret = client
        .post(format!(
            "{}/internal/hy2/auth/wrong-secret",
            server.internal_base
        ))
        .json(&json!({ "addr": "1.2.3.4:1234", "auth": "laptop:bad", "tx": 0 }))
        .send()
        .await
        .expect("POST bad hy2 secret");
    assert_eq!(bad_secret.status(), 403);

    let unknown_cred = client
        .post(format!(
            "{}/internal/hy2/auth/dev-hy2-secret",
            server.internal_base
        ))
        .json(&json!({ "addr": "1.2.3.4:1234", "auth": "laptop:wrong", "tx": 0 }))
        .send()
        .await
        .expect("POST unknown hy2 cred");
    assert_eq!(unknown_cred.status(), 403);
    let body: serde_json::Value = unknown_cred.json().await.expect("hy2 json");
    assert_eq!(body["ok"], false);
}
