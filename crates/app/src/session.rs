use std::fmt::Display;
use std::sync::Arc;

use api::ApiClientError;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::Utc;
use cookie::{Cookie, CookieJar, SameSite, time::Duration};
use dioxus::fullstack::FullstackContext;
use dioxus::prelude::ServerFnError;
use dioxus::server::axum::Extension;
use dioxus::server::axum::http::{HeaderMap, HeaderValue, header};
use domain::FieldErrors;
use rand::RngCore;
use secrets_core::constant_time_eq;
use serde::{Deserialize, Serialize};

use crate::context::AppContext;

const SESSION_COOKIE: &str = "buh_session";
const SESSION_TTL_SECS: i64 = 12 * 60 * 60;

pub fn map_err(err: impl Display) -> ServerFnError {
    ServerFnError::new(err.to_string())
}

pub fn map_api_err(err: ApiClientError) -> ServerFnError {
    match err {
        ApiClientError::Api {
            status,
            message,
            fields,
            ..
        } => {
            let details = (!fields.is_empty()).then(|| {
                serde_json::to_value(FieldErrors {
                    fields,
                    root: Vec::new(),
                })
                .ok()
            });

            ServerFnError::ServerError {
                message,
                code: status.as_u16(),
                details: details.flatten(),
            }
        }
        other => ServerFnError::new(other.to_string()),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionClaims {
    pub username: String,
    pub csrf: String,
    pub exp: i64,
}

pub async fn extract_context() -> Result<Arc<AppContext>, ServerFnError> {
    let Extension(ctx): Extension<Arc<AppContext>> = FullstackContext::extract().await?;

    Ok(ctx)
}

pub async fn current_session(ctx: &AppContext) -> Result<Option<SessionClaims>, ServerFnError> {
    let headers: HeaderMap = FullstackContext::extract().await?;

    Ok(read_session_from_headers(&headers, ctx))
}

pub async fn authenticated_context() -> Result<Arc<AppContext>, ServerFnError> {
    let ctx = extract_context().await?;
    let _ = require_session(&ctx).await?;

    Ok(ctx)
}

pub async fn csrf_context(token: &str) -> Result<Arc<AppContext>, ServerFnError> {
    let ctx = extract_context().await?;
    let _ = require_csrf(&ctx, token).await?;

    Ok(ctx)
}

async fn require_session(ctx: &AppContext) -> Result<SessionClaims, ServerFnError> {
    current_session(ctx)
        .await?
        .ok_or_else(|| ServerFnError::new("Unauthorized"))
}

async fn require_csrf(ctx: &AppContext, token: &str) -> Result<SessionClaims, ServerFnError> {
    let session = require_session(ctx).await?;

    if !constant_time_eq(&session.csrf, token) {
        return Err(ServerFnError::new("Invalid CSRF token"));
    }

    Ok(session)
}

pub async fn client_ip() -> String {
    let Ok(headers): Result<HeaderMap, _> = FullstackContext::extract().await else {
        return "unknown".to_owned();
    };

    for name in ["cf-connecting-ip", "x-forwarded-for", "x-real-ip"] {
        if let Some(val) = headers.get(name).and_then(|v| v.to_str().ok())
            && let Some(first) = val.split(',').next()
            && !first.trim().is_empty()
        {
            return first.trim().to_owned();
        }
    }

    "unknown".to_owned()
}

pub fn issue_session(ctx: &AppContext, username: &str) -> Result<SessionClaims, ServerFnError> {
    let mut csrf_bytes = [0u8; 24];
    rand::rng().fill_bytes(&mut csrf_bytes);

    let claims = SessionClaims {
        username: username.to_owned(),
        csrf: URL_SAFE_NO_PAD.encode(csrf_bytes),
        exp: Utc::now().timestamp() + SESSION_TTL_SECS,
    };

    let payload = serde_json::to_string(&claims)
        .map_err(|err| ServerFnError::new(format!("session encode failed: {err}")))?;

    let cookie = Cookie::build((SESSION_COOKIE, payload))
        .path("/")
        .http_only(true)
        .secure(ctx.cookie_secure)
        .same_site(SameSite::Strict)
        .max_age(Duration::seconds(SESSION_TTL_SECS))
        .build();

    let mut jar = CookieJar::new();
    jar.private_mut(&ctx.cookie_key).add(cookie);

    commit_jar_deltas(&jar)?;

    Ok(claims)
}

pub fn clear_session(ctx: &AppContext) -> Result<(), ServerFnError> {
    let removal = Cookie::build((SESSION_COOKIE, ""))
        .path("/")
        .http_only(true)
        .secure(ctx.cookie_secure)
        .same_site(SameSite::Strict)
        .max_age(Duration::ZERO)
        .build();

    let mut jar = CookieJar::new();
    jar.add(removal);

    commit_jar_deltas(&jar)
}

fn read_session_from_headers(headers: &HeaderMap, ctx: &AppContext) -> Option<SessionClaims> {
    let mut jar = CookieJar::new();

    for value in headers.get_all(header::COOKIE) {
        let Ok(raw) = value.to_str() else {
            continue;
        };

        for parsed in Cookie::split_parse_encoded(raw).flatten() {
            jar.add_original(parsed.into_owned());
        }
    }

    let decrypted = jar.private(&ctx.cookie_key).get(SESSION_COOKIE)?;
    let claims: SessionClaims = serde_json::from_str(decrypted.value()).ok()?;

    if Utc::now().timestamp() > claims.exp {
        return None;
    }

    Some(claims)
}

fn commit_jar_deltas(jar: &CookieJar) -> Result<(), ServerFnError> {
    let fctx = FullstackContext::current()
        .ok_or_else(|| ServerFnError::new("missing fullstack request context"))?;

    for cookie in jar.delta() {
        let value = HeaderValue::from_str(&cookie.encoded().to_string())
            .map_err(|err| ServerFnError::new(format!("invalid Set-Cookie header: {err}")))?;
        fctx.add_response_header(header::SET_COOKIE, value);
    }

    Ok(())
}
