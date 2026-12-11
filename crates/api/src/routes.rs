use aide::axum::ApiRouter;
use aide::axum::routing::{get_with, post_with};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use domain::{
    CatalogEntry, CatalogSourceSpec, ClientFormatInfo, CompiledRuleSetFormat, EdgeSyncStatus,
    NodeConfig, NodeOverride,
};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::auth::BearerAuth;
use crate::dto::{
    CompiledRuleSetDto, DeviceDto, DeviceInput, DevicePreviewDto, DeviceSummaryDto, ImportRulesDto,
    ImportRulesInput, NodeOverrideInput, NodeViewDto, NodesOverviewDto, RuleBundleDto,
    RuleBundleInput, RuleSetDto, RuleSetEntriesDto, RuleSetInput,
};
use crate::{ApiResult, ApiState};

#[derive(Debug, Deserialize, JsonSchema)]
struct IdPath {
    id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct NodeIdPath {
    node_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct SlugPath {
    slug: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct PreviewQuery {
    #[serde(default)]
    format: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct RuleSetEntriesQuery {
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    offset: usize,
    #[serde(default = "default_entries_limit")]
    limit: usize,
}

fn default_entries_limit() -> usize {
    100
}

#[derive(Debug, Deserialize, JsonSchema)]
struct RuleSetCompiledQuery {
    #[serde(default)]
    format: CompiledRuleSetFormat,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct CatalogSearchQuery {
    #[serde(default)]
    source_id: Option<String>,
    #[serde(default)]
    q: Option<String>,
    #[serde(default = "default_catalog_limit")]
    limit: usize,
}

fn default_catalog_limit() -> usize {
    50
}

pub fn api_router<S>() -> ApiRouter<S>
where
    S: ApiState,
{
    ApiRouter::new()
        .api_route(
            "/api/v1/nodes/overview",
            get_with(get_nodes_overview::<S>, |op| {
                op.id("get_nodes_overview")
                    .tag("nodes")
                    .summary("Get nodes overview, sources, and edge sync status")
            }),
        )
        .api_route(
            "/api/v1/nodes/refresh",
            post_with(refresh_nodes::<S>, |op| {
                op.id("refresh_nodes")
                    .tag("nodes")
                    .summary("Refresh edge node discovery across configured node sources")
            }),
        )
        .api_route(
            "/api/v1/nodes",
            get_with(list_nodes::<S>, |op| {
                op.id("list_nodes").tag("nodes").summary("List edge nodes")
            })
            .post_with(create_node::<S>, |op| {
                op.id("create_node")
                    .tag("nodes")
                    .summary("Create an API-managed edge node")
                    .response::<201, Json<NodeViewDto>>()
            }),
        )
        .api_route(
            "/api/v1/nodes/{id}",
            get_with(get_node::<S>, |op| {
                op.id("get_node")
                    .tag("nodes")
                    .summary("Get a single edge node by ID")
            })
            .put_with(update_node::<S>, |op| {
                op.id("update_node")
                    .tag("nodes")
                    .summary("Update an API-managed edge node")
            })
            .delete_with(delete_node::<S>, |op| {
                op.id("delete_node")
                    .tag("nodes")
                    .summary("Delete an API-managed edge node")
                    .response_with::<204, (), _>(|res| res.description("Node deleted"))
            }),
        )
        .api_route(
            "/api/v1/node-overrides/{node_id}",
            get_with(get_node_override::<S>, |op| {
                op.id("get_node_override")
                    .tag("nodes")
                    .summary("Get manual overrides for an infrastructure-discovered node")
            })
            .put_with(upsert_node_override::<S>, |op| {
                op.id("upsert_node_override")
                    .tag("nodes")
                    .summary("Create or update manual overrides for a discovered node")
            })
            .delete_with(delete_node_override::<S>, |op| {
                op.id("delete_node_override")
                    .tag("nodes")
                    .summary("Reset manual overrides for a discovered node")
                    .response_with::<204, (), _>(|res| res.description("Override reset"))
            }),
        )
        .api_route(
            "/api/v1/rule-sets",
            get_with(list_rule_sets::<S>, |op| {
                op.id("list_rule_sets")
                    .tag("rule-sets")
                    .summary("List global headless rule sets and their sync status")
            }),
        )
        .api_route(
            "/api/v1/rule-sets/{slug}",
            get_with(get_rule_set::<S>, |op| {
                op.id("get_rule_set")
                    .tag("rule-sets")
                    .summary("Get a global headless rule set by slug")
            })
            .put_with(upsert_rule_set::<S>, |op| {
                op.id("upsert_rule_set")
                    .tag("rule-sets")
                    .summary("Create or update a global headless rule set")
            })
            .delete_with(delete_rule_set::<S>, |op| {
                op.id("delete_rule_set")
                    .tag("rule-sets")
                    .summary("Delete a global headless rule set")
                    .response_with::<204, (), _>(|res| res.description("Rule set deleted"))
            }),
        )
        .api_route(
            "/api/v1/rule-sets/{slug}/sync",
            post_with(sync_rule_set::<S>, |op| {
                op.id("sync_rule_set")
                    .tag("rule-sets")
                    .summary("Immediately refresh and re-compact a rule set")
            }),
        )
        .api_route(
            "/api/v1/rule-sets/{slug}/entries",
            get_with(get_rule_set_entries::<S>, |op| {
                op.id("get_rule_set_entries")
                    .tag("rule-sets")
                    .summary("Inspect paginated canonical entries inside a compiled rule set")
            }),
        )
        .api_route(
            "/api/v1/rule-sets/{slug}/compiled",
            get_with(get_compiled_rule_set::<S>, |op| {
                op.id("get_compiled_rule_set")
                    .tag("rule-sets")
                    .summary("Fetch the full compiled rule set payload in canonical .buh, Mihomo, or sing-box format")
            }),
        )
        .api_route(
            "/api/v1/catalog/sources",
            get_with(list_catalog_sources::<S>, |op| {
                op.id("list_catalog_sources")
                    .tag("catalog")
                    .summary("List built-in community rule catalogs")
            }),
        )
        .api_route(
            "/api/v1/catalog/entries",
            get_with(search_catalog_entries::<S>, |op| {
                op.id("search_catalog_entries")
                    .tag("catalog")
                    .summary("Search discoverable rule lists in community catalogs")
            }),
        )
        .api_route(
            "/api/v1/rules/import",
            post_with(import_rules::<S>, |op| {
                op.id("import_rules")
                    .tag("rules")
                    .summary("Convert pasted or remote client rules into canonical buh DSL")
            }),
        )
        .api_route(
            "/api/v1/bundles",
            get_with(list_bundles::<S>, |op| {
                op.id("list_bundles")
                    .tag("bundles")
                    .summary("List routing rule bundles")
            }),
        )
        .api_route(
            "/api/v1/bundles/{slug}",
            get_with(get_bundle::<S>, |op| {
                op.id("get_bundle")
                    .tag("bundles")
                    .summary("Get a routing rule bundle by slug")
            })
            .put_with(upsert_bundle::<S>, |op| {
                op.id("upsert_bundle")
                    .tag("bundles")
                    .summary("Create or update a routing rule bundle")
            })
            .delete_with(delete_bundle::<S>, |op| {
                op.id("delete_bundle")
                    .tag("bundles")
                    .summary("Delete a routing rule bundle")
                    .response_with::<204, (), _>(|res| res.description("Bundle deleted"))
            }),
        )
        .api_route(
            "/api/v1/devices/summaries",
            get_with(list_device_summaries::<S>, |op| {
                op.id("list_device_summaries")
                    .tag("devices")
                    .summary("List lightweight enrolled device summaries without secret decryption")
            }),
        )
        .api_route(
            "/api/v1/devices",
            get_with(list_devices::<S>, |op| {
                op.id("list_devices")
                    .tag("devices")
                    .summary("List enrolled devices")
            })
            .post_with(create_device::<S>, |op| {
                op.id("create_device")
                    .tag("devices")
                    .summary("Enroll a new device")
                    .response::<201, Json<DeviceDto>>()
            }),
        )
        .api_route(
            "/api/v1/devices/{id}",
            get_with(get_device::<S>, |op| {
                op.id("get_device")
                    .tag("devices")
                    .summary("Get a device by ID")
            })
            .put_with(update_device::<S>, |op| {
                op.id("update_device")
                    .tag("devices")
                    .summary("Update a device")
            })
            .delete_with(delete_device::<S>, |op| {
                op.id("delete_device")
                    .tag("devices")
                    .summary("Delete a device")
                    .response_with::<204, (), _>(|res| res.description("Device deleted"))
            }),
        )
        .api_route(
            "/api/v1/devices/{id}/rotate-subscription",
            post_with(rotate_device_subscription::<S>, |op| {
                op.id("rotate_device_subscription")
                    .tag("devices")
                    .summary("Rotate a device subscription URL token")
            }),
        )
        .api_route(
            "/api/v1/devices/{id}/rotate-credentials",
            post_with(rotate_device_credentials::<S>, |op| {
                op.id("rotate_device_credentials")
                    .tag("devices")
                    .summary("Rotate a device's Xray/Hysteria 2 credentials")
            }),
        )
        .api_route(
            "/api/v1/devices/{id}/preview",
            get_with(preview_device_config::<S>, |op| {
                op.id("preview_device_config")
                    .tag("devices")
                    .summary("Render a device's client configuration preview")
            }),
        )
        .api_route(
            "/api/v1/edges/reconcile",
            post_with(reconcile_edges::<S>, |op| {
                op.id("reconcile_edges")
                    .tag("edges")
                    .summary("Reconcile active devices across all configured edge targets")
            }),
        )
        .api_route(
            "/api/v1/client-formats",
            get_with(list_client_formats::<S>, |op| {
                op.id("list_client_formats")
                    .tag("formats")
                    .summary("List supported client configuration formats and capabilities")
            }),
        )
}

async fn get_nodes_overview<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
) -> ApiResult<Json<NodesOverviewDto>> {
    let overview = state.service().list_nodes_overview().await?;

    Ok(Json(overview.into()))
}

async fn refresh_nodes<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
) -> ApiResult<Json<NodesOverviewDto>> {
    let overview = state.service().refresh_nodes().await?;

    Ok(Json(overview.into()))
}

async fn list_nodes<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
) -> ApiResult<Json<Vec<NodeViewDto>>> {
    let nodes = state.service().list_node_views().await?;

    Ok(Json(nodes.into_iter().map(Into::into).collect()))
}

async fn get_node<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Path(path): Path<IdPath>,
) -> ApiResult<Json<NodeViewDto>> {
    let node = state.service().get_node(&path.id).await?;

    Ok(Json(node.into()))
}

async fn create_node<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Json(node): Json<NodeConfig>,
) -> ApiResult<(StatusCode, Json<NodeViewDto>)> {
    let created = state.service().create_manual_node(node).await?;

    Ok((StatusCode::CREATED, Json(created.into())))
}

