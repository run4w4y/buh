use std::collections::BTreeMap;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use domain::{
    CatalogEntry, CatalogSourceSpec, ClientFormatInfo, CompiledRuleSetFormat, EdgeSyncStatus,
    NodeConfig,
};
use http_body_util::BodyExt;
use secrecy::{ExposeSecret, SecretString};
use serde::Serialize;
use serde::de::DeserializeOwned;
use thiserror::Error;
use tower::ServiceExt;

use crate::auth::InProcessAuth;
use crate::dto::{
    CompiledRuleSetDto, DeviceDto, DeviceInput, DevicePreviewDto, DeviceSummaryDto, ImportRulesDto,
    ImportRulesInput, NodeOverrideInput, NodeViewDto, NodesOverviewDto, RuleBundleDto,
    RuleBundleInput, RuleSetDto, RuleSetEntriesDto, RuleSetInput,
};
use crate::error::ErrorResponse;

#[derive(Debug, Error)]
pub enum ApiClientError {
    #[error("{message}")]
    Api {
        status: StatusCode,
        error: String,
        message: String,
        fields: BTreeMap<String, Vec<String>>,
    },

    #[error("HTTP status {0}")]
    HttpStatus(StatusCode),

    #[error("transport error: {0}")]
    Transport(String),

    #[error("decode error: {0}")]
    Decode(String),
}

pub type ApiClientResult<T> = Result<T, ApiClientError>;

#[derive(Clone)]
enum ApiTransport {
    /// Calls an in-process Axum router via `tower::ServiceExt::oneshot` (zero network/socket).
    InProcess(Router),
    /// Calls a remote `buh-api` over stateless HTTP.
    Http {
        http: reqwest::Client,
        base_url: String,
        token: SecretString,
    },
}

/// Typed `/api/v1` client that runs over either an in-process Axum router or remote HTTP.
#[derive(Clone)]
pub struct ApiClient {
    transport: ApiTransport,
}

impl ApiClient {
    /// Creates an in-process client executing requests directly against `router` via `oneshot`.
    pub fn in_process(router: Router) -> Self {
        Self {
            transport: ApiTransport::InProcess(router),
        }
    }

    /// Creates a remote HTTP client targeting a standalone `buh-api` server.
    pub fn http(base_url: impl Into<String>, token: SecretString) -> ApiClientResult<Self> {
        let base_url = base_url.into().trim().trim_end_matches('/').to_owned();

        if base_url.is_empty() {
            return Err(ApiClientError::Transport(
                "API base URL cannot be empty".to_owned(),
            ));
        }

        let http = reqwest::Client::builder()
            .build()
            .map_err(|err| ApiClientError::Transport(err.to_string()))?;

        Ok(Self {
            transport: ApiTransport::Http {
                http,
                base_url,
                token,
            },
        })
    }

    async fn execute(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> ApiClientResult<Vec<u8>> {
        let (status, bytes) = match &self.transport {
            ApiTransport::InProcess(router) => {
                let mut builder = Request::builder()
                    .method(method)
                    .uri(path)
                    .extension(InProcessAuth);

                let req_body = match body {
                    Some(payload) => {
                        builder = builder.header(header::CONTENT_TYPE, "application/json");
                        Body::from(payload)
                    }
                    None => Body::empty(),
                };

                let req = builder
                    .body(req_body)
                    .map_err(|err| ApiClientError::Transport(err.to_string()))?;

                let resp = router
                    .clone()
                    .oneshot(req)
                    .await
                    .map_err(|err| ApiClientError::Transport(err.to_string()))?;

                let status = resp.status();
                let bytes = resp
                    .into_body()
                    .collect()
                    .await
                    .map_err(|err| ApiClientError::Transport(err.to_string()))?
                    .to_bytes()
                    .to_vec();

                (status, bytes)
            }
            ApiTransport::Http {
                http,
                base_url,
                token,
            } => {
                let mut req = http
                    .request(method, format!("{base_url}{path}"))
                    .bearer_auth(token.expose_secret());

                if let Some(payload) = body {
                    req = req
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(payload);
                }

                let resp = req
                    .send()
                    .await
                    .map_err(|err| ApiClientError::Transport(err.to_string()))?;

                let status = resp.status();
                let bytes = resp
                    .bytes()
                    .await
                    .map_err(|err| ApiClientError::Transport(err.to_string()))?
                    .to_vec();

                (status, bytes)
            }
        };

        if !status.is_success() {
            return Err(decode_error(status, &bytes));
        }

        Ok(bytes)
    }

    async fn send_json<Req, Resp>(
        &self,
        method: Method,
        path: &str,
        body: Option<&Req>,
    ) -> ApiClientResult<Resp>
    where
        Req: Serialize + ?Sized,
        Resp: DeserializeOwned,
    {
        let payload = body
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|err| ApiClientError::Decode(err.to_string()))?;

        let bytes = self.execute(method, path, payload).await?;

        serde_json::from_slice(&bytes).map_err(|err| ApiClientError::Decode(err.to_string()))
    }

