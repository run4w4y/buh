use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bon::Builder;
use moka::future::Cache;
use reqwest::{Certificate, Client, Method, RequestBuilder, Response, StatusCode};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use store_core::StoreError;

const TOKEN_REFRESH_INTERVAL: Duration = Duration::from_secs(20 * 60);

/// Connection settings for [`crate::ConsulStore`].
#[derive(Debug, Clone, Builder)]
pub struct ConsulConfig {
    #[builder(into)]
    pub address: String,
    #[builder(into, default = "buh".to_owned())]
    pub prefix: String,
    #[builder(into, default = "nomad-workloads".to_owned())]
    pub auth_method: String,
    pub jwt_file: Option<PathBuf>,
    pub static_token: Option<SecretString>,
    pub ca_file: Option<PathBuf>,
}

pub(crate) struct ConsulClient {
    address: String,
    auth_method: String,
    jwt_file: Option<PathBuf>,
    static_token: Option<SecretString>,
    ca_file: Option<PathBuf>,
    http: Client,
    cached_token: Cache<(), Option<SecretString>>,
}

impl ConsulClient {
    pub(crate) fn new(config: &ConsulConfig) -> Result<Self, StoreError> {
        let http = build_reqwest_client(config.ca_file.as_deref())?;
        let cached_token = Cache::builder()
            .max_capacity(1)
            .time_to_live(TOKEN_REFRESH_INTERVAL)
            .build();

        Ok(Self {
            address: config.address.trim_end_matches('/').to_owned(),
            auth_method: config.auth_method.clone(),
            jwt_file: config.jwt_file.clone(),
            static_token: config.static_token.clone(),
            ca_file: config.ca_file.clone(),
            http,
            cached_token,
        })
    }

    pub(crate) async fn send_with_auth_retry(
        &self,
        method: Method,
        path: &str,
        configure: impl Fn(RequestBuilder) -> RequestBuilder,
    ) -> Result<Response, StoreError> {
        let url = format!("{}{path}", self.address);
        let token = self.token(false).await?;
        let response = self
            .send_once(&method, &url, token.as_ref(), &configure)
            .await?;

        if matches!(
            response.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            let refreshed = self.token(true).await?;
            return self
                .send_once(&method, &url, refreshed.as_ref(), &configure)
                .await;
        }

        Ok(response)
    }

    pub(crate) async fn ping(&self) -> Result<(), StoreError> {
        let response = self
            .send_with_auth_retry(Method::GET, "/v1/status/leader", |req| req)
            .await?;

        if !response.status().is_success() {
            return Err(StoreError::Backend(format!(
                "GET /v1/status/leader returned {}",
                response.status()
            )));
        }

        let leader: String = response
            .json()
            .await
            .map_err(|err| StoreError::Backend(format!("parse leader response: {err}")))?;

        if leader.trim().is_empty() {
            return Err(StoreError::Backend(
                "Consul cluster has no leader".to_owned(),
            ));
        }

        Ok(())
    }

    async fn send_once(
        &self,
        method: &Method,
        url: &str,
        token: Option<&SecretString>,
        configure: &impl Fn(RequestBuilder) -> RequestBuilder,
    ) -> Result<Response, StoreError> {
        let mut req = self.http.request(method.clone(), url);

        if let Some(secret) = token {
            req = req.header("X-Consul-Token", secret.expose_secret());
        }

        configure(req)
            .send()
            .await
            .map_err(|err| StoreError::Backend(err.to_string()))
    }

    async fn token(&self, force_refresh: bool) -> Result<Option<SecretString>, StoreError> {
        if force_refresh {
            self.cached_token.invalidate(&()).await;
        }

        self.cached_token
            .try_get_with((), self.acquire_token())
            .await
            .map_err(|err: Arc<StoreError>| {
                Arc::try_unwrap(err).unwrap_or_else(|shared| StoreError::Auth(shared.to_string()))
            })
    }

    async fn acquire_token(&self) -> Result<Option<SecretString>, StoreError> {
        if let Some(jwt_path) = &self.jwt_file {
            let jwt = tokio::fs::read_to_string(jwt_path).await.map_err(|err| {
                StoreError::Auth(format!("reading {}: {err}", jwt_path.display()))
            })?;
            let jwt = jwt.trim();

            if !jwt.is_empty() {
                let token = self.login_with_jwt(jwt).await?;
                return Ok(Some(SecretString::from(token)));
            }
        }

        if let Some(static_token) = &self.static_token {
            let trimmed = static_token.expose_secret().trim();

            if !trimmed.is_empty() {
                return Ok(Some(SecretString::from(trimmed.to_owned())));
            }
        }

        if self.ca_file.is_some() {
            return Err(StoreError::Auth(
                "neither Consul JWT file nor static token provided".to_owned(),
            ));
        }

        Ok(None)
    }

    async fn login_with_jwt(&self, jwt: &str) -> Result<String, StoreError> {
        #[derive(Serialize)]
        #[serde(rename_all = "PascalCase")]
        struct LoginBody<'a> {
            auth_method: &'a str,
            bearer_token: &'a str,
        }

        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct LoginResponse {
            secret_id: String,
        }

        let url = format!("{}/v1/acl/login", self.address);

        let response = self
            .http
            .post(&url)
            .json(&LoginBody {
                auth_method: &self.auth_method,
                bearer_token: jwt,
            })
            .send()
            .await
            .map_err(|err| StoreError::Auth(format!("POST /v1/acl/login failed: {err}")))?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();

            return Err(StoreError::Auth(format!(
                "Consul ACL login returned {status}: {body}"
            )));
        }

        let parsed: LoginResponse = response
            .json()
            .await
            .map_err(|err| StoreError::Auth(format!("invalid ACL login JSON: {err}")))?;

        Ok(parsed.secret_id)
    }
}

fn build_reqwest_client(ca_file: Option<&Path>) -> Result<Client, StoreError> {
    let mut builder = Client::builder().timeout(Duration::from_secs(10));

    if let Some(path) = ca_file {
        let pem = fs::read(path)
            .map_err(|err| StoreError::Tls(format!("reading CA {}: {err}", path.display())))?;
        let cert = Certificate::from_pem(&pem)
            .map_err(|err| StoreError::Tls(format!("parsing CA {}: {err}", path.display())))?;

        builder = builder.add_root_certificate(cert);
    }

    builder
        .build()
        .map_err(|err| StoreError::Tls(format!("building Consul HTTP client: {err}")))
}