async fn update_node<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Path(path): Path<IdPath>,
    Json(node): Json<NodeConfig>,
) -> ApiResult<Json<NodeViewDto>> {
    let updated = state.service().update_manual_node(&path.id, node).await?;

    Ok(Json(updated.into()))
}

async fn delete_node<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Path(path): Path<IdPath>,
) -> ApiResult<StatusCode> {
    state.service().delete_manual_node(&path.id).await?;

    Ok(StatusCode::NO_CONTENT)
}

async fn get_node_override<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Path(path): Path<NodeIdPath>,
) -> ApiResult<Json<NodeOverride>> {
    let ov = state.service().get_node_override(&path.node_id).await?;

    Ok(Json(ov))
}

async fn upsert_node_override<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Path(path): Path<NodeIdPath>,
    Json(input): Json<NodeOverrideInput>,
) -> ApiResult<Json<NodeViewDto>> {
    let updated = state
        .service()
        .save_node_override(&path.node_id, input.into_domain(path.node_id.clone()))
        .await?;

    Ok(Json(updated.into()))
}

async fn delete_node_override<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Path(path): Path<NodeIdPath>,
) -> ApiResult<StatusCode> {
    let _ = state.service().reset_node_override(&path.node_id).await?;

    Ok(StatusCode::NO_CONTENT)
}

