#[cfg(test)]
mod test;

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use bon::Builder;
use domain::{HysteriaEndpoint, NodeConfig, NodeHealth, XrayEndpoint};
use futures::future::try_join_all;
use moka::future::Cache;
use nodes_core::{DiscoveredNode, NodeSource, NodeSourceError};
use reqwest::{Certificate, Client, StatusCode};
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;
use tracing::{instrument, warn};

const TOKEN_REFRESH_INTERVAL: Duration = Duration::from_secs(10 * 60);

/// Connection and discovery settings for [`NomadNodeSource`].
#[derive(Debug, Clone, Builder)]
pub struct NomadConfig {
    #[builder(into, default = "https://nomad-servers.service.consul:4646".to_owned())]
    pub address: String,
    #[builder(into, default = "default".to_owned())]
    pub namespace: String,
    pub token_file: Option<PathBuf>,
    pub static_token: Option<SecretString>,
    pub ca_file: Option<PathBuf>,
    #[builder(into, default = "xray".to_owned())]
    pub xray_job: String,
    #[builder(into, default = "hysteria".to_owned())]
    pub hysteria_job: String,
    #[builder(into)]
    pub default_xray_sni: Option<String>,
    #[builder(into)]
    pub default_hysteria_sni: Option<String>,
    #[builder(into, default = "chrome".to_owned())]
    pub default_xray_fingerprint: String,
    #[builder(into, default = "vless-reality".to_owned())]
    pub default_xray_inbound_tag: String,
}

/// Nomad HTTP API [`NodeSource`] discovering client nodes that run Xray and/or Hysteria 2.
pub struct NomadNodeSource {
    config: NomadConfig,
    base_url: String,
    http: Client,
    cached_token: Cache<(), SecretString>,
}

impl NomadNodeSource {
    pub fn new(config: NomadConfig) -> Result<Self, NodeSourceError> {
        let base_url = config.address.trim().trim_end_matches('/').to_owned();

        if !base_url.starts_with("http://") && !base_url.starts_with("https://") {
            return Err(NodeSourceError::Config(format!(
                "invalid Nomad address `{}`",
                config.address
            )));
        }

        let mut builder = Client::builder()
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(10));

        if let Some(ca_path) = &config.ca_file {
            let pem = fs::read(ca_path).map_err(|err| {
                NodeSourceError::Config(format!("read CA file {}: {err}", ca_path.display()))
            })?;
            let cert = Certificate::from_pem(&pem)
                .map_err(|err| NodeSourceError::Config(format!("parse CA PEM: {err}")))?;
            builder = builder.add_root_certificate(cert);
        }

        let http = builder
            .build()
            .map_err(|err| NodeSourceError::Transport(err.to_string()))?;
        let cached_token = Cache::builder()
            .max_capacity(1)
            .time_to_live(TOKEN_REFRESH_INTERVAL)
            .build();

