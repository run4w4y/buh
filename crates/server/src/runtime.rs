use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use ambassador::Delegate;
use anyhow::{Context, Result};
use catalog::CatalogClient;
use clients_core::ClientCatalog;
use clients_happ::HappClient;
use clients_mihomo::MihomoClient;
use clients_singbox::SingBoxClient;
use clients_uri::UriClient;
use domain::{EdgeProtocol, NodeConfig, NodeOverride, RuleBundle, RuleSetSpec};
use edge_core::{
    ActiveDevice, EdgeControl, EdgeDispatcher, EdgeError, EdgeSyncReport, EdgeTarget,
    NoopEdgeDispatcher, ambassador_impl_EdgeDispatcher,
};
use edge_hysteria::HysteriaClient;
use edge_xray::XrayClient;
use nodes_api::ApiNodeSource;
use nodes_core::{
    CompositeNodeSource, DiscoveredNode, NodeSource, NodeSourceError, ambassador_impl_NodeSource,
};
use nodes_nomad::{NomadConfig, NomadNodeSource};
use secrecy::{ExposeSecret, SecretString};
use secrets_core::{
    AdminAuth, EnvelopeCipher, MemorySecrets, RuntimeSecrets, SecretStore, SecretsError,
    ambassador_impl_AdminAuth, ambassador_impl_EnvelopeCipher,
};
use secrets_vault::{VaultConfig, VaultSecrets};
use service::BuhService;
use store_consul::{ConsulConfig, ConsulStore};
use store_core::{
    ManagedNodeStore, Store, StoreError, StoredDevice, Versioned, ambassador_impl_ManagedNodeStore,
    ambassador_impl_Store,
};
use store_memory::MemoryStore;
use tokio::runtime::Handle;
use tokio::sync::RwLock;
use tokio::time::MissedTickBehavior;
use tracing::{error, info, warn};

use crate::config::{AppConfig, BackendMode};
use crate::http::internal_router;

#[derive(Delegate)]
#[delegate(ManagedNodeStore)]
#[delegate(Store)]
pub enum BackendStore {
    Memory(Box<MemoryStore>),
    Consul(Box<ConsulStore>),
}

#[derive(Clone, Delegate)]
#[delegate(EnvelopeCipher)]
#[delegate(AdminAuth)]
pub enum BackendSecrets {
    Memory(MemorySecrets),
    Vault(Arc<VaultSecrets>),
}

pub struct LiveEdgeDispatcher {
    default_xray_inbound_tag: String,
    hysteria_stats_secret: Option<SecretString>,
    xray_clients: RwLock<HashMap<(String, String), Arc<XrayClient>>>,
    hysteria_clients: RwLock<HashMap<String, Arc<HysteriaClient>>>,
}

impl LiveEdgeDispatcher {
    fn new(default_xray_inbound_tag: String, hysteria_stats_secret: Option<SecretString>) -> Self {
        Self {
            default_xray_inbound_tag,
            hysteria_stats_secret,
            xray_clients: RwLock::new(HashMap::new()),
            hysteria_clients: RwLock::new(HashMap::new()),
        }
    }

    async fn xray_client(&self, api_addr: &str, inbound_tag: Option<&str>) -> Arc<XrayClient> {
        let tag = inbound_tag
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.default_xray_inbound_tag)
            .to_owned();
        let key = (api_addr.to_owned(), tag.clone());

        if let Some(existing) = self.xray_clients.read().await.get(&key) {
            return Arc::clone(existing);
        }