async fn list_rule_sets<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
) -> ApiResult<Json<Vec<RuleSetDto>>> {
    let sets = state.service().list_rule_sets().await?;

    Ok(Json(sets.into_iter().map(Into::into).collect()))
}

async fn get_rule_set<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Path(path): Path<SlugPath>,
) -> ApiResult<Json<RuleSetDto>> {
    let set = state.service().get_rule_set(&path.slug).await?;

    Ok(Json(set.into()))
}

async fn upsert_rule_set<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Path(path): Path<SlugPath>,
    Json(input): Json<RuleSetInput>,
) -> ApiResult<Json<RuleSetDto>> {
    let spec = input.into_domain(path.slug)?;
    let saved = state.service().save_rule_set(spec).await?;

    Ok(Json(saved.into()))
}

async fn delete_rule_set<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Path(path): Path<SlugPath>,
) -> ApiResult<StatusCode> {
    state.service().delete_rule_set(&path.slug).await?;

    Ok(StatusCode::NO_CONTENT)
}

async fn sync_rule_set<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Path(path): Path<SlugPath>,
) -> ApiResult<Json<RuleSetDto>> {
    let synced = state.service().sync_rule_set(&path.slug).await?;

    Ok(Json(synced.into()))
}

async fn get_rule_set_entries<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Path(path): Path<SlugPath>,
    Query(query): Query<RuleSetEntriesQuery>,
) -> ApiResult<Json<RuleSetEntriesDto>> {
    let page = state
        .service()
        .rule_set_entries(&path.slug, query.q.as_deref(), query.offset, query.limit)
        .await?;

    Ok(Json(page.into()))
}

