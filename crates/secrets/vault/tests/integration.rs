use reqwest::Client;
use secrecy::{ExposeSecret, SecretString};
use secrets_core::{AdminAuth, EnvelopeCipher, SecretStore};
use secrets_vault::{VaultConfig, VaultSecrets};
use serde_json::json;
use testcontainers::core::{ContainerPort, WaitFor};
use testcontainers::runners::AsyncRunner;
use testcontainers::{GenericImage, ImageExt};

const ROOT_TOKEN: &str = "buh-integration-root-token";

#[tokio::test]
async fn vault_secrets_round_trips_kv_transit_and_userpass_against_live_vault() {
    let container = GenericImage::new("hashicorp/vault", "1.19")
        .with_exposed_port(ContainerPort::Tcp(8200))
        .with_wait_for(WaitFor::message_on_stdout(
            "Development mode should NOT be used in production installations!",
        ))
        .with_env_var("VAULT_DEV_ROOT_TOKEN_ID", ROOT_TOKEN)
        .with_env_var("VAULT_DEV_LISTEN_ADDRESS", "0.0.0.0:8200")
        .start()
        .await
        .expect("start Vault dev container");

    let port = container
        .get_host_port_ipv4(8200)
        .await
        .expect("resolve Vault port");
    let addr = format!("http://127.0.0.1:{port}");
    let http = Client::new();

    // 1. Enable Transit and create encryption key.
    vault_post(
        &http,
        &format!("{addr}/v1/sys/mounts/transit"),
        &json!({ "type": "transit" }),
    )
    .await;
    vault_post(
        &http,
        &format!("{addr}/v1/transit/keys/buh-devices"),
        &json!({}),
    )
    .await;

    // 2. Enable Userpass mount and create admin account.
    vault_post(
        &http,
        &format!("{addr}/v1/sys/auth/buh-userpass"),
        &json!({ "type": "userpass" }),
    )
    .await;
    vault_post(
        &http,
        &format!("{addr}/v1/auth/buh-userpass/users/admin"),
        &json!({ "password": "correct-horse-battery" }),
    )
    .await;

    // 3. Seed runtime secrets into KV v2 (`secret/data/buh/config`).
    vault_post(
        &http,
        &format!("{addr}/v1/secret/data/buh/config"),
        &json!({
            "data": {
                "session_signing_key": "0123456789abcdef0123456789abcdef",
                "hy2_auth_secret": "hy2-live-secret",
                "hy2_traffic_stats_secret": "hy2-stats-secret",
                "xray_public_key": "live-xray-pub",
                "xray_short_id": "aabbccdd",
                "hysteria_obfs_password": "obfs-live-password"
            }
        }),
    )
    .await;

    let vault = VaultSecrets::new(
        VaultConfig::builder()
            .address(addr)
            .static_token(SecretString::from(ROOT_TOKEN.to_owned()))
            .build(),
    )
    .expect("construct VaultSecrets");

    let runtime = vault
        .load_runtime_secrets()
        .await
        .expect("load runtime secrets from Vault KV");
    assert_eq!(runtime.hy2_auth_secret.expose_secret(), "hy2-live-secret");
    assert_eq!(runtime.xray_public_key, "live-xray-pub");
    assert_eq!(runtime.xray_short_id, "aabbccdd");

    let ciphertext = vault
        .encrypt(b"{\"token\":\"super-secret\"}")
        .await
        .expect("transit encrypt");
    assert!(ciphertext.starts_with("vault:v1:"));

    let plaintext = vault.decrypt(&ciphertext).await.expect("transit decrypt");
    assert_eq!(plaintext, b"{\"token\":\"super-secret\"}");

    assert!(
        vault
            .verify_admin("admin", "correct-horse-battery")
            .await
            .expect("valid userpass login")
    );
    assert!(
        !vault
            .verify_admin("admin", "wrong-password")
            .await
            .expect("invalid userpass login")
    );
}

async fn vault_post(http: &Client, url: &str, body: &serde_json::Value) {
    let resp = http
        .post(url)
        .header("X-Vault-Token", ROOT_TOKEN)
        .json(body)
        .send()
        .await
        .expect("vault setup request");

    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    assert!(
        status.is_success(),
        "vault POST {url} failed with {status}: {text}"
    );
}