        Ok(Self {
            config,
            base_url,
            http,
            cached_token,
        })
    }

    async fn read_token(
        &self,
        force_refresh: bool,
    ) -> Result<Option<SecretString>, NodeSourceError> {
        if let Some(token) = &self.config.static_token {
            return Ok(Some(token.clone()));
        }

        let Some(path) = &self.config.token_file else {
            return Ok(None);
        };

        if force_refresh {
            self.cached_token.invalidate(&()).await;
        }

        let secret = self
            .cached_token
            .try_get_with((), async {
                let raw = tokio::fs::read_to_string(path).await.map_err(|err| {
                    NodeSourceError::Auth(format!(
                        "read Nomad workload token {}: {err}",
                        path.display()
                    ))
                })?;
                let trimmed = raw.trim();

                if trimmed.is_empty() {
                    return Err(NodeSourceError::Auth(format!(
                        "Nomad workload token {} is empty",
                        path.display()
                    )));
                }

                Ok(SecretString::from(trimmed.to_owned()))
            })
            .await
            .map_err(|err: Arc<NodeSourceError>| {
                Arc::try_unwrap(err)
                    .unwrap_or_else(|shared| NodeSourceError::Auth(shared.to_string()))
            })?;

        Ok(Some(secret))
    }

    async fn get_json_optional<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
    ) -> Result<Option<T>, NodeSourceError> {
        let url = format!("{}{}", self.base_url, path);
        let token = self.read_token(false).await?;
        let mut response = self.send_get(&url, token.as_ref()).await?;

        if matches!(
            response.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) && self.config.token_file.is_some()
        {
            let refreshed = self.read_token(true).await?;
            response = self.send_get(&url, refreshed.as_ref()).await?;
        }

        let status = response.status();

        if status == StatusCode::NOT_FOUND {
            return Ok(None);
        }

        if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            return Err(NodeSourceError::Auth(format!(
                "GET {path} rejected with HTTP {status}"
            )));
        }

        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(NodeSourceError::Api(format!(
                "GET {path} returned HTTP {status}: {}",
                body.trim()
            )));
        }

        response
            .json::<T>()
            .await
            .map(Some)
            .map_err(|err| NodeSourceError::Parse(format!("decode {path}: {err}")))
    }

    async fn send_get(
        &self,
        url: &str,
        token: Option<&SecretString>,
    ) -> Result<reqwest::Response, NodeSourceError> {
        let mut req = self.http.get(url);

        if let Some(secret) = token {
            req = req.header("X-Nomad-Token", secret.expose_secret());
        }

        req.send()
            .await
            .map_err(|err| NodeSourceError::Transport(err.to_string()))
    }

    async fn fetch_protocol_job(
        &self,
        job_name: &str,
    ) -> Result<Option<JobSnapshot>, NodeSourceError> {
        let job_enc = urlencoding::encode(job_name);
        let ns_enc = urlencoding::encode(&self.config.namespace);

        let job_path = format!("/v1/job/{job_enc}?namespace={ns_enc}");
        let Some(job) = self.get_json_optional::<NomadJob>(&job_path).await? else {
            return Ok(None);
        };

        let allocs_path =
            format!("/v1/job/{job_enc}/allocations?namespace={ns_enc}&task_states=true");
        let allocs = self
            .get_json_optional::<Vec<NomadAllocStub>>(&allocs_path)
            .await?
            .unwrap_or_default();

        let mut active_by_node: HashMap<String, NomadAllocStub> = HashMap::new();

        for alloc in allocs {
            if !alloc.is_running() {
                continue;
            }

            let replace = active_by_node
                .get(&alloc.node_id)
                .is_none_or(|existing| alloc.modify_index >= existing.modify_index);

            if replace {
                active_by_node.insert(alloc.node_id.clone(), alloc);
            }
        }

        // Nomad omits `AllocatedResources` on `/v1/job/{id}/allocations` list stubs,
        // so hydrate active allocations from `/v1/allocation/{id}` to discover
        // Consul Connect proxy host/port mappings.
        let missing_ids: Vec<(String, String)> = active_by_node
            .iter()
            .filter(|(_, alloc)| alloc.allocated_resources.is_none())
            .map(|(node_id, alloc)| (node_id.clone(), alloc.id.clone()))
            .collect();

        if !missing_ids.is_empty() {
            let details = try_join_all(
                missing_ids
                    .iter()
                    .map(|(_, alloc_id)| self.fetch_allocation(alloc_id)),
            )
            .await?;

            for ((node_id, _), maybe_detail) in missing_ids.into_iter().zip(details) {
                if let Some(detail) = maybe_detail
                    && let Some(entry) = active_by_node.get_mut(&node_id)
                {
                    entry.allocated_resources = detail.allocated_resources;
                }
            }
        }

        Ok(Some(JobSnapshot {
            job,
            active_by_node,
        }))
    }

    async fn fetch_allocation(
        &self,
        alloc_id: &str,
    ) -> Result<Option<NomadAllocDetail>, NodeSourceError> {
        let enc = urlencoding::encode(alloc_id);
        self.get_json_optional(&format!("/v1/allocation/{enc}"))
            .await
    }

    async fn fetch_node(&self, node_id: &str) -> Result<Option<NomadNode>, NodeSourceError> {
        let enc = urlencoding::encode(node_id);
        self.get_json_optional(&format!("/v1/node/{enc}")).await
    }

    fn build_discovered_node(
        &self,
        node: NomadNode,
        xray_snap: Option<&JobSnapshot>,
        hysteria_snap: Option<&JobSnapshot>,
    ) -> Option<DiscoveredNode> {
        let xray_alloc = xray_snap.and_then(|snap| snap.active_by_node.get(&node.id));
        let hysteria_alloc = hysteria_snap.and_then(|snap| snap.active_by_node.get(&node.id));

        if xray_alloc.is_none() && hysteria_alloc.is_none() {
            return None;
        }

        let meta = node.meta.as_ref();
        let attrs = node.attributes.as_ref();

        let id = meta
            .and_then(|m| non_empty(m.get("vpn_id")))
            .map(sanitize_node_id)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let cleaned = sanitize_node_id(&node.name);
                (!cleaned.is_empty()).then_some(cleaned)
            })
            .unwrap_or_else(|| sanitize_node_id(&node.id));

        let code = meta
            .and_then(|m| non_empty(m.get("vpn_code")))
            .map(str::to_owned)
            .unwrap_or_else(|| id.clone());

        let label = meta
            .and_then(|m| non_empty(m.get("vpn_label")))
            .map(str::to_owned)
            .unwrap_or_else(|| node.name.clone());

        let address = meta
            .and_then(|m| {
                non_empty(m.get("vpn_address")).or_else(|| non_empty(m.get("vpn_public_ip")))
            })
            .or_else(|| attrs.and_then(|a| non_empty(a.get("unique.network.ip-address"))))
            .map(str::to_owned)
            .unwrap_or_else(|| node.name.clone());

        let xray = xray_alloc.map(|alloc| {
            let job = &xray_snap.expect("xray snapshot present").job;
            let job_meta = job.meta.as_ref();

            let port = meta
                .and_then(|m| parse_port(m.get("vpn_xray_port")))
                .or_else(|| alloc.port_value("vless"))
                .or_else(|| job_meta.and_then(|m| parse_port(m.get("buh_port"))))
                .or_else(|| job.reserved_port("vless"))
                .unwrap_or(443);

            let sni = meta
                .and_then(|m| non_empty(m.get("vpn_xray_sni")))
                .or_else(|| job_meta.and_then(|m| non_empty(m.get("buh_sni"))))
                .or(self.config.default_xray_sni.as_deref())
                .unwrap_or("")
                .to_owned();

            let fingerprint = meta
                .and_then(|m| non_empty(m.get("vpn_xray_fingerprint")))
                .or_else(|| job_meta.and_then(|m| non_empty(m.get("buh_fingerprint"))))
                .unwrap_or(&self.config.default_xray_fingerprint)
                .to_owned();

            let inbound_tag = meta
                .and_then(|m| non_empty(m.get("vpn_xray_inbound_tag")))
                .or_else(|| job_meta.and_then(|m| non_empty(m.get("buh_inbound_tag"))))
                .map(str::to_owned)
                .or_else(|| Some(self.config.default_xray_inbound_tag.clone()));

            let connect_service = job_meta
                .and_then(|m| non_empty(m.get("buh_connect_service")))
                .unwrap_or("xray-api");

            let api_addr = meta
                .and_then(|m| non_empty(m.get("vpn_xray_api_addr")))
                .map(str::to_owned)
                .or_else(|| alloc.connect_proxy_url(connect_service))
                .or_else(|| {
                    job_meta
                        .and_then(|m| non_empty(m.get("buh_api_addr")))
                        .map(str::to_owned)
                });

            XrayEndpoint::builder()
                .port(port)
                .sni(sni)
                .fingerprint(fingerprint)
                .maybe_api_addr(api_addr)
                .maybe_inbound_tag(inbound_tag)
                .build()
        });

        let hysteria = hysteria_alloc.map(|alloc| {
            let job = &hysteria_snap.expect("hysteria snapshot present").job;
            let job_meta = job.meta.as_ref();

            let port = meta
                .and_then(|m| parse_port(m.get("vpn_hysteria_port")))
                .or_else(|| alloc.port_value("hysteria"))
                .or_else(|| job_meta.and_then(|m| parse_port(m.get("buh_port"))))
                .or_else(|| job.reserved_port("hysteria"))
                .unwrap_or(443);

            let sni = meta
                .and_then(|m| non_empty(m.get("vpn_hysteria_sni")))
                .or_else(|| job_meta.and_then(|m| non_empty(m.get("buh_sni"))))
                .or(self.config.default_hysteria_sni.as_deref())
                .unwrap_or("")
                .to_owned();

            let connect_service = job_meta
                .and_then(|m| non_empty(m.get("buh_connect_service")))
                .unwrap_or("hysteria-api");

            let api_addr = meta
                .and_then(|m| non_empty(m.get("vpn_hysteria_api_addr")))
                .map(str::to_owned)
                .or_else(|| alloc.connect_proxy_url(connect_service))
                .or_else(|| {
                    job_meta
                        .and_then(|m| non_empty(m.get("buh_api_addr")))
                        .map(str::to_owned)
                });

            HysteriaEndpoint::builder()
                .port(port)
                .sni(sni)
                .maybe_api_addr(api_addr)
                .build()
        });

        let allocs_healthy = xray_alloc.is_none_or(NomadAllocStub::is_healthy)
            && hysteria_alloc.is_none_or(NomadAllocStub::is_healthy);

        let health = if node.drain || node.scheduling_eligibility != "eligible" {
            NodeHealth::Draining
        } else if node.status != "ready" || !allocs_healthy {
            NodeHealth::Degraded
        } else {
            NodeHealth::Online
        };

        let mut metadata = BTreeMap::new();
        metadata.insert("nomad.node_id".to_owned(), node.id.clone());
        metadata.insert("nomad.node_name".to_owned(), node.name.clone());
        metadata.insert("nomad.datacenter".to_owned(), node.datacenter.clone());

        if let Some(pool) = &node.node_pool
            && !pool.is_empty()
        {
            metadata.insert("nomad.node_pool".to_owned(), pool.clone());
        }

        metadata.insert("nomad.status".to_owned(), node.status.clone());
        metadata.insert("nomad.drain".to_owned(), node.drain.to_string());

        if let Some(alloc) = xray_alloc {
            metadata.insert("nomad.xray_alloc_id".to_owned(), alloc.id.clone());
        }

        if let Some(alloc) = hysteria_alloc {
            metadata.insert("nomad.hysteria_alloc_id".to_owned(), alloc.id.clone());
        }

        let config = NodeConfig::builder()
            .id(id)
            .code(code)
            .label(label)
            .address(address)
            .enabled(true)
            .maybe_xray(xray)
            .maybe_hysteria(hysteria)
            .build();

        Some(
            DiscoveredNode::builder()
                .external_id(node.id)
                .config(config)
                .health(health)
                .metadata(metadata)
                .build(),
        )
    }
}

