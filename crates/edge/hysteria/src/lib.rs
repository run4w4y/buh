pub mod auth;

#[cfg(test)]
mod test;

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use bon::bon;
use edge_core::{ActiveDevice, EdgeControl, EdgeError, EdgeSyncReport};
use reqwest::header::AUTHORIZATION;
use secrecy::{ExposeSecret, SecretString};
use tracing::instrument;

pub use auth::{HysteriaAuthRequest, HysteriaAuthResponse};

/// Live HTTP client for Hysteria 2's Traffic Stats API (`GET /online`, `POST /kick`).
#[derive(Debug, Clone)]
pub struct HysteriaClient {
    api_addr: String,
    secret: SecretString,
    http: reqwest::Client,
}

#[bon]
impl HysteriaClient {
    #[builder]
    pub fn new(#[builder(into)] api_addr: String, secret: SecretString) -> Result<Self, EdgeError> {
        let normalized = api_addr.trim().trim_end_matches('/').to_owned();

        if !normalized.starts_with("http://") && !normalized.starts_with("https://") {
            return Err(EdgeError::InvalidEndpoint(api_addr));
        }

        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(8))
            .build()
            .map_err(|err| EdgeError::Transport(err.to_string()))?;

        Ok(Self {
            api_addr: normalized,
            secret,
            http,
        })
    }

    async fn list_online(&self) -> Result<HashMap<String, u64>, EdgeError> {
        let url = format!("{}/online", self.api_addr);

        let response = self
            .http
            .get(&url)
            .header(AUTHORIZATION, self.secret.expose_secret())
            .send()
            .await
            .map_err(|err| EdgeError::Transport(err.to_string()))?;

        let status = response.status();

        if !status.is_success() {
            return Err(EdgeError::Api(format!("GET /online returned {status}")));
        }

        response
            .json::<HashMap<String, u64>>()
            .await
            .map_err(|err| EdgeError::Api(format!("parse /online response: {err}")))
    }

    async fn kick(&self, ids: &[&str]) -> Result<(), EdgeError> {
        if ids.is_empty() {
            return Ok(());
        }

        let url = format!("{}/kick", self.api_addr);

        let response = self
            .http
            .post(&url)
            .header(AUTHORIZATION, self.secret.expose_secret())
            .json(ids)
            .send()
            .await
            .map_err(|err| EdgeError::Transport(err.to_string()))?;

        let status = response.status();

        if !status.is_success() {
            return Err(EdgeError::Api(format!("POST /kick returned {status}")));
        }

        Ok(())
    }
}

impl EdgeControl for HysteriaClient {
    fn id(&self) -> &'static str {
        "hysteria2"
    }

    fn label(&self) -> &'static str {
        "Hysteria 2"
    }

    #[instrument(skip(self, desired), fields(desired_users = desired.len()), err)]
    async fn reconcile(&self, desired: &[ActiveDevice]) -> Result<EdgeSyncReport, EdgeError> {
        let online_map = self.list_online().await?;

        let allowed: HashSet<&str> = desired.iter().map(|d| d.name.as_str()).collect();
        let mut stale: Vec<&str> = online_map
            .iter()
            .filter(|(id, count)| **count > 0 && !allowed.contains(id.as_str()))
            .map(|(id, _)| id.as_str())
            .collect();
        stale.sort_unstable();

        if !stale.is_empty() {
            self.kick(&stale).await?;
        }

        let online = online_map
            .iter()
            .filter(|(id, count)| **count > 0 && allowed.contains(id.as_str()))
            .count();

        let detail = if stale.is_empty() {
            format!("{online} online")
        } else {
            format!("{online} online, kicked {}", stale.len())
        };

        Ok(EdgeSyncReport {
            active_users: online,
            detail: Some(detail),
        })
    }

    #[instrument(skip(self), err)]
    async fn revoke(&self, device_names: &[&str]) -> Result<(), EdgeError> {
        self.kick(device_names).await
    }
}