    async fn send_empty(&self, method: Method, path: &str) -> ApiClientResult<()> {
        self.execute(method, path, None).await?;

        Ok(())
    }
}

fn decode_error(status: StatusCode, bytes: &[u8]) -> ApiClientError {
    match serde_json::from_slice::<ErrorResponse>(bytes) {
        Ok(err) => ApiClientError::Api {
            status,
            error: err.error,
            message: err.message,
            fields: err.fields,
        },
        Err(_) => ApiClientError::HttpStatus(status),
    }
}

fn encode_segment(segment: &str) -> String {
    urlencoding::encode(segment).into_owned()
}

macro_rules! api_endpoints {
    () => {};

    // No path params, no body, JSON response
    ($method:ident $path:literal => $fn_name:ident () -> $ret:ty; $($rest:tt)*) => {
        pub async fn $fn_name(&self) -> ApiClientResult<$ret> {
            self.send_json::<(), $ret>(Method::$method, $path, None).await
        }
        api_endpoints!($($rest)*);
    };

    // Body only, JSON response
    ($method:ident $path:literal => $fn_name:ident (body: $body_ty:ty) -> $ret:ty; $($rest:tt)*) => {
        pub async fn $fn_name(&self, body: $body_ty) -> ApiClientResult<$ret> {
            self.send_json(Method::$method, $path, Some(body)).await
        }
        api_endpoints!($($rest)*);
    };

    // Single path param, empty response
    ($method:ident $path:literal => $fn_name:ident ($id:ident: &str); $($rest:tt)*) => {
        pub async fn $fn_name(&self, $id: &str) -> ApiClientResult<()> {
            let path = format!($path, encode_segment($id));
            self.send_empty(Method::$method, &path).await
        }
        api_endpoints!($($rest)*);
    };

    // Single path param, JSON response
    ($method:ident $path:literal => $fn_name:ident ($id:ident: &str) -> $ret:ty; $($rest:tt)*) => {
        pub async fn $fn_name(&self, $id: &str) -> ApiClientResult<$ret> {
            let path = format!($path, encode_segment($id));
            self.send_json::<(), $ret>(Method::$method, &path, None).await
        }
        api_endpoints!($($rest)*);
    };

    // Single path param + body, JSON response
    ($method:ident $path:literal => $fn_name:ident ($id:ident: &str, body: $body_ty:ty) -> $ret:ty; $($rest:tt)*) => {
        pub async fn $fn_name(&self, $id: &str, body: $body_ty) -> ApiClientResult<$ret> {
            let path = format!($path, encode_segment($id));
            self.send_json(Method::$method, &path, Some(body)).await
        }
        api_endpoints!($($rest)*);
    };
}

