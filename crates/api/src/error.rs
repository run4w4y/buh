use std::collections::BTreeMap;

use aide::OperationOutput;
use aide::generate::GenContext;
use aide::openapi::{Operation, Response as OpenApiResponse};
use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use domain::DomainError;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use service::ServiceError;
use store_core::StoreError;
use strum::IntoStaticStr;
use thiserror::Error;
use tracing::error;

pub type ApiResult<T> = Result<T, ApiError>;

/// Structured JSON error payload returned by `/api/v1` endpoints.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ErrorResponse {
    pub error: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Error, IntoStaticStr)]
#[strum(serialize_all = "snake_case")]
pub enum ApiError {
    #[error("{message}")]
    BadRequest {
        message: String,
        fields: BTreeMap<String, Vec<String>>,
    },

    #[error("missing or invalid bearer token")]
    Unauthorized,

    #[error("{0}")]
    Forbidden(String),

    #[error("{0}")]
    NotFound(String),

    #[error("{message}")]
    Conflict {
        message: String,
        fields: BTreeMap<String, Vec<String>>,
    },

    #[error("internal server error")]
    Internal(String),
}

impl ApiError {
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::BadRequest {
            message: message.into(),
            fields: BTreeMap::new(),
        }
    }

    pub fn validation(message: impl Into<String>, fields: BTreeMap<String, Vec<String>>) -> Self {
        Self::BadRequest {
            message: message.into(),
            fields,
        }
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::Conflict {
            message: message.into(),
            fields: BTreeMap::new(),
        }
    }

    fn status_code(&self) -> StatusCode {
        match self {
            Self::BadRequest { .. } => StatusCode::BAD_REQUEST,
            Self::Unauthorized => StatusCode::UNAUTHORIZED,
            Self::Forbidden(_) => StatusCode::FORBIDDEN,
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::Conflict { .. } => StatusCode::CONFLICT,
            Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    fn fields(&self) -> BTreeMap<String, Vec<String>> {
        match self {
            Self::BadRequest { fields, .. } | Self::Conflict { fields, .. } => fields.clone(),
            Self::Unauthorized | Self::Forbidden(_) | Self::NotFound(_) | Self::Internal(_) => {
                BTreeMap::new()
            }
        }
    }
}

impl From<ServiceError> for ApiError {
    fn from(err: ServiceError) -> Self {
        match err {
            ServiceError::Domain(
                err @ (DomainError::DuplicateNodeId(_) | DomainError::DuplicateDeviceName(_)),
            ) => Self::Conflict {
                fields: err.field_errors(),
                message: err.to_string(),
            },
            ServiceError::Domain(err) => Self::BadRequest {
                fields: err.field_errors(),
                message: err.to_string(),
            },
            ServiceError::Import(err) => Self::bad_request(err.to_string()),
            ServiceError::Catalog(err) => Self::bad_request(err.to_string()),
            ServiceError::Render(err) => Self::bad_request(err.to_string()),
            ServiceError::NotFound(msg) => Self::NotFound(msg),
            ServiceError::Forbidden(msg) => Self::Forbidden(msg),
            ServiceError::Conflict(msg) => Self::conflict(msg),
            ServiceError::Store(StoreError::Conflict(msg)) => Self::conflict(msg),
            other => {
                error!(error = %other, "unhandled service error in API");
                Self::Internal(other.to_string())
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = self.status_code();
        let error_code: &'static str = (&self).into();
        let fields = self.fields();
        let body = Json(ErrorResponse {
            error: error_code.to_owned(),
            message: self.to_string(),
            fields,
        });

        (status, body).into_response()
    }
}

impl OperationOutput for ApiError {
    type Inner = Json<ErrorResponse>;

    fn operation_response(
        ctx: &mut GenContext,
        operation: &mut Operation,
    ) -> Option<OpenApiResponse> {
        Json::<ErrorResponse>::operation_response(ctx, operation)
    }
}
