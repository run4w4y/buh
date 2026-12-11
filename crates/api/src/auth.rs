use aide::OperationInput;
use aide::generate::GenContext;
use aide::openapi::Operation;
use axum::extract::FromRequestParts;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;

use crate::{ApiError, ApiState};

pub const BEARER_SCHEME_NAME: &str = "bearer_auth";

/// Unforgeable request extension attached exclusively by [`crate::ApiClient::in_process`].
/// Allows unified in-process BFF calls to pass through the exact same Axum handlers
/// even when no external `api_token` is configured.
#[cfg(any(feature = "client", test))]
#[derive(Debug, Clone, Copy)]
pub(crate) struct InProcessAuth;

/// Extractor enforcing `Authorization: Bearer <token>` against `BuhService::verify_api_token`.
#[derive(Debug, Clone, Copy)]
pub struct BearerAuth;

impl<S> FromRequestParts<S> for BearerAuth
where
    S: ApiState,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        #[cfg(any(feature = "client", test))]
        if parts.extensions.get::<InProcessAuth>().is_some() {
            return Ok(Self);
        }

        let header = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .ok_or(ApiError::Unauthorized)?;

        let token = header
            .strip_prefix("Bearer ")
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .ok_or(ApiError::Unauthorized)?;

        if !state.service().verify_api_token(token) {
            return Err(ApiError::Unauthorized);
        }

        Ok(Self)
    }
}

impl OperationInput for BearerAuth {
    fn operation_input(_ctx: &mut GenContext, operation: &mut Operation) {
        operation.security.push(
            [(BEARER_SCHEME_NAME.to_owned(), Vec::new())]
                .into_iter()
                .collect(),
        );
    }
}
