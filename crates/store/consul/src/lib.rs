mod client;
mod kv;

use domain::{NodeConfig, NodeOverride, RuleBundle, RuleSetSpec};
use store_core::{
    ManagedNodeStore, Store, StoreError, StoredDevice, Versioned, sort_bundles, sort_devices,
    sort_node_overrides, sort_nodes, sort_rule_sets,
};
use tracing::instrument;

use client::ConsulClient;
pub use client::ConsulConfig;

/// Consul KV [`Store`] implementation with TLS CA pinning and Nomad workload JWT login.
pub struct ConsulStore {
    prefix: String,
    client: ConsulClient,
}

impl ConsulStore {
    pub fn new(config: &ConsulConfig) -> Result<Self, StoreError> {
        let client = ConsulClient::new(config)?;

        Ok(Self {
            prefix: config.prefix.trim_matches('/').to_owned(),
            client,
        })
    }

    fn key(&self, relative: &str) -> String {
        format!("{}/{}", self.prefix, relative.trim_start_matches('/'))
    }
}

impl ManagedNodeStore for ConsulStore {
    #[instrument(skip(self), err)]
    async fn list_managed_nodes(&self) -> Result<Vec<NodeConfig>, StoreError> {
        let prefix = self.key("nodes/manual/");
        let mut nodes: Vec<NodeConfig> = kv::list_prefix_json(&self.client, &prefix).await?;
        sort_nodes(&mut nodes);

        Ok(nodes)
    }

    #[instrument(skip(self), err)]
    async fn get_managed_node(
        &self,
        id: &str,
    ) -> Result<Option<Versioned<NodeConfig>>, StoreError> {
        let key = self.key(&format!("nodes/manual/{id}"));
        kv::read_json(&self.client, &key).await
    }

    #[instrument(skip(self, node), fields(node_id = %node.id), err)]
    async fn save_managed_node(
        &self,
        node: &NodeConfig,
        expected: Option<u64>,
    ) -> Result<(), StoreError> {
        let key = self.key(&format!("nodes/manual/{}", node.id));
        kv::write_json(&self.client, &key, node, expected).await
    }

    #[instrument(skip(self), err)]
    async fn delete_managed_node(&self, id: &str) -> Result<(), StoreError> {
        let key = self.key(&format!("nodes/manual/{id}"));
        kv::delete_key(&self.client, &key).await
    }
}

impl Store for ConsulStore {
    #[instrument(skip(self), err)]
    async fn ping(&self) -> Result<(), StoreError> {
        self.client.ping().await
    }

    #[instrument(skip(self), err)]
    async fn list_node_overrides(&self) -> Result<Vec<NodeOverride>, StoreError> {
        let prefix = self.key("nodes/overrides/");
        let mut overrides: Vec<NodeOverride> = kv::list_prefix_json(&self.client, &prefix).await?;
        sort_node_overrides(&mut overrides);

        Ok(overrides)
    }

    #[instrument(skip(self), err)]
    async fn get_node_override(
        &self,
        node_id: &str,
    ) -> Result<Option<Versioned<NodeOverride>>, StoreError> {
        let key = self.key(&format!("nodes/overrides/{node_id}"));
        kv::read_json(&self.client, &key).await
    }

    #[instrument(skip(self, override_entry), fields(node_id = %override_entry.node_id), err)]
    async fn save_node_override(
        &self,
        override_entry: &NodeOverride,
        expected: Option<u64>,
    ) -> Result<(), StoreError> {
        let key = self.key(&format!("nodes/overrides/{}", override_entry.node_id));
        kv::write_json(&self.client, &key, override_entry, expected).await
    }

    #[instrument(skip(self), err)]
    async fn delete_node_override(&self, node_id: &str) -> Result<(), StoreError> {
        let key = self.key(&format!("nodes/overrides/{node_id}"));
        kv::delete_key(&self.client, &key).await
    }

    #[instrument(skip(self), err)]
    async fn list_rule_sets(&self) -> Result<Vec<RuleSetSpec>, StoreError> {
        let prefix = self.key("rule_sets/");
        let mut sets: Vec<RuleSetSpec> = kv::list_prefix_json(&self.client, &prefix).await?;
        sort_rule_sets(&mut sets);

        Ok(sets)
    }