        let mut guard = self.xray_clients.write().await;
        Arc::clone(guard.entry(key).or_insert_with(|| {
            Arc::new(
                XrayClient::builder()
                    .api_addr(api_addr)
                    .inbound_tag(tag)
                    .build(),
            )
        }))
    }

    async fn hysteria_client(&self, api_addr: &str) -> Result<Arc<HysteriaClient>, EdgeError> {
        if let Some(existing) = self.hysteria_clients.read().await.get(api_addr) {
            return Ok(Arc::clone(existing));
        }

        let secret = self.hysteria_stats_secret.clone().ok_or_else(|| {
            EdgeError::Api("hy2_traffic_stats_secret is absent from Vault KV".to_owned())
        })?;

        let client = Arc::new(
            HysteriaClient::builder()
                .api_addr(api_addr)
                .secret(secret)
                .build()
                .map_err(|err| EdgeError::Api(format!("build hysteria client: {err}")))?,
        );

        let mut guard = self.hysteria_clients.write().await;
        Ok(Arc::clone(
            guard.entry(api_addr.to_owned()).or_insert(client),
        ))
    }
}

impl EdgeDispatcher for LiveEdgeDispatcher {
    async fn reconcile_target(
        &self,
        target: &EdgeTarget,
        desired: &[ActiveDevice],
    ) -> Result<EdgeSyncReport, EdgeError> {
        match target.protocol {
            EdgeProtocol::Xray => {
                let client = self
                    .xray_client(&target.api_addr, target.inbound_tag.as_deref())
                    .await;
                client.reconcile(desired).await
            }
            EdgeProtocol::Hysteria2 => {
                let client = self.hysteria_client(&target.api_addr).await?;
                client.reconcile(desired).await
            }
        }
    }

    async fn revoke_target(
        &self,
        target: &EdgeTarget,
        device_names: &[&str],
    ) -> Result<(), EdgeError> {
        match target.protocol {
            EdgeProtocol::Xray => {
                let client = self
                    .xray_client(&target.api_addr, target.inbound_tag.as_deref())
                    .await;
                client.revoke(device_names).await
            }
            EdgeProtocol::Hysteria2 => {
                let client = self.hysteria_client(&target.api_addr).await?;
                client.revoke(device_names).await
            }
        }
    }
}

#[derive(Delegate)]
#[delegate(EdgeDispatcher)]
pub enum BackendEdgeDispatcher {
    Noop(NoopEdgeDispatcher),
    Live(Box<LiveEdgeDispatcher>),
}

#[derive(Delegate)]
#[delegate(NodeSource)]
pub enum BackendNodeSource {
    Nomad(Box<NomadNodeSource>),
    Api(ApiNodeSource<Arc<BackendStore>>),
}

const SERVER_CLIENTS: ClientCatalog =
    ClientCatalog::new(&[&MihomoClient, &SingBoxClient, &HappClient, &UriClient]);

pub type ServerService = BuhService<
    Arc<BackendStore>,
    BackendSecrets,
    CompositeNodeSource<BackendNodeSource>,
    BackendEdgeDispatcher,
>;

/// Core control-plane runtime shared by standalone `buh-api` and unified `buh`.
pub struct ServerRuntime {
    pub service: ServerService,
    pub secrets_backend: BackendSecrets,
    session_signing_key: SecretString,
}

/// Initializes the configured secrets backend (`memory` or `vault-consul`) and loads runtime secrets.
pub async fn init_secrets(config: &AppConfig) -> Result<(BackendSecrets, RuntimeSecrets)> {
    let (secrets_backend, mut runtime_secrets) = match config.backend {
        BackendMode::Memory => {
            let mem = MemorySecrets::default();
            let runtime = mem.load_runtime_secrets().await?;

            (BackendSecrets::Memory(mem), runtime)
        }
        BackendMode::VaultConsul => {
            let vault = Arc::new(
                VaultSecrets::new(
                    VaultConfig::builder()
                        .address(config.vault.addr.clone())
                        .kv_mount(config.vault.kv_mount.clone())
                        .kv_path(config.vault.kv_path.clone())
                        .transit_mount(config.vault.transit_mount.clone())
                        .transit_key(config.vault.transit_key.clone())
                        .userpass_mount(config.vault.userpass_mount.clone())
                        .maybe_token_file(config.vault.token_file.clone())
                        .maybe_static_token(config.vault.token.clone())
                        .maybe_ca_file(config.cluster_ca_file.clone())
                        .build(),
                )
                .context("configure Vault secrets backend")?,
            );

            let runtime = vault
                .load_runtime_secrets()
                .await
                .context("load runtime secrets from Vault KV")?;

            (BackendSecrets::Vault(vault), runtime)
        }
    };

    if let Some(token) = config
        .api
        .token
        .as_ref()
        .filter(|tok| !tok.expose_secret().trim().is_empty())
    {
        runtime_secrets.api_token = Some(token.clone());
    }

    Ok((secrets_backend, runtime_secrets))
}