async fn get_compiled_rule_set<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Path(path): Path<SlugPath>,
    Query(query): Query<RuleSetCompiledQuery>,
) -> ApiResult<Json<CompiledRuleSetDto>> {
    let compiled = state
        .service()
        .compiled_rule_set_content(&path.slug, query.format)
        .await?;

    Ok(Json(compiled.into()))
}

async fn list_catalog_sources<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
) -> ApiResult<Json<Vec<CatalogSourceSpec>>> {
    Ok(Json(state.service().list_catalog_sources()))
}

async fn search_catalog_entries<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Query(query): Query<CatalogSearchQuery>,
) -> ApiResult<Json<Vec<CatalogEntry>>> {
    let entries = state
        .service()
        .search_catalog(query.source_id.as_deref(), query.q.as_deref(), query.limit)
        .await?;

    Ok(Json(entries))
}

async fn import_rules<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Json(input): Json<ImportRulesInput>,
) -> ApiResult<Json<ImportRulesDto>> {
    let imported = state
        .service()
        .import_rules(
            input.format,
            input.content.as_deref(),
            input.url.as_deref(),
            input.action,
        )
        .await?;

    Ok(Json(imported.into()))
}

async fn list_bundles<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
) -> ApiResult<Json<Vec<RuleBundleDto>>> {
    let bundles = state.service().list_bundles().await?;

    Ok(Json(bundles.into_iter().map(Into::into).collect()))
}

async fn get_bundle<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Path(path): Path<SlugPath>,
) -> ApiResult<Json<RuleBundleDto>> {
    let bundle = state.service().get_bundle(&path.slug).await?;

    Ok(Json(bundle.into()))
}