impl NodeSource for NomadNodeSource {
    fn id(&self) -> &'static str {
        "nomad"
    }

    fn label(&self) -> &'static str {
        "Nomad Cluster"
    }

    #[instrument(skip(self), fields(address = %self.base_url, namespace = %self.config.namespace), err)]
    async fn discover(&self) -> Result<Vec<DiscoveredNode>, NodeSourceError> {
        let xray_snap = match self.config.xray_job.trim() {
            "" => None,
            job => self.fetch_protocol_job(job).await?,
        };

        let hysteria_snap = match self.config.hysteria_job.trim() {
            "" => None,
            job => self.fetch_protocol_job(job).await?,
        };

        let mut node_ids: Vec<String> = Vec::new();

        for snap in [xray_snap.as_ref(), hysteria_snap.as_ref()]
            .into_iter()
            .flatten()
        {
            for node_id in snap.active_by_node.keys() {
                if !node_ids.contains(node_id) {
                    node_ids.push(node_id.clone());
                }
            }
        }

        node_ids.sort();

        if node_ids.is_empty() {
            return Ok(Vec::new());
        }

        let fetched_nodes = try_join_all(node_ids.iter().map(|id| self.fetch_node(id))).await?;

        let mut discovered = Vec::with_capacity(fetched_nodes.len());

        for (node_id, maybe_node) in node_ids.into_iter().zip(fetched_nodes) {
            let Some(node) = maybe_node else {
                warn!(node_id = %node_id, "Nomad node vanished during discovery");
                continue;
            };

            if let Some(entry) =
                self.build_discovered_node(node, xray_snap.as_ref(), hysteria_snap.as_ref())
            {
                discovered.push(entry);
            }
        }

        discovered.sort_by(|a, b| a.config.id.cmp(&b.config.id));

        Ok(discovered)
    }
}

