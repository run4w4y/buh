use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use clients_core::{RenderedFeed, RenderedProfile};
use edge_hysteria::{HysteriaAuthRequest, HysteriaAuthResponse};
use serde::Deserialize;
use service::SubscriptionResult;
use tower_http::trace::TraceLayer;
use tracing::{Span, info, warn};

use crate::runtime::{ApiContext, ServerRuntime};

#[derive(Debug, Deserialize)]
pub struct ProfileQuery {
    pub format: Option<String>,
}

/// Core control-plane public router: health/readiness probes, subscription endpoints,
/// optional Hysteria 2 callback, and versioned `/api/v1` REST API.
pub fn public_router(runtime: Arc<ServerRuntime>, expose_hy2_auth: bool) -> Router {
    let mut routes = Router::new()
        .route("/", get(plain_not_found))
        .route("/health", get(health))
        .route("/ready", get(ready))
        .route("/p/{token}", get(subscription_profile))
        .route("/r/{token}/{slug}", get(subscription_feed));

    if expose_hy2_auth {
        routes = routes.route("/internal/hy2/auth/{secret}", post(hysteria_http_auth));
    }

    routes
        .with_state(Arc::clone(&runtime))
        .merge(api::router(ApiContext(runtime)))
}

/// Dedicated internal HTTP router for Hysteria 2 live auth callbacks.
pub fn internal_router(runtime: Arc<ServerRuntime>) -> Router {
    Router::new()
        .route("/internal/hy2/auth/{secret}", post(hysteria_http_auth))
        .route("/health", get(health))
        .with_state(runtime)
        .layer(redacted_trace_layer())
}

/// HTTP tracing middleware that redacts subscription tokens and internal auth secrets from spans.
pub fn redacted_trace_layer() -> TraceLayer<
    tower_http::classify::SharedClassifier<tower_http::classify::ServerErrorsAsFailures>,
    impl Fn(&Request<Body>) -> Span + Clone,
> {
    TraceLayer::new_for_http().make_span_with(|request: &Request<Body>| {
        let safe_path = redact_sensitive_path(request.uri().path());
        tracing::info_span!(
            "http_request",
            method = %request.method(),
            path = %safe_path,
        )
    })
}

pub fn redact_sensitive_path(path: &str) -> String {
    if path.starts_with("/p/") {
        return "/p/[REDACTED]".to_owned();
    }

    if let Some(rest) = path.strip_prefix("/r/") {
        let suffix = rest.split_once('/').map_or("", |(_, slug)| slug);
        return format!("/r/[REDACTED]/{suffix}");
    }

    if path.starts_with("/internal/hy2/auth/") {
        return "/internal/hy2/auth/[REDACTED]".to_owned();
    }

    path.to_owned()
}

pub async fn plain_not_found() -> StatusCode {
    StatusCode::NOT_FOUND
}

pub async fn health() -> &'static str {
    "ok"
}

async fn ready(State(runtime): State<Arc<ServerRuntime>>) -> Response {
    match runtime.service.check_ready().await {
        Ok(()) => (StatusCode::OK, "ready").into_response(),
        Err(err) => {
            warn!(error = %err, "readiness check failed");
            (StatusCode::SERVICE_UNAVAILABLE, "not ready").into_response()
        }
    }
}