impl ServerRuntime {
    pub async fn from_config(config: &AppConfig) -> Result<Self> {
        let (secrets_backend, runtime_secrets) = init_secrets(config).await?;

        let (store, fallback_edge_targets, edge_dispatcher) = match config.backend {
            BackendMode::Memory => {
                let fallback_targets = vec![
                    EdgeTarget::builder()
                        .node_id("")
                        .node_label("Xray VLESS-REALITY")
                        .protocol(EdgeProtocol::Xray)
                        .api_addr("http://127.0.0.1:0")
                        .build(),
                    EdgeTarget::builder()
                        .node_id("")
                        .node_label("Hysteria 2")
                        .protocol(EdgeProtocol::Hysteria2)
                        .api_addr("http://127.0.0.1:0")
                        .build(),
                ];

                (
                    BackendStore::Memory(Box::new(MemoryStore::new())),
                    fallback_targets,
                    BackendEdgeDispatcher::Noop(NoopEdgeDispatcher),
                )
            }
            BackendMode::VaultConsul => {
                let consul = ConsulStore::new(
                    &ConsulConfig::builder()
                        .address(config.consul.addr.clone())
                        .prefix(config.consul.prefix.clone())
                        .auth_method(config.consul.auth_method.clone())
                        .maybe_jwt_file(config.consul.jwt_file.clone())
                        .maybe_static_token(config.consul.token.clone())
                        .maybe_ca_file(config.cluster_ca_file.clone())
                        .build(),
                )
                .context("configure Consul KV store")?;

                let mut fallback_targets = Vec::new();

                if let Some(api_addr) = config
                    .xray
                    .api_addr
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    fallback_targets.push(
                        EdgeTarget::builder()
                            .node_id("")
                            .node_label("Xray VLESS-REALITY")
                            .protocol(EdgeProtocol::Xray)
                            .api_addr(api_addr)
                            .inbound_tag(config.xray.inbound_tag.clone())
                            .build(),
                    );
                }

                if let Some(api_addr) = config
                    .hysteria
                    .api_addr
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if runtime_secrets.hy2_traffic_stats_secret.is_some() {
                        fallback_targets.push(
                            EdgeTarget::builder()
                                .node_id("")
                                .node_label("Hysteria 2")
                                .protocol(EdgeProtocol::Hysteria2)
                                .api_addr(api_addr)
                                .build(),
                        );
                    } else {
                        warn!(
                            api_addr = %api_addr,
                            "hysteria.api_addr is configured, but hy2_traffic_stats_secret is absent from Vault KV; skipping Hysteria 2 active kick/status client"
                        );
                    }
                }

                let dispatcher = BackendEdgeDispatcher::Live(Box::new(LiveEdgeDispatcher::new(
                    config.xray.inbound_tag.clone(),
                    runtime_secrets.hy2_traffic_stats_secret.clone(),
                )));

                (
                    BackendStore::Consul(Box::new(consul)),
                    fallback_targets,
                    dispatcher,
                )
            }
        };

        let session_signing_key = runtime_secrets.session_signing_key.clone();
        let store = Arc::new(store);
        let mut node_sources = Vec::new();

        if config.nomad.enabled {
            let nomad = NomadNodeSource::new(
                NomadConfig::builder()
                    .address(config.nomad.addr.clone())
                    .namespace(config.nomad.namespace.clone())
                    .maybe_token_file(config.nomad.token_file.clone())
                    .maybe_static_token(config.nomad.token.clone())
                    .maybe_ca_file(config.cluster_ca_file.clone())
                    .xray_job(config.nomad.xray_job.clone())
                    .hysteria_job(config.nomad.hysteria_job.clone())
                    .maybe_default_xray_sni(config.nomad.default_xray_sni.clone())
                    .maybe_default_hysteria_sni(config.nomad.default_hysteria_sni.clone())
                    .default_xray_fingerprint(config.nomad.default_xray_fingerprint.clone())
                    .default_xray_inbound_tag(config.xray.inbound_tag.clone())
                    .build(),
            )
            .context("configure Nomad node discovery source")?;

            node_sources.push(BackendNodeSource::Nomad(Box::new(nomad)));
        }

        if config.nodes.api_enabled {
            node_sources.push(BackendNodeSource::Api(ApiNodeSource::new(Arc::clone(
                &store,
            ))));
        }

        let github_token = config
            .github_token
            .as_ref()
            .map(|t| t.expose_secret().to_owned());
        let node_source = CompositeNodeSource::new(node_sources);
        let service = BuhService::builder()
            .store(store)
            .cipher(secrets_backend.clone())
            .fallback_edge_targets(fallback_edge_targets)
            .edge_dispatcher(edge_dispatcher)
            .node_source(node_source)
            .clients(SERVER_CLIENTS)
            .catalog(CatalogClient::new(github_token))
            .secrets(runtime_secrets)
            .public_base_url(config.public_base_url.clone())
            .build();

        let _ = service.discover_nodes().await;

        Ok(Self {
            service,
            secrets_backend,
            session_signing_key,
        })
    }

    pub fn session_signing_key(&self) -> &SecretString {
        &self.session_signing_key
    }
}