async fn upsert_bundle<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Path(path): Path<SlugPath>,
    Json(input): Json<RuleBundleInput>,
) -> ApiResult<Json<RuleBundleDto>> {
    let bundle = input.into_domain(path.slug)?;
    let saved = state.service().save_bundle(bundle).await?;

    Ok(Json(saved.into()))
}

async fn delete_bundle<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Path(path): Path<SlugPath>,
) -> ApiResult<StatusCode> {
    state.service().delete_bundle(&path.slug).await?;

    Ok(StatusCode::NO_CONTENT)
}

async fn list_device_summaries<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
) -> ApiResult<Json<Vec<DeviceSummaryDto>>> {
    let summaries = state.service().list_device_summaries().await?;

    Ok(Json(summaries))
}

async fn list_devices<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
) -> ApiResult<Json<Vec<DeviceDto>>> {
    let devices = state.service().list_devices().await?;

    Ok(Json(devices.into_iter().map(Into::into).collect()))
}

async fn create_device<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Json(input): Json<DeviceInput>,
) -> ApiResult<(StatusCode, Json<DeviceDto>)> {
    let created = state.service().create_device(input.into_domain()?).await?;

    Ok((StatusCode::CREATED, Json(created.into())))
}

async fn get_device<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Path(path): Path<IdPath>,
) -> ApiResult<Json<DeviceDto>> {
    let device = state.service().get_device(&path.id).await?;

    Ok(Json(device.into()))
}

async fn update_device<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Path(path): Path<IdPath>,
    Json(input): Json<DeviceInput>,
) -> ApiResult<Json<DeviceDto>> {
    let updated = state
        .service()
        .update_device(&path.id, input.into_domain()?)
        .await?;

    Ok(Json(updated.into()))
}

async fn delete_device<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Path(path): Path<IdPath>,
) -> ApiResult<StatusCode> {
    state.service().delete_device(&path.id).await?;

    Ok(StatusCode::NO_CONTENT)
}

async fn rotate_device_subscription<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Path(path): Path<IdPath>,
) -> ApiResult<Json<DeviceDto>> {
    let rotated = state.service().rotate_device_subscription(&path.id).await?;

    Ok(Json(rotated.into()))
}

async fn rotate_device_credentials<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Path(path): Path<IdPath>,
) -> ApiResult<Json<DeviceDto>> {
    let rotated = state.service().rotate_device_credentials(&path.id).await?;

    Ok(Json(rotated.into()))
}

async fn preview_device_config<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
    Path(path): Path<IdPath>,
    Query(query): Query<PreviewQuery>,
) -> ApiResult<Json<DevicePreviewDto>> {
    let preview = state
        .service()
        .preview_device_config(&path.id, query.format.as_deref())
        .await?;

    Ok(Json(preview))
}

async fn reconcile_edges<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
) -> ApiResult<Json<Vec<EdgeSyncStatus>>> {
    let statuses = state.service().reconcile_edges().await;

    Ok(Json(statuses))
}

async fn list_client_formats<S: ApiState>(
    _auth: BearerAuth,
    State(state): State<S>,
) -> ApiResult<Json<Vec<ClientFormatInfo>>> {
    Ok(Json(state.service().client_formats()))
}

#[cfg(test)]
mod test {
    use std::sync::Arc;

    use axum::body::Body;
    use axum::http::{Method, Request, StatusCode, header};
    use clients_core::ClientCatalog;
    use clients_happ::HappClient;
    use clients_mihomo::MihomoClient;
    use clients_singbox::SingBoxClient;
    use clients_uri::UriClient;
    use derive_where::derive_where;
    use edge_core::NoopEdgeDispatcher;
    use http_body_util::BodyExt;
    use nodes_api::ApiNodeSource;
    use nodes_core::CompositeNodeSource;
    use secrets_core::MemorySecrets;
    use serde_json::{Value, json};
    use service::BuhService;
    use store_memory::MemoryStore;
    use tower::ServiceExt;

