use std::fs;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use secrets_core::{AdminAuth, EnvelopeCipher};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::{VaultConfig, VaultSecrets};

async fn spawn_mock_vault(
    handler: impl Fn(String, String, String, String) -> (u16, String) + Send + Sync + 'static,
) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handler = Arc::new(handler);

    let handle = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let handler = Arc::clone(&handler);

            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];

                let header_end = loop {
                    let Ok(n) = stream.read(&mut chunk).await else {
                        return;
                    };

                    if n == 0 {
                        return;
                    }

                    buf.extend_from_slice(&chunk[..n]);

                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break pos + 4;
                    }
                };

                let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                let mut lines = head.lines();
                let request_line = lines.next().unwrap_or_default();
                let mut parts = request_line.split_whitespace();
                let method = parts.next().unwrap_or_default().to_owned();
                let path = parts.next().unwrap_or_default().to_owned();

                let mut token = String::new();
                let mut content_len = 0usize;

                for line in lines {
                    if let Some((k, v)) = line.split_once(':') {
                        if k.eq_ignore_ascii_case("x-vault-token") {
                            token = v.trim().to_owned();
                        } else if k.eq_ignore_ascii_case("content-length") {
                            content_len = v.trim().parse().unwrap_or(0);
                        }
                    }
                }

                while buf.len() < header_end + content_len {
                    let Ok(n) = stream.read(&mut chunk).await else {
                        break;
                    };

                    if n == 0 {
                        break;
                    }

                    buf.extend_from_slice(&chunk[..n]);
                }

                let body = String::from_utf8_lossy(&buf[header_end..]).into_owned();
                let (status, resp_body) = handler(method, path, token, body);
                let reason = match status {
                    200 => "OK",
                    204 => "No Content",
                    400 => "Bad Request",
                    403 => "Forbidden",
                    _ => "Error",
                };

                let response = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    });

    (format!("http://{addr}"), handle)
}

#[tokio::test]
async fn transit_reloads_token_file_on_403_and_round_trips_envelope() {
    let dir = tempfile::tempdir().unwrap();
    let token_path = dir.path().join("vault_token");
    fs::write(&token_path, "expired-token").unwrap();

    let token_path_for_server = token_path.clone();

    let (addr, server) = spawn_mock_vault(move |_method, path, token, body| {
        if token == "expired-token" {
            fs::write(&token_path_for_server, "fresh-token").unwrap();
            return (403, r#"{"errors":["permission denied"]}"#.to_owned());
        }

        assert_eq!(token, "fresh-token");

        if path == "/v1/transit/encrypt/buh-devices" {
            let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
            let pt = parsed["plaintext"].as_str().unwrap();
            return (
                200,
                format!(
                    r#"{{"request_id":"req-1","lease_id":"","renewable":false,"lease_duration":0,"data":{{"ciphertext":"vault:v1:{pt}"}}}}"#
                ),
            );
        }

        if path == "/v1/transit/decrypt/buh-devices" {
            let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
            let ct = parsed["ciphertext"].as_str().unwrap();
            let pt = ct.strip_prefix("vault:v1:").unwrap();
            return (
                200,
                format!(
                    r#"{{"request_id":"req-2","lease_id":"","renewable":false,"lease_duration":0,"data":{{"plaintext":"{pt}"}}}}"#
                ),
            );
        }

        (404, r#"{"errors":["not found"]}"#.to_owned())
    })
    .await;

    let vault = VaultSecrets::new(
        VaultConfig::builder()
            .address(addr)
            .token_file(token_path)
            .build(),
    )
    .unwrap();

    let ciphertext = vault.encrypt(b"top-secret").await.expect("encrypt");
    assert_eq!(
        ciphertext,
        format!("vault:v1:{}", BASE64.encode(b"top-secret"))
    );

    let plaintext = vault.decrypt(&ciphertext).await.expect("decrypt");
    assert_eq!(plaintext, b"top-secret");

    server.abort();
}

#[tokio::test]
async fn userpass_verifies_credentials_and_revokes_ephemeral_token() {
    let revokes = Arc::new(AtomicUsize::new(0));
    let revokes_server = Arc::clone(&revokes);

    let (addr, server) = spawn_mock_vault(move |_method, path, token, body| {
        if path == "/v1/auth/buh-userpass/login/admin" {
            let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();

            if parsed["password"].as_str() == Some("correct-pass") {
                return (
                    200,
                    r#"{"request_id":"req-3","lease_id":"","renewable":false,"lease_duration":0,"auth":{"client_token":"ephemeral-tok","accessor":"acc","policies":["default"],"token_policies":["default"],"metadata":null,"lease_duration":60,"renewable":false,"entity_id":"ent-1","token_type":"service","orphan":true}}"#
                        .to_owned(),
                );
            }

            return (400, r#"{"errors":["invalid username or password"]}"#.to_owned());
        }

        if path == "/v1/auth/token/revoke-self" && token == "ephemeral-tok" {
            revokes_server.fetch_add(1, Ordering::SeqCst);
            return (204, String::new());
        }

        (404, r#"{"errors":["not found"]}"#.to_owned())
    })
    .await;

    let vault = VaultSecrets::new(VaultConfig::builder().address(addr).build()).unwrap();

    assert!(vault.verify_admin("admin", "correct-pass").await.unwrap());
    assert_eq!(revokes.load(Ordering::SeqCst), 1);

    assert!(!vault.verify_admin("admin", "wrong-pass").await.unwrap());
    assert!(!vault.verify_admin("", "correct-pass").await.unwrap());

    server.abort();
}
