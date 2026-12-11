use std::sync::{Arc, Mutex};

use edge_core::{ActiveDevice, EdgeControl};
use secrecy::SecretString;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::HysteriaClient;

struct RecordedRequest {
    method_path: String,
    authorization: Option<String>,
    body: String,
}

async fn spawn_mock_server(
    responses: Vec<(&'static str, &'static str)>,
) -> (String, Arc<Mutex<Vec<RecordedRequest>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let recorded_task = Arc::clone(&recorded);

    tokio::spawn(async move {
        for (status_line, resp_body) in responses {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };

            let mut buf = vec![0u8; 8192];
            let mut total = 0usize;

            loop {
                let n = stream.read(&mut buf[total..]).await.unwrap_or(0);
                if n == 0 {
                    break;
                }
                total += n;

                let raw = String::from_utf8_lossy(&buf[..total]);
                if let Some(head_end) = raw.find("\r\n\r\n") {
                    let head = &raw[..head_end];
                    let content_len = head
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);

                    if total >= head_end + 4 + content_len {
                        break;
                    }
                }
            }

            let raw = String::from_utf8_lossy(&buf[..total]).into_owned();
            let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
            let mut lines = head.lines();
            let method_path = lines
                .next()
                .map(|line| {
                    line.split_whitespace()
                        .take(2)
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            let authorization = lines.find_map(|line| {
                let (k, v) = line.split_once(':')?;
                k.eq_ignore_ascii_case("authorization")
                    .then(|| v.trim().to_owned())
            });

            recorded_task.lock().expect("lock").push(RecordedRequest {
                method_path,
                authorization,
                body: body.to_owned(),
            });

            let reply = format!(
                "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                resp_body.len()
            );
            let _ = stream.write_all(reply.as_bytes()).await;
        }
    });

    (format!("http://{addr}"), recorded)
}

#[tokio::test]
async fn reconcile_kicks_only_unauthorized_online_clients() {
    let (base_url, recorded) = spawn_mock_server(vec![
        ("200 OK", r#"{"laptop":1,"revoked-phone":2,"idle":0}"#),
        ("200 OK", ""),
    ])
    .await;

    let client = HysteriaClient::builder()
        .api_addr(base_url)
        .secret(SecretString::from("top-secret-token".to_owned()))
        .build()
        .expect("build client");

    let desired = vec![
        ActiveDevice::builder()
            .name("laptop")
            .xray_uuid("11111111-2222-3333-4444-555555555555")
            .build(),
    ];

    let report = client.reconcile(&desired).await.expect("reconcile");
    assert_eq!(report.active_users, 1);
    assert_eq!(report.detail.as_deref(), Some("1 online, kicked 1"));

    let requests = recorded.lock().expect("lock");
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].method_path, "GET /online");
    assert_eq!(
        requests[0].authorization.as_deref(),
        Some("top-secret-token")
    );
    assert_eq!(requests[1].method_path, "POST /kick");
    assert_eq!(
        requests[1].authorization.as_deref(),
        Some("top-secret-token")
    );
    let kicked: Vec<String> = serde_json::from_str(&requests[1].body).expect("parse kick json");
    assert_eq!(kicked, vec!["revoked-phone"]);
}