    use crate::{ApiState, StateService, openapi_spec, router};

    const TEST_CLIENTS: ClientCatalog =
        ClientCatalog::new(&[&MihomoClient, &SingBoxClient, &HappClient, &UriClient]);

    type TestService<N> = BuhService<Arc<MemoryStore>, MemorySecrets, N, NoopEdgeDispatcher>;

    #[derive_where(Clone)]
    struct TestState<N>(Arc<TestService<N>>);

    impl<N> ApiState for TestState<N>
    where
        N: nodes_core::NodeSourceCatalog + Send + Sync + 'static,
    {
        type Store = Arc<MemoryStore>;
        type Cipher = MemorySecrets;
        type NodeSource = N;
        type EdgeDispatcher = NoopEdgeDispatcher;

        fn service(&self) -> &StateService<Self> {
            &self.0
        }
    }

    fn build_app() -> axum::Router {
        let store = Arc::new(MemoryStore::new());
        let secrets = MemorySecrets::default();
        let runtime = secrets.runtime.clone();
        let svc = BuhService::builder()
            .store(Arc::clone(&store))
            .cipher(secrets)
            .edge_dispatcher(NoopEdgeDispatcher)
            .node_source(CompositeNodeSource::new(vec![ApiNodeSource::new(store)]))
            .clients(TEST_CLIENTS)
            .secrets(runtime)
            .public_base_url("https://edge.example.com")
            .build();

        router(TestState(Arc::new(svc)))
    }

    fn build_readonly_app() -> axum::Router {
        let store = Arc::new(MemoryStore::new());
        let secrets = MemorySecrets::default();
        let runtime = secrets.runtime.clone();
        let svc = BuhService::builder()
            .store(store)
            .cipher(secrets)
            .edge_dispatcher(NoopEdgeDispatcher)
            .node_source(CompositeNodeSource::empty())
            .clients(TEST_CLIENTS)
            .secrets(runtime)
            .public_base_url("https://edge.example.com")
            .build();

        router(TestState(Arc::new(svc)))
    }

    async fn send_json(
        app: &axum::Router,
        method: Method,
        uri: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut req = Request::builder().method(method).uri(uri);

        if let Some(tok) = token {
            req = req.header(header::AUTHORIZATION, format!("Bearer {tok}"));
        }

        let body = match body {
            Some(val) => {
                req = req.header(header::CONTENT_TYPE, "application/json");
                Body::from(val.to_string())
            }
            None => Body::empty(),
        };

        let resp = app
            .clone()
            .oneshot(req.body(body).unwrap())
            .await
            .expect("oneshot");
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let json = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap_or(Value::Null)
        };

