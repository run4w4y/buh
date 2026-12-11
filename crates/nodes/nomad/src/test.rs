use std::collections::HashMap;
use std::env;
use std::fs;
use std::process;
use std::sync::Arc;

use domain::NodeHealth;
use nodes_core::NodeSource;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Mutex;

use crate::{NomadConfig, NomadNodeSource};

struct MockNomad {
    addr: String,
    expected_token: Arc<Mutex<Option<String>>>,
    routes: Arc<HashMap<String, (u16, Value)>>,
}

impl MockNomad {
    async fn start(expected_token: Option<&str>, routes: HashMap<String, (u16, Value)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock nomad");
        let port = listener.local_addr().unwrap().port();
        let expected_token = Arc::new(Mutex::new(expected_token.map(str::to_owned)));
        let routes = Arc::new(routes);

        let token_ref = Arc::clone(&expected_token);
        let routes_ref = Arc::clone(&routes);

        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let token_ref = Arc::clone(&token_ref);
                let routes_ref = Arc::clone(&routes_ref);

                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let path = first_line.split_whitespace().nth(1).unwrap_or("/");

                    let supplied_token = req.lines().find_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        k.eq_ignore_ascii_case("x-nomad-token")
                            .then(|| v.trim().to_owned())
                    });

                    let expected = token_ref.lock().await.clone();
                    let (status, body) = if expected.is_some() && supplied_token != expected {
                        (403, json!({ "error": "Permission denied" }))
                    } else if let Some((code, val)) = routes_ref.get(path) {
                        (*code, val.clone())
                    } else {
                        (404, json!({ "error": "not found" }))
                    };

                    let payload = serde_json::to_vec(&body).unwrap();
                    let status_text = match status {
                        200 => "OK",
                        403 => "Forbidden",
                        404 => "Not Found",
                        _ => "Error",
                    };
                    let header = format!(
                        "HTTP/1.1 {status} {status_text}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload.len()
                    );
                    let _ = socket.write_all(header.as_bytes()).await;
                    let _ = socket.write_all(&payload).await;
                });
            }
        });

        Self {
            addr: format!("http://127.0.0.1:{port}"),
            expected_token,
            routes,
        }
    }
}