struct JobSnapshot {
    job: NomadJob,
    active_by_node: HashMap<String, NomadAllocStub>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NomadJob {
    meta: Option<HashMap<String, String>>,
    task_groups: Option<Vec<NomadTaskGroup>>,
}

impl NomadJob {
    fn reserved_port(&self, label: &str) -> Option<u16> {
        self.task_groups.as_ref()?.iter().find_map(|tg| {
            tg.networks.as_ref()?.iter().find_map(|net| {
                net.reserved_ports
                    .as_ref()?
                    .iter()
                    .find_map(|port| (port.label == label && port.value > 0).then_some(port.value))
            })
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NomadTaskGroup {
    networks: Option<Vec<NomadNetworkResource>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NomadNetworkResource {
    reserved_ports: Option<Vec<NomadPortSpec>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NomadPortSpec {
    label: String,
    value: u16,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NomadAllocStub {
    #[serde(rename = "ID")]
    id: String,
    #[serde(rename = "NodeID")]
    node_id: String,
    client_status: String,
    desired_status: String,
    #[serde(default)]
    modify_index: u64,
    deployment_status: Option<NomadAllocDeploymentStatus>,
    allocated_resources: Option<NomadAllocatedResources>,
    task_states: Option<HashMap<String, NomadTaskState>>,
}

impl NomadAllocStub {
    fn is_running(&self) -> bool {
        self.client_status == "running" && self.desired_status == "run"
    }

    fn is_healthy(&self) -> bool {
        if let Some(dep) = &self.deployment_status
            && dep.healthy == Some(false)
        {
            return false;
        }

        if let Some(states) = &self.task_states
            && states.values().any(|ts| ts.failed || ts.state == "dead")
        {
            return false;
        }

        true
    }

    fn port_value(&self, label: &str) -> Option<u16> {
        self.allocated_resources
            .as_ref()?
            .shared
            .as_ref()?
            .ports
            .as_ref()?
            .iter()
            .find_map(|p| (p.label == label && p.value > 0).then_some(p.value))
    }

    fn connect_proxy_url(&self, service_name: &str) -> Option<String> {
        let expected_label = format!("connect-proxy-{service_name}");

        self.allocated_resources
            .as_ref()?
            .shared
            .as_ref()?
            .ports
            .as_ref()?
            .iter()
            .find_map(|p| {
                if p.label != expected_label || p.value == 0 || p.host_ip.trim().is_empty() {
                    return None;
                }

                let host = if p.host_ip.contains(':') && !p.host_ip.starts_with('[') {
                    format!("[{}]", p.host_ip)
                } else {
                    p.host_ip.clone()
                };

                Some(format!("http://{host}:{}", p.value))
            })
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NomadAllocDetail {
    allocated_resources: Option<NomadAllocatedResources>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NomadAllocDeploymentStatus {
    healthy: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NomadAllocatedResources {
    shared: Option<NomadAllocatedShared>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NomadAllocatedShared {
    ports: Option<Vec<NomadPortMapping>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NomadPortMapping {
    label: String,
    value: u16,
    #[serde(rename = "HostIP", default)]
    host_ip: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NomadTaskState {
    #[serde(default)]
    state: String,
    #[serde(default)]
    failed: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NomadNode {
    #[serde(rename = "ID")]
    id: String,
    name: String,
    #[serde(default)]
    datacenter: String,
    node_pool: Option<String>,
    #[serde(default)]
    status: String,
    #[serde(default)]
    drain: bool,
    #[serde(default = "default_eligible")]
    scheduling_eligibility: String,
    attributes: Option<HashMap<String, String>>,
    meta: Option<HashMap<String, String>>,
}

fn default_eligible() -> String {
    "eligible".to_owned()
}

fn non_empty(value: Option<&String>) -> Option<&str> {
    value
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn parse_port(value: Option<&String>) -> Option<u16> {
    non_empty(value)?.parse::<u16>().ok().filter(|p| *p > 0)
}

fn sanitize_node_id(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .take(64)
        .collect();

    cleaned.trim_matches('-').to_owned()
}