impl ApiClient {
    api_endpoints! {
        GET    "/api/v1/client-formats"            => list_client_formats() -> Vec<ClientFormatInfo>;
        GET    "/api/v1/nodes/overview"            => list_nodes_overview() -> NodesOverviewDto;
        POST   "/api/v1/nodes/refresh"             => refresh_nodes() -> NodesOverviewDto;
        GET    "/api/v1/nodes"                     => list_nodes() -> Vec<NodeViewDto>;
        POST   "/api/v1/nodes"                     => create_node(body: &NodeConfig) -> NodeViewDto;
        GET    "/api/v1/nodes/{}"                  => get_node(id: &str) -> NodeViewDto;
        PUT    "/api/v1/nodes/{}"                  => update_node(id: &str, body: &NodeConfig) -> NodeViewDto;
        DELETE "/api/v1/nodes/{}"                  => delete_node(id: &str);
        PUT    "/api/v1/node-overrides/{}"         => upsert_node_override(node_id: &str, body: &NodeOverrideInput) -> NodeViewDto;
        DELETE "/api/v1/node-overrides/{}"         => delete_node_override(node_id: &str);
        GET    "/api/v1/rule-sets"                 => list_rule_sets() -> Vec<RuleSetDto>;
        GET    "/api/v1/rule-sets/{}"              => get_rule_set(slug: &str) -> RuleSetDto;
        PUT    "/api/v1/rule-sets/{}"              => upsert_rule_set(slug: &str, body: &RuleSetInput) -> RuleSetDto;
        DELETE "/api/v1/rule-sets/{}"              => delete_rule_set(slug: &str);
        POST   "/api/v1/rule-sets/{}/sync"         => sync_rule_set(slug: &str) -> RuleSetDto;
        GET    "/api/v1/catalog/sources"           => list_catalog_sources() -> Vec<CatalogSourceSpec>;
        POST   "/api/v1/rules/import"              => import_rules(body: &ImportRulesInput) -> ImportRulesDto;
        GET    "/api/v1/bundles"                   => list_bundles() -> Vec<RuleBundleDto>;
        PUT    "/api/v1/bundles/{}"                => upsert_bundle(slug: &str, body: &RuleBundleInput) -> RuleBundleDto;
        DELETE "/api/v1/bundles/{}"                => delete_bundle(slug: &str);
        GET    "/api/v1/devices/summaries"         => list_device_summaries() -> Vec<DeviceSummaryDto>;
        GET    "/api/v1/devices"                   => list_devices() -> Vec<DeviceDto>;
        POST   "/api/v1/devices"                   => create_device(body: &DeviceInput) -> DeviceDto;
        GET    "/api/v1/devices/{}"                => get_device(id: &str) -> DeviceDto;
        PUT    "/api/v1/devices/{}"                => update_device(id: &str, body: &DeviceInput) -> DeviceDto;
        DELETE "/api/v1/devices/{}"                => delete_device(id: &str);
        POST   "/api/v1/devices/{}/rotate-subscription" => rotate_device_subscription(id: &str) -> DeviceDto;
        POST   "/api/v1/devices/{}/rotate-credentials"  => rotate_device_credentials(id: &str) -> DeviceDto;
        GET    "/api/v1/devices/{}/preview"        => preview_device_config(id: &str) -> DevicePreviewDto;
        POST   "/api/v1/edges/reconcile"           => reconcile_edges() -> Vec<EdgeSyncStatus>;
    }

    pub async fn preview_device_config_for(
        &self,
        id: &str,
        format: Option<&str>,
    ) -> ApiClientResult<DevicePreviewDto> {
        let mut path = format!("/api/v1/devices/{}/preview", encode_segment(id));
        if let Some(fmt) = format {
            path.push_str(&format!("?format={}", encode_segment(fmt)));
        }
        self.send_json::<(), DevicePreviewDto>(Method::GET, &path, None)
            .await
    }

    pub async fn get_rule_set_entries(
        &self,
        slug: &str,
        query: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> ApiClientResult<RuleSetEntriesDto> {
        let mut path = format!(
            "/api/v1/rule-sets/{}/entries?offset={offset}&limit={limit}",
            encode_segment(slug)
        );
        if let Some(q) = query.filter(|q| !q.trim().is_empty()) {
            path.push_str(&format!("&q={}", encode_segment(q)));
        }
        self.send_json::<(), RuleSetEntriesDto>(Method::GET, &path, None)
            .await
    }

    pub async fn get_compiled_rule_set(
        &self,
        slug: &str,
        format: CompiledRuleSetFormat,
    ) -> ApiClientResult<CompiledRuleSetDto> {
        let path = format!(
            "/api/v1/rule-sets/{}/compiled?format={}",
            encode_segment(slug),
            format.as_ref()
        );
        self.send_json::<(), CompiledRuleSetDto>(Method::GET, &path, None)
            .await
    }

    pub async fn search_catalog_entries(
        &self,
        source_id: Option<&str>,
        query: Option<&str>,
        limit: usize,
    ) -> ApiClientResult<Vec<CatalogEntry>> {
        let mut path = format!("/api/v1/catalog/entries?limit={limit}");
        if let Some(src) = source_id.filter(|s| !s.trim().is_empty()) {
            path.push_str(&format!("&source_id={}", encode_segment(src)));
        }
        if let Some(q) = query.filter(|q| !q.trim().is_empty()) {
            path.push_str(&format!("&q={}", encode_segment(q)));
        }
        self.send_json::<(), Vec<CatalogEntry>>(Method::GET, &path, None)
            .await
    }
}

#[cfg(test)]
mod test {
    use std::sync::Arc;

    use clients_core::ClientCatalog;
    use clients_happ::HappClient;
    use clients_mihomo::MihomoClient;
    use clients_singbox::SingBoxClient;
    use clients_uri::UriClient;
    use domain::{
        BundleItem, DeviceSpec, EdgeProtocol, NodeConfig, RouteAction, Rule, RuleBundle,
        RuleMatcher, XrayEndpoint,
    };
    use edge_core::{EdgeTarget, NoopEdgeDispatcher};
    use nodes_api::ApiNodeSource;
    use secrecy::SecretString;
    use secrets_core::MemorySecrets;
    use service::BuhService;
    use store_memory::MemoryStore;