/// Thin `Clone` handle passing shared [`ServerRuntime`] into `crates/api`.
#[derive(Clone)]
pub struct ApiContext(pub Arc<ServerRuntime>);

impl api::ApiState for ApiContext {
    type Store = Arc<BackendStore>;
    type Cipher = BackendSecrets;
    type NodeSource = CompositeNodeSource<BackendNodeSource>;
    type EdgeDispatcher = BackendEdgeDispatcher;

    fn service(&self) -> &ServerService {
        &self.0.service
    }
}

/// Spawns periodic node discovery, rule-set sync, edge reconciliation, and the
/// optional dedicated internal HTTP listener for Hysteria 2 auth callbacks.
pub fn spawn_background_tasks<F>(
    handle: &Handle,
    runtime: Arc<ServerRuntime>,
    config: &AppConfig,
    on_tick: Option<F>,
) where
    F: Fn() + Send + Sync + 'static,
{
    let reconcile_runtime = Arc::clone(&runtime);
    let reconcile_interval = Duration::from_secs(
        config
            .xray
            .reconcile_secs
            .min(config.nomad.refresh_secs)
            .max(5),
    );

    handle.spawn(async move {
        let mut tick = tokio::time::interval(reconcile_interval);
        tick.set_missed_tick_behavior(MissedTickBehavior::Skip);

        loop {
            tick.tick().await;

            let _ = reconcile_runtime.service.discover_nodes().await;
            let _ = reconcile_runtime.service.reconcile_edges().await;

            if let Some(callback) = &on_tick {
                callback();
            }
        }
    });

    let scheduler_runtime = Arc::clone(&runtime);
    handle.spawn(async move {
        scheduler_runtime.service.run_rule_set_scheduler().await;
    });

    if !config.hysteria.auth_on_main_listener {
        let internal_runtime = Arc::clone(&runtime);
        let internal_bind = config.internal_bind.clone();

        handle.spawn(async move {
            let listener = match tokio::net::TcpListener::bind(&internal_bind).await {
                Ok(listener) => listener,
                Err(err) => {
                    error!(
                        bind = %internal_bind,
                        error = %err,
                        "failed binding internal Hysteria auth listener"
                    );
                    return;
                }
            };

            info!(bind = %internal_bind, "listening for internal Hysteria 2 auth callbacks");

            if let Err(err) = axum::serve(listener, internal_router(internal_runtime)).await {
                error!(error = %err, "internal Hysteria auth server exited");
            }
        });
    }
}
