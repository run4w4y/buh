mod auth;
#[cfg(any(feature = "client", test))]
mod client;
pub mod dto;
mod error;
mod routes;
mod state;

use std::sync::Arc;

use aide::openapi::{OpenApi, SecurityScheme};
use aide::transform::TransformOpenApi;
use axum::routing::get;
use axum::{Extension, Json, Router};
use edge_core::NoopEdgeDispatcher;
use nodes_core::CompositeNodeSource;
use secrets_core::MemorySecrets;
use store_memory::MemoryStore;

#[cfg(any(feature = "client", test))]
pub use client::{ApiClient, ApiClientError, ApiClientResult};
pub use dto::{
    CompiledRuleSetDto, DeviceDto, DeviceInput, DevicePreviewDto, DeviceSummaryDto, ImportRulesDto,
    ImportRulesInput, NodeOverrideInput, NodeViewDto, NodesOverviewDto, RuleBundleDto,
    RuleBundleInput, RuleSetDto, RuleSetEntriesDto, RuleSetInput, RuleSetSourceDto,
};
pub use error::{ApiError, ApiResult, ErrorResponse};
pub use state::{ApiState, StateService};

use auth::{BEARER_SCHEME_NAME, BearerAuth};

fn configure_openapi(api: TransformOpenApi<'_>) -> TransformOpenApi<'_> {
    api.title("buh Control Plane API")
        .version(env!("CARGO_PKG_VERSION"))
        .summary("Versioned management API for edge nodes, rule sets, rule bundles, and devices")
        .security_scheme(
            BEARER_SCHEME_NAME,
            SecurityScheme::Http {
                scheme: "bearer".to_owned(),
                bearer_format: Some("token".to_owned()),
                description: Some("Static or Vault-backed API bearer token".to_owned()),
                extensions: Default::default(),
            },
        )
        .default_response_with::<Json<ErrorResponse>, _>(|res| {
            res.description("Structured API error")
        })
}

/// Builds the `/api/v1` router together with its authenticated `/api/v1/openapi.json` document.
pub fn router<S: ApiState>(state: S) -> Router {
    let mut api = OpenApi::default();

    routes::api_router::<S>()
        .finish_api_with(&mut api, configure_openapi)
        .route("/api/v1/openapi.json", get(serve_openapi))
        .layer(Extension(Arc::new(api)))
        .with_state(state)
}

async fn serve_openapi(
    _auth: BearerAuth,
    Extension(api): Extension<Arc<OpenApi>>,
) -> Json<OpenApi> {
    Json((*api).clone())
}

/// Generates the canonical OpenAPI 3.1 specification without needing a live runtime.
pub fn openapi_spec() -> OpenApi {
    let mut api = OpenApi::default();
    let _ = routes::api_router::<SchemaOnlyState>().finish_api_with(&mut api, configure_openapi);

    api
}

#[derive(Clone)]
struct SchemaOnlyState;

impl ApiState for SchemaOnlyState {
    type Store = MemoryStore;
    type Cipher = MemorySecrets;
    type NodeSource = CompositeNodeSource;
    type EdgeDispatcher = NoopEdgeDispatcher;

    fn service(&self) -> &StateService<Self> {
        unreachable!("schema-only state")
    }
}