    use crate::{ApiClient, ApiState, DeviceInput, RuleBundleInput, StateService, router};

    const TEST_CLIENTS: ClientCatalog =
        ClientCatalog::new(&[&MihomoClient, &SingBoxClient, &HappClient, &UriClient]);

    type TestService = BuhService<
        Arc<MemoryStore>,
        MemorySecrets,
        ApiNodeSource<Arc<MemoryStore>>,
        NoopEdgeDispatcher,
    >;

    #[derive(Clone)]
    struct TestState(Arc<TestService>);

    impl ApiState for TestState {
        type Store = Arc<MemoryStore>;
        type Cipher = MemorySecrets;
        type NodeSource = ApiNodeSource<Arc<MemoryStore>>;
        type EdgeDispatcher = NoopEdgeDispatcher;

        fn service(&self) -> &StateService<Self> {
            &self.0
        }
    }

    fn build_router(api_token: Option<&str>) -> axum::Router {
        let store = Arc::new(MemoryStore::new());
        let mem = MemorySecrets::default();
        let mut runtime = mem.runtime.clone();
        runtime.api_token = api_token.map(SecretString::from);

        let service = BuhService::builder()
            .store(Arc::clone(&store))
            .cipher(mem)
            .fallback_edge_targets(vec![
                EdgeTarget::builder()
                    .node_id("")
                    .node_label("Xray")
                    .protocol(EdgeProtocol::Xray)
                    .api_addr("http://127.0.0.1:0")
                    .build(),
            ])
            .edge_dispatcher(NoopEdgeDispatcher)
            .node_source(ApiNodeSource::new(store))
            .clients(TEST_CLIENTS)
            .secrets(runtime)
            .public_base_url("http://127.0.0.1:8080")
            .build();

        router(TestState(Arc::new(service)))
    }

    async fn exercise_client(client: &ApiClient) {
        let formats = client.list_client_formats().await.unwrap();
        assert_eq!(formats[0].id, "mihomo");

        let node = client
            .create_node(
                &NodeConfig::builder()
                    .id("eu-fra-1")
                    .code("de")
                    .label("Frankfurt")
                    .address("198.51.100.10")
                    .xray(XrayEndpoint::builder().sni("www.example.com").build())
                    .build(),
            )
            .await
            .unwrap();
        assert_eq!(node.config.id, "eu-fra-1");

        let bundle = client
            .upsert_bundle(
                "ai-dev",
                &RuleBundleInput::from(
                    &RuleBundle::builder()
                        .slug("ai-dev")
                        .name("AI Tools")
                        .items(vec![BundleItem::Rule(Rule::new(
                            RuleMatcher::DomainSuffix("openai.com".to_owned()),
                            RouteAction::Proxy,
                        ))])
                        .build(),
                ),
            )
            .await
            .unwrap();
        assert_eq!(bundle.slug, "ai-dev");

        let device = client
            .create_device(&DeviceInput::from(
                &DeviceSpec::builder()
                    .name("laptop")
                    .rules(vec![
                        BundleItem::Use(domain::UseDecl {
                            target: domain::ImportTarget::Slug("ai-dev".to_owned()),
                            alias: None,
                        }),
                        BundleItem::Include {
                            name: "ai-dev".to_owned(),
                        },
                    ])
                    .build(),
            ))
            .await
            .unwrap();

        let summaries = client.list_device_summaries().await.unwrap();
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].id, device.id);
        assert_eq!(summaries[0].name, "laptop");
        assert_eq!(summaries[0].include_count, 1);
        assert_eq!(summaries[0].rule_count, 0);
        assert_eq!(summaries[0].included_refs, vec!["ai-dev".to_owned()]);

        let preview = client.preview_device_config(&device.id).await.unwrap();
        assert!(preview.body.contains("XRAY-DE"));

        let refreshed = client.refresh_nodes().await.unwrap();
        assert!(refreshed.can_manage_nodes);

        let reconciled = client.reconcile_edges().await.unwrap();
        assert!(!reconciled.is_empty());

        client.delete_device(&device.id).await.unwrap();
    }

    #[tokio::test]
    async fn api_client_in_process_works_even_without_external_api_token() {
        let client = ApiClient::in_process(build_router(None));
        exercise_client(&client).await;
    }

    #[tokio::test]
    async fn api_client_http_round_trips_against_live_router() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = build_router(Some("dev-api-token"));

        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = ApiClient::http(
            format!("http://{addr}"),
            SecretString::from("dev-api-token"),
        )
        .unwrap();
        exercise_client(&client).await;

        server_task.abort();
    }
}