#[tokio::test]
async fn discovers_dual_and_single_protocol_nodes_with_connect_proxy_endpoints() {
    let mut routes = HashMap::new();

    routes.insert(
        "/v1/job/xray?namespace=default".to_owned(),
        (
            200,
            json!({
                "Meta": {
                    "buh_sni": "www.example.com",
                    "buh_port": "443",
                    "buh_fingerprint": "chrome",
                    "buh_inbound_tag": "vless-reality",
                    "buh_connect_service": "xray-api"
                }
            }),
        ),
    );

    routes.insert(
        "/v1/job/xray/allocations?namespace=default&task_states=true".to_owned(),
        (
            200,
            json!([
                {
                    "ID": "alloc-xray-1",
                    "NodeID": "node-uuid-1",
                    "ClientStatus": "running",
                    "DesiredStatus": "run",
                    "ModifyIndex": 10,
                    "DeploymentStatus": { "Healthy": true },
                    "AllocatedResources": null
                },
                {
                    "ID": "alloc-xray-2",
                    "NodeID": "node-uuid-2",
                    "ClientStatus": "running",
                    "DesiredStatus": "run",
                    "ModifyIndex": 12,
                    "DeploymentStatus": { "Healthy": true },
                    "AllocatedResources": {
                        "Shared": {
                            "Ports": [
                                { "Label": "vless", "Value": 443, "HostIP": "203.0.113.20" },
                                { "Label": "connect-proxy-xray-api", "Value": 24102, "HostIP": "10.0.0.20" }
                            ]
                        }
                    }
                },
                {
                    "ID": "alloc-xray-dead",
                    "NodeID": "node-uuid-ignored",
                    "ClientStatus": "complete",
                    "DesiredStatus": "stop",
                    "ModifyIndex": 5
                }
            ]),
        ),
    );

    routes.insert(
        "/v1/allocation/alloc-xray-1".to_owned(),
        (
            200,
            json!({
                "ID": "alloc-xray-1",
                "AllocatedResources": {
                    "Shared": {
                        "Ports": [
                            { "Label": "vless", "Value": 443, "HostIP": "203.0.113.10" },
                            { "Label": "connect-proxy-xray-api", "Value": 24101, "HostIP": "10.0.0.10" }
                        ]
                    }
                }
            }),
        ),
    );

    routes.insert(
        "/v1/job/hysteria?namespace=default".to_owned(),
        (
            200,
            json!({
                "Meta": {
                    "buh_sni": "sync.example.com",
                    "buh_port": "443",
                    "buh_connect_service": "hysteria-api"
                }
            }),
        ),
    );

    routes.insert(
        "/v1/job/hysteria/allocations?namespace=default&task_states=true".to_owned(),
        (
            200,
            json!([
                {
                    "ID": "alloc-hy2-1",
                    "NodeID": "node-uuid-1",
                    "ClientStatus": "running",
                    "DesiredStatus": "run",
                    "ModifyIndex": 11,
                    "DeploymentStatus": { "Healthy": true },
                    "AllocatedResources": {
                        "Shared": {
                            "Ports": [
                                { "Label": "hysteria", "Value": 443, "HostIP": "203.0.113.10" },
                                { "Label": "connect-proxy-hysteria-api", "Value": 25101, "HostIP": "10.0.0.10" }
                            ]
                        }
                    }
                },
                {
                    "ID": "alloc-hy2-3",
                    "NodeID": "node-uuid-3",
                    "ClientStatus": "running",
                    "DesiredStatus": "run",
                    "ModifyIndex": 15,
                    "DeploymentStatus": { "Healthy": true },
                    "AllocatedResources": {
                        "Shared": {
                            "Ports": [
                                { "Label": "hysteria", "Value": 443, "HostIP": "203.0.113.30" },
                                { "Label": "connect-proxy-hysteria-api", "Value": 25103, "HostIP": "10.0.0.30" }
                            ]
                        }
                    }
                }
            ]),
        ),
    );

    routes.insert(
        "/v1/node/node-uuid-1".to_owned(),
        (
            200,
            json!({
                "ID": "node-uuid-1",
                "Name": "host1",
                "Datacenter": "dc1",
                "NodePool": "default",
                "Status": "ready",
                "Drain": false,
                "SchedulingEligibility": "eligible",
                "Attributes": { "unique.network.ip-address": "203.0.113.10" },
                "Meta": { "vpn_code": "us", "vpn_label": "US East" }
            }),
        ),
    );

    routes.insert(
        "/v1/node/node-uuid-2".to_owned(),
        (
            200,
            json!({
                "ID": "node-uuid-2",
                "Name": "de-edge-1",
                "Datacenter": "eu-central",
                "Status": "ready",
                "Drain": true,
                "SchedulingEligibility": "ineligible",
                "Attributes": { "unique.network.ip-address": "203.0.113.20" }
            }),
        ),
    );

    routes.insert(
        "/v1/node/node-uuid-3".to_owned(),
        (
            200,
            json!({
                "ID": "node-uuid-3",
                "Name": "nl-edge-1",
                "Datacenter": "eu-west",
                "Status": "ready",
                "Drain": false,
                "SchedulingEligibility": "eligible",
                "Attributes": { "unique.network.ip-address": "203.0.113.30" },
                "Meta": { "vpn_hysteria_sni": "nl.sync.example.com" }
            }),
        ),
    );

    let mock = MockNomad::start(Some("secret-tok"), routes).await;
    let source = NomadNodeSource::new(
        NomadConfig::builder()
            .address(mock.addr.clone())
            .static_token(secrecy::SecretString::from("secret-tok".to_owned()))
            .build(),
    )
    .expect("build source");

    let nodes = source.discover().await.expect("discover nodes");
    assert_eq!(nodes.len(), 3);

    // Sorted by canonical id: de-edge-1, host1, nl-edge-1
    let de = &nodes[0];
    assert_eq!(de.config.id, "de-edge-1");
    assert_eq!(de.health, NodeHealth::Draining);
    assert!(de.config.xray.is_some());
    assert!(de.config.hysteria.is_none());
    assert_eq!(
        de.config.xray.as_ref().unwrap().api_addr.as_deref(),
        Some("http://10.0.0.20:24102")
    );

    let host1 = &nodes[1];
    assert_eq!(host1.config.id, "host1");
    assert_eq!(host1.config.code, "us");
    assert_eq!(host1.config.label, "US East");
    assert_eq!(host1.config.address, "203.0.113.10");
    assert_eq!(host1.health, NodeHealth::Online);
    assert_eq!(
        host1.config.xray.as_ref().unwrap().api_addr.as_deref(),
        Some("http://10.0.0.10:24101")
    );
    assert_eq!(
        host1.config.hysteria.as_ref().unwrap().api_addr.as_deref(),
        Some("http://10.0.0.10:25101")
    );

    let nl = &nodes[2];
    assert_eq!(nl.config.id, "nl-edge-1");
    assert!(nl.config.xray.is_none());
    assert_eq!(
        nl.config.hysteria.as_ref().unwrap().sni,
        "nl.sync.example.com"
    );

    let _ = (&mock.expected_token, &mock.routes);
}

#[tokio::test]
async fn refreshes_token_file_on_403_and_handles_missing_jobs() {
    let dir = env::temp_dir().join(format!("buh-nomad-test-{}", process::id()));
    let _ = fs::create_dir_all(&dir);
    let token_path = dir.join("nomad_token");
    fs::write(&token_path, "stale-token\n").unwrap();

    let mock = MockNomad::start(Some("fresh-token"), HashMap::new()).await;
    let source = NomadNodeSource::new(
        NomadConfig::builder()
            .address(mock.addr.clone())
            .token_file(token_path.clone())
            .build(),
    )
    .expect("build source");

    // Stale token rejected.
    let err = source.discover().await.unwrap_err();
    assert!(matches!(err, nodes_core::NodeSourceError::Auth(_)));

    // Rotate token file; next call reloads on 403 and succeeds (empty jobs -> 0 nodes).
    fs::write(&token_path, "fresh-token\n").unwrap();
    let nodes = source.discover().await.expect("discover after rotation");
    assert!(nodes.is_empty());

    let _ = fs::remove_dir_all(&dir);
}