    #[instrument(skip(self), err)]
    async fn get_rule_set(&self, slug: &str) -> Result<Option<Versioned<RuleSetSpec>>, StoreError> {
        let key = self.key(&format!("rule_sets/{slug}"));
        kv::read_json(&self.client, &key).await
    }

    #[instrument(skip(self, rule_set), fields(slug = %rule_set.slug), err)]
    async fn save_rule_set(
        &self,
        rule_set: &RuleSetSpec,
        expected: Option<u64>,
    ) -> Result<(), StoreError> {
        let key = self.key(&format!("rule_sets/{}", rule_set.slug));
        kv::write_json(&self.client, &key, rule_set, expected).await
    }

    #[instrument(skip(self), err)]
    async fn delete_rule_set(&self, slug: &str) -> Result<(), StoreError> {
        let key = self.key(&format!("rule_sets/{slug}"));
        kv::delete_key(&self.client, &key).await
    }

    #[instrument(skip(self), err)]
    async fn list_bundles(&self) -> Result<Vec<RuleBundle>, StoreError> {
        let prefix = self.key("bundles/");
        let mut bundles: Vec<RuleBundle> = kv::list_prefix_json(&self.client, &prefix).await?;
        sort_bundles(&mut bundles);

        Ok(bundles)
    }

    #[instrument(skip(self), err)]
    async fn get_bundle(&self, slug: &str) -> Result<Option<Versioned<RuleBundle>>, StoreError> {
        let key = self.key(&format!("bundles/{slug}"));
        kv::read_json(&self.client, &key).await
    }

    #[instrument(skip(self, bundle), fields(slug = %bundle.slug), err)]
    async fn save_bundle(
        &self,
        bundle: &RuleBundle,
        expected: Option<u64>,
    ) -> Result<(), StoreError> {
        let key = self.key(&format!("bundles/{}", bundle.slug));
        kv::write_json(&self.client, &key, bundle, expected).await
    }

    #[instrument(skip(self), err)]
    async fn delete_bundle(&self, slug: &str) -> Result<(), StoreError> {
        let key = self.key(&format!("bundles/{slug}"));
        kv::delete_key(&self.client, &key).await
    }

    #[instrument(skip(self), err)]
    async fn list_devices(&self) -> Result<Vec<StoredDevice>, StoreError> {
        let prefix = self.key("devices/");
        let mut devices: Vec<StoredDevice> = kv::list_prefix_json(&self.client, &prefix).await?;
        sort_devices(&mut devices);

        Ok(devices)
    }

    #[instrument(skip(self), err)]
    async fn get_device(&self, id: &str) -> Result<Option<Versioned<StoredDevice>>, StoreError> {
        let key = self.key(&format!("devices/{id}"));
        kv::read_json(&self.client, &key).await
    }

    #[instrument(skip(self, device), fields(device_id = %device.id), err)]
    async fn save_device(
        &self,
        device: &StoredDevice,
        expected: Option<u64>,
    ) -> Result<(), StoreError> {
        let key = self.key(&format!("devices/{}", device.id));
        kv::write_json(&self.client, &key, device, expected).await
    }

    #[instrument(skip(self), err)]
    async fn delete_device(&self, id: &str) -> Result<(), StoreError> {
        let key = self.key(&format!("devices/{id}"));
        kv::delete_key(&self.client, &key).await
    }
}

#[cfg(test)]
mod test {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
    use serde_json::json;
    use store_contract::assert_store_contract;
    use store_core::Store;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::{ConsulConfig, ConsulStore};

    #[derive(Default)]
    struct MockKv {
        rev: u64,
        entries: HashMap<String, (u64, Vec<u8>)>,
    }

    async fn spawn_mock_consul() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(Mutex::new(MockKv::default()));

        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let state = Arc::clone(&state);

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