async fn subscription_profile(
    State(runtime): State<Arc<ServerRuntime>>,
    Path(token): Path<String>,
    Query(query): Query<ProfileQuery>,
    headers: HeaderMap,
) -> Response {
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");

    match runtime
        .service
        .serve_profile(&token, query.format.as_deref(), user_agent)
        .await
    {
        Ok(SubscriptionResult::Profile(rendered)) => build_profile_response(rendered),
        Ok(SubscriptionResult::Feed(feed)) => build_feed_response(feed),
        Ok(SubscriptionResult::NotModified { etag }) => build_not_modified_response(&etag),
        Ok(SubscriptionResult::Unavailable) => build_unavailable_response(),
        Ok(SubscriptionResult::NotFound) => StatusCode::NOT_FOUND.into_response(),
        Err(err) => {
            warn!(error = %err, "failed rendering client profile");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}

async fn subscription_feed(
    State(runtime): State<Arc<ServerRuntime>>,
    Path((token, slug_param)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let if_none_match = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok());

    match runtime
        .service
        .serve_feed(&token, &slug_param, user_agent, if_none_match)
        .await
    {
        Ok(SubscriptionResult::Feed(feed)) => build_feed_response(feed),
        Ok(SubscriptionResult::Profile(profile)) => build_profile_response(profile),
        Ok(SubscriptionResult::NotModified { etag }) => build_not_modified_response(&etag),
        Ok(SubscriptionResult::Unavailable) => build_unavailable_response(),
        Ok(SubscriptionResult::NotFound) => StatusCode::NOT_FOUND.into_response(),
        Err(err) => {
            warn!(feed = %slug_param, error = %err, "failed rendering rule-set feed");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}

async fn hysteria_http_auth(
    State(runtime): State<Arc<ServerRuntime>>,
    Path(secret): Path<String>,
    Json(payload): Json<HysteriaAuthRequest>,
) -> Response {
    if !runtime.service.verify_hysteria_secret(&secret) {
        warn!(addr = %payload.addr, "rejected Hysteria auth callback with invalid internal secret");
        return (
            StatusCode::FORBIDDEN,
            Json(HysteriaAuthResponse {
                ok: false,
                id: None,
            }),
        )
            .into_response();
    }

    match runtime.service.verify_hysteria_auth(&payload.auth).await {
        Some(device_name) => {
            info!(device = %device_name, "authenticated Hysteria 2 client");
            (
                StatusCode::OK,
                Json(HysteriaAuthResponse {
                    ok: true,
                    id: Some(device_name),
                }),
            )
                .into_response()
        }
        None => {
            warn!(addr = %payload.addr, "rejected Hysteria 2 client credentials");
            (
                StatusCode::FORBIDDEN,
                Json(HysteriaAuthResponse {
                    ok: false,
                    id: None,
                }),
            )
                .into_response()
        }
    }
}

fn build_profile_response(rendered: RenderedProfile) -> Response {
    let mut response = (StatusCode::OK, rendered.body).into_response();
    let headers = response.headers_mut();

    if let Ok(val) = HeaderValue::from_str(rendered.content_type) {
        headers.insert(header::CONTENT_TYPE, val);
    }

    if let Some(filename) = rendered.filename
        && let Ok(val) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
    {
        headers.insert(header::CONTENT_DISPOSITION, val);
    }

    apply_privacy_headers(headers);

    for entry in rendered.headers {
        if let (Ok(header_name), Ok(header_val)) = (
            HeaderName::from_bytes(entry.name.as_bytes()),
            HeaderValue::from_str(&entry.value),
        ) {
            headers.insert(header_name, header_val);
        }
    }

    response
}

fn build_feed_response(feed: RenderedFeed) -> Response {
    let mut response = (StatusCode::OK, feed.body).into_response();
    let headers = response.headers_mut();

    if let Ok(val) = HeaderValue::from_str(feed.content_type) {
        headers.insert(header::CONTENT_TYPE, val);
    }

    if let Some(etag) = feed.etag
        && let Ok(val) = HeaderValue::from_str(&etag)
    {
        headers.insert(header::ETAG, val);
    }

    apply_privacy_headers(headers);

    response
}

fn build_not_modified_response(etag: &str) -> Response {
    let mut response = StatusCode::NOT_MODIFIED.into_response();
    let headers = response.headers_mut();

    if let Ok(val) = HeaderValue::from_str(etag) {
        headers.insert(header::ETAG, val);
    }

    apply_privacy_headers(headers);

    response
}

fn build_unavailable_response() -> Response {
    let mut response = StatusCode::SERVICE_UNAVAILABLE.into_response();
    let headers = response.headers_mut();
    headers.insert(header::RETRY_AFTER, HeaderValue::from_static("30"));
    apply_privacy_headers(headers);

    response
}

fn apply_privacy_headers(headers: &mut HeaderMap) {
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
}

#[cfg(test)]
mod test {
    use super::redact_sensitive_path;

    #[test]
    fn redacts_tokens_and_secrets_from_http_span_paths() {
        assert_eq!(
            redact_sensitive_path("/p/secret-token-123"),
            "/p/[REDACTED]"
        );
        assert_eq!(
            redact_sensitive_path("/r/secret-token-123/ads.txt"),
            "/r/[REDACTED]/ads.txt"
        );
        assert_eq!(
            redact_sensitive_path("/internal/hy2/auth/super-secret"),
            "/internal/hy2/auth/[REDACTED]"
        );
        assert_eq!(redact_sensitive_path("/console"), "/console");
    }
}
