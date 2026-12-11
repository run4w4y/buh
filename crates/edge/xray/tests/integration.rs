use std::slice;
use std::time::Duration;

use edge_core::{ActiveDevice, EdgeControl};
use edge_xray::XrayClient;
use testcontainers::core::{ContainerPort, WaitFor};
use testcontainers::runners::AsyncRunner;
use testcontainers::{GenericImage, ImageExt};
use uuid::Uuid;

const XRAY_CONFIG: &str = r#"{
  "log": { "loglevel": "warning" },
  "api": {
    "tag": "api",
    "listen": "0.0.0.0:10085",
    "services": ["HandlerService"]
  },
  "inbounds": [
    {
      "tag": "vless-reality",
      "listen": "0.0.0.0",
      "port": 1443,
      "protocol": "vless",
      "settings": {
        "clients": [],
        "decryption": "none"
      }
    }
  ],
  "outbounds": [
    { "tag": "direct", "protocol": "freedom" }
  ]
}"#;

#[tokio::test]
async fn xray_client_reconciles_and_revokes_users_against_live_xray_core() {
    let container = GenericImage::new("ghcr.io/xtls/xray-core", "26.11.9")
        .with_exposed_port(ContainerPort::Tcp(10085))
        .with_wait_for(WaitFor::seconds(2))
        .with_copy_to("/etc/xray/config.json", XRAY_CONFIG.as_bytes().to_vec())
        .with_cmd(["run", "-c", "/etc/xray/config.json"])
        .start()
        .await
        .expect("start xray-core container");

    let port = container
        .get_host_port_ipv4(10085)
        .await
        .expect("resolve xray gRPC port");

    let client = XrayClient::builder()
        .api_addr(format!("http://127.0.0.1:{port}"))
        .inbound_tag("vless-reality")
        .build();

    let dev1 = ActiveDevice {
        name: "laptop".to_owned(),
        xray_uuid: Uuid::new_v4().to_string(),
    };
    let dev2 = ActiveDevice {
        name: "phone".to_owned(),
        xray_uuid: Uuid::new_v4().to_string(),
    };

    // Wait for gRPC listener to accept connections.
    let mut initial = None;
    for _ in 0..25 {
        if let Ok(report) = client.reconcile(&[dev1.clone(), dev2.clone()]).await {
            initial = Some(report);
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    let first = initial.expect("initial Xray reconcile succeeded");
    assert_eq!(first.active_users, 2);

    // Idempotent second reconcile makes no changes.
    let second = client
        .reconcile(&[dev1.clone(), dev2.clone()])
        .await
        .expect("idempotent reconcile");
    assert_eq!(second.active_users, 2);
    assert_eq!(second.detail.as_deref(), Some("2 synced"));

    // Removing dev1 from desired list removes it from Xray inbound.
    let third = client
        .reconcile(slice::from_ref(&dev2))
        .await
        .expect("remove reconcile");
    assert_eq!(third.active_users, 1);
    assert_eq!(third.detail.as_deref(), Some("1 synced"));

    // Direct revoke removes dev2 immediately.
    client.revoke(&["phone"]).await.expect("direct revoke");
    let final_report = client.reconcile(&[]).await.expect("final empty reconcile");
    assert_eq!(final_report.active_users, 0);
}