                    let header_text = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                    let content_len: usize = header_text
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse().ok())
                                .flatten()
                        })
                        .unwrap_or(0);

                    while buf.len() < header_end + content_len {
                        let Ok(n) = stream.read(&mut chunk).await else {
                            return;
                        };

                        if n == 0 {
                            break;
                        }

                        buf.extend_from_slice(&chunk[..n]);
                    }

                    let first_line = header_text.lines().next().unwrap_or("");
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or("GET");
                    let target = parts.next().unwrap_or("/");
                    let (path, query) = target.split_once('?').unwrap_or((target, ""));
                    let body = &buf[header_end..header_end + content_len];

                    let (status, resp_body) = if path == "/v1/acl/login" && method == "POST" {
                        (
                            "200 OK",
                            json!({
                                "AccessorID": "11111111-2222-3333-4444-555555555555",
                                "SecretID": "consul-jwt-secret-token",
                            })
                            .to_string(),
                        )
                    } else if path == "/v1/status/leader" {
                        ("200 OK", "\"127.0.0.1:8300\"".to_owned())
                    } else if let Some(key) = path.strip_prefix("/v1/kv/") {
                        let mut kv = state.lock().unwrap();

                        match method {
                            "GET" if query.contains("recurse=true") => {
                                let items: Vec<_> = kv
                                    .entries
                                    .iter()
                                    .filter(|(k, _)| k.starts_with(key))
                                    .map(|(k, (rev, val))| {
                                        json!({
                                            "Key": k,
                                            "Value": BASE64.encode(val),
                                            "ModifyIndex": rev,
                                        })
                                    })
                                    .collect();

                                if items.is_empty() {
                                    ("404 Not Found", String::new())
                                } else {
                                    ("200 OK", serde_json::to_string(&items).unwrap())
                                }
                            }
                            "GET" => match kv.entries.get(key) {
                                Some((rev, val)) => (
                                    "200 OK",
                                    serde_json::to_string(&[json!({
                                        "Key": key,
                                        "Value": BASE64.encode(val),
                                        "ModifyIndex": rev,
                                    })])
                                    .unwrap(),
                                ),
                                None => ("404 Not Found", String::new()),
                            },
                            "PUT" => {
                                let cas = query
                                    .split('&')
                                    .find_map(|p| p.strip_prefix("cas="))
                                    .and_then(|v| v.parse::<u64>().ok());
                                let current = kv.entries.get(key).map_or(0, |(rev, _)| *rev);

                                if cas.is_some_and(|expected| expected != current) {
                                    ("200 OK", "false".to_owned())
                                } else {
                                    kv.rev += 1;
                                    let rev = kv.rev;
                                    kv.entries.insert(key.to_owned(), (rev, body.to_vec()));
                                    ("200 OK", "true".to_owned())
                                }
                            }
                            "DELETE" => {
                                kv.entries.remove(key);
                                ("200 OK", "true".to_owned())
                            }
                            _ => ("405 Method Not Allowed", String::new()),
                        }
                    } else {
                        ("404 Not Found", String::new())
                    };

                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                        resp_body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });

        format!("http://{addr}")
    }

    #[tokio::test]
    async fn consul_store_authenticates_with_jwt_and_decodes_secret_id() {
        let addr = spawn_mock_consul().await;
        let jwt_path =
            std::env::temp_dir().join(format!("buh-consul-jwt-test-{}.jwt", std::process::id()));
        std::fs::write(&jwt_path, "eyJhbGciOiJSUzI1NiJ9.payload.sig\n").unwrap();

        let store = ConsulStore::new(
            &ConsulConfig::builder()
                .address(addr)
                .prefix("buh-jwt-unit")
                .auth_method("nomad-workloads")
                .jwt_file(jwt_path.clone())
                .build(),
        )
        .expect("construct ConsulStore");

        let result = store.ping().await;
        let _ = std::fs::remove_file(&jwt_path);
        result.expect("ping after JWT login");
    }

    #[tokio::test]
    async fn consul_store_satisfies_contract_against_http_kv_api() {
        let addr = spawn_mock_consul().await;
        let store = ConsulStore::new(
            &ConsulConfig::builder()
                .address(addr)
                .prefix("buh-unit")
                .build(),
        )
        .expect("construct ConsulStore");

        assert_store_contract(&store).await;
    }
}