        (status, json)
    }

    #[tokio::test]
    async fn openapi_and_crud_lifecycle_work_end_to_end() {
        let app = build_app();
        let spec = openapi_spec();
        assert!(spec.paths.is_some());

        // Missing token is rejected with 401 across API routes and OpenAPI spec.
        let (status, _) = send_json(&app, Method::GET, "/api/v1/devices", None, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let (status, _) = send_json(&app, Method::GET, "/api/v1/openapi.json", None, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let (status, openapi_doc) = send_json(
            &app,
            Method::GET,
            "/api/v1/openapi.json",
            Some("dev-api-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(openapi_doc["paths"].is_object());

        // Client formats include all 4 targets.
        let (status, formats) = send_json(
            &app,
            Method::GET,
            "/api/v1/client-formats",
            Some("dev-api-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(formats.as_array().unwrap().len(), 4);

        // Create a manual node.
        let (status, _) = send_json(
            &app,
            Method::POST,
            "/api/v1/nodes",
            Some("dev-api-token"),
            Some(json!({
                "id": "primary",
                "code": "us",
                "label": "US Edge",
                "address": "203.0.113.10",
                "enabled": true,
                "xray": { "port": 443, "sni": "www.example.com", "fingerprint": "chrome" }
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);

        // Create an authored headless rule-set.
        let (status, rule_set) = send_json(
            &app,
            Method::PUT,
            "/api/v1/rule-sets/ads",
            Some("dev-api-token"),
            Some(json!({
                "name": "Ads",
                "description": "Ad domains",
                "source": {
                    "kind": "authored",
                    "rules_dsl": "domain-suffix:doubleclick.net\ndomain:ads.doubleclick.net"
                }
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(rule_set["status"]["compacted_count"], 1);

        // Create a bundle referencing @ads.
        let (status, bundle) = send_json(
            &app,
            Method::PUT,
            "/api/v1/bundles/default",
            Some("dev-api-token"),
            Some(json!({
                "name": "Default",
                "rules_dsl": "use ads\n\n@ads => reject\ndomain-suffix:openai.com => proxy"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(bundle["slug"], "default");

        // Create a device and preview in both default (mihomo) and override (sing-box / happ).
        let (status, device) = send_json(
            &app,
            Method::POST,
            "/api/v1/devices",
            Some("dev-api-token"),
            Some(json!({
                "name": "macbook",
                "client_format": "mihomo",
                "rules_dsl": "use default\n\n@default"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        let id = device["id"].as_str().unwrap();

        let (status, preview) = send_json(
            &app,
            Method::GET,
            &format!("/api/v1/devices/{id}/preview?format=sing-box"),
            Some("dev-api-token"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(preview["format_id"], "sing-box");
        assert!(preview["body"].as_str().unwrap().contains("openai.com"));

        // Read-only app forbids creating manual nodes.
        let ro_app = build_readonly_app();
        let (status, _) = send_json(
            &ro_app,
            Method::POST,
            "/api/v1/nodes",
            Some("dev-api-token"),
            Some(json!({
                "id": "blocked",
                "code": "de",
                "label": "Blocked",
                "address": "203.0.113.20",
                "enabled": true,
                "xray": { "port": 443, "sni": "www.example.com", "fingerprint": "chrome" }
            })),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn openapi_emits_garde_constraints_and_api_returns_structured_field_errors() {
        let spec_json = serde_json::to_value(openapi_spec()).expect("serialize openapi");
        let schemas = &spec_json["components"]["schemas"];

        let device_name = &schemas["DeviceInput"]["properties"]["name"];
        assert_eq!(device_name["minLength"], 1);
        assert_eq!(device_name["maxLength"], 48);
        assert_eq!(device_name["pattern"], "^[A-Za-z0-9._-]+$");

        let xray_port = &schemas["XrayEndpoint"]["properties"]["port"];
        assert_eq!(xray_port["minimum"], 1);

        let app = build_app();

        // Multi-field node validation returns structured field errors.
        let (status, body) = send_json(
            &app,
            Method::POST,
            "/api/v1/nodes",
            Some("dev-api-token"),
            Some(json!({
                "id": "bad id!",
                "code": "",
                "label": "Bad",
                "address": "",
                "enabled": true,
                "xray": { "port": 0, "sni": "", "fingerprint": "chrome" }
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(
            body["fields"]["id"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
        );
        assert!(
            body["fields"]["code"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
        );
        assert!(
            body["fields"]["address"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
        );
        assert!(
            body["fields"]["xray.port"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
        );
        assert!(
            body["fields"]["xray.sni"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
        );

        // Duplicate device name returns 409 with `fields.name` populated.
        let (status, _) = send_json(
            &app,
            Method::POST,
            "/api/v1/devices",
            Some("dev-api-token"),
            Some(json!({ "name": "dup-device" })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);

        let (status, conflict) = send_json(
            &app,
            Method::POST,
            "/api/v1/devices",
            Some("dev-api-token"),
            Some(json!({ "name": "dup-device" })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(
            conflict["fields"]["name"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
        );
    }
}
