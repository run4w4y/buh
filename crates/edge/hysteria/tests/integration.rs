use std::slice;
use std::time::Duration;

use edge_core::{ActiveDevice, EdgeControl, EdgeError};
use edge_hysteria::HysteriaClient;
use secrecy::SecretString;
use testcontainers::core::{ContainerPort, WaitFor};
use testcontainers::runners::AsyncRunner;
use testcontainers::{GenericImage, ImageExt};

const TEST_CERT_PEM: &str = "\
-----BEGIN CERTIFICATE-----
MIIBlDCCATugAwIBAgIUazto8V3bb8ZHBFCFVgc+quz33wowCgYIKoZIzj0EAwIw
IDEeMBwGA1UEAwwVaHlzdGVyaWEtdGVzdC5pbnZhbGlkMB4XDTI2MTIwNjIzMjQ1
NVoXDTM2MTIwMzIzMjQ1NVowIDEeMBwGA1UEAwwVaHlzdGVyaWEtdGVzdC5pbnZh
bGlkMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEnbKv2yvMH6/SYtQ86AoFQxIe
BG7ZvUVr34NLnCUYbYaWmtFfhi41Zx64n1QvNnnHS73RTdHWVGR+G67TRqoL6qNT
MFEwHQYDVR0OBBYEFBA/+wV/WHLkf1QEYtrPVwULiLc/MB8GA1UdIwQYMBaAFBA/
+wV/WHLkf1QEYtrPVwULiLc/MA8GA1UdEwEB/wQFMAMBAf8wCgYIKoZIzj0EAwID
RwAwRAIgZfxeug0Xm9sRKZh/vGVNgBazq0yabS45bhSfTrVw8VcCIDhUSENXBsw/
hCmGXCEBotl4T7boN4CEhLnPnQycJwI2
-----END CERTIFICATE-----
";

const TEST_KEY_PEM: &str = "\
-----BEGIN PRIVATE KEY-----
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgnS/5H6cHw2tJwgHO
e+F4w53GedU63RYmQy7R5KCAiGehRANCAASdsq/bK8wfr9Ji1DzoCgVDEh4Ebtm9
RWvfg0ucJRhthpaa0V+GLjVnHrifVC82ecdLvdFN0dZUZH4brtNGqgvq
-----END PRIVATE KEY-----
";

const HYSTERIA_CONFIG: &str = r#"
listen: :1443
tls:
  cert: /tmp/cert.pem
  key: /tmp/key.pem
auth:
  type: password
  password: test-password
trafficStats:
  listen: 0.0.0.0:9999
  secret: test-stats-secret
"#;

#[tokio::test]
async fn hysteria_client_reconciles_and_kicks_against_live_hysteria_server() {
    let container = GenericImage::new("tobyxdd/hysteria", "v2.12.2")
        .with_exposed_port(ContainerPort::Tcp(9999))
        .with_wait_for(WaitFor::seconds(2))
        .with_copy_to("/tmp/cert.pem", TEST_CERT_PEM.as_bytes().to_vec())
        .with_copy_to("/tmp/key.pem", TEST_KEY_PEM.as_bytes().to_vec())
        .with_copy_to("/tmp/hysteria.yaml", HYSTERIA_CONFIG.as_bytes().to_vec())
        .with_cmd(["server", "-c", "/tmp/hysteria.yaml"])
        .start()
        .await
        .expect("start Hysteria 2 container");

    let port = container
        .get_host_port_ipv4(9999)
        .await
        .expect("resolve Hysteria trafficStats port");
    let addr = format!("http://127.0.0.1:{port}");

    let client = HysteriaClient::builder()
        .api_addr(addr.clone())
        .secret(SecretString::from("test-stats-secret".to_owned()))
        .build()
        .expect("construct HysteriaClient");

    let dev = ActiveDevice {
        name: "laptop".to_owned(),
        xray_uuid: "00000000-0000-0000-0000-000000000001".to_owned(),
    };

    let mut report = None;
    for _ in 0..25 {
        if let Ok(res) = client.reconcile(slice::from_ref(&dev)).await {
            report = Some(res);
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    let ok = report.expect("Hysteria trafficStats reconcile succeeded");
    assert_eq!(ok.active_users, 0);

    client
        .revoke(&["laptop"])
        .await
        .expect("Hysteria /kick accepted authorized request");

    let bad_client = HysteriaClient::builder()
        .api_addr(addr)
        .secret(SecretString::from("wrong-secret".to_owned()))
        .build()
        .expect("construct bad HysteriaClient");

    let err = bad_client
        .reconcile(&[])
        .await
        .expect_err("wrong secret must fail");
    assert!(matches!(err, EdgeError::Api(_)), "unexpected error: {err}");
}
