mod github;

#[cfg(test)]
mod test;

use std::time::Duration;

use backon::{ExponentialBuilder, Retryable};
use domain::{CatalogEntry, CatalogSourceSpec, default_catalog_sources};
use reqwest::header::{ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED, USER_AGENT};
use reqwest::{Client, StatusCode};
use thiserror::Error;
use tracing::warn;

pub use github::{GitHubCatalog, sanitize_slug};

const FETCH_RETRY_MIN_DELAY: Duration = Duration::from_millis(300);
const FETCH_RETRY_MAX_DELAY: Duration = Duration::from_secs(3);
const FETCH_RETRY_MAX_TIMES: usize = 2;

#[derive(Debug, Error)]
pub enum CatalogError {
    #[error("upstream returned HTTP {status}: {message}")]
    Http { status: u16, message: String },

    #[error("failed contacting rule catalog: {0}")]
    Transport(String),

    #[error("failed parsing rule catalog payload: {0}")]
    Parse(String),

    #[error("invalid URL `{0}` (only https:// URLs are permitted)")]
    InvalidUrl(String),
}

impl CatalogError {
    pub const fn is_retryable(&self) -> bool {
        match self {
            Self::Transport(_) => true,
            Self::Http { status, .. } => matches!(*status, 408 | 429 | 500..=599),
            Self::Parse(_) | Self::InvalidUrl(_) => false,
        }
    }
}

/// Optional HTTP conditional-request validators sent to upstream feed servers.
#[derive(Debug, Clone, Copy, Default)]
pub struct FetchCondition<'a> {
    pub etag: Option<&'a str>,
    pub last_modified: Option<&'a str>,
}

/// Outcome of a conditional HTTPS feed fetch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchOutcome {
    NotModified {
        etag: Option<String>,
        last_modified: Option<String>,
    },
    Modified {
        body: String,
        etag: Option<String>,
        last_modified: Option<String>,
    },
}

/// Community rule-list catalog browser and HTTPS feed fetcher.
pub struct CatalogClient {
    github: GitHubCatalog,
    http: Client,
    sources: Vec<CatalogSourceSpec>,
    allow_insecure_http: bool,
}

impl CatalogClient {
    pub fn new(github_token: Option<String>) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_else(|_| Client::new());

        Self {
            github: GitHubCatalog::builder()
                .client(http.clone())
                .maybe_token(github_token)
                .build(),
            http,
            sources: default_catalog_sources(),
            allow_insecure_http: false,
        }
    }

    pub fn with_github(
        github: GitHubCatalog,
        http: Client,
        sources: Vec<CatalogSourceSpec>,
    ) -> Self {
        Self {
            github,
            http,
            sources,
            allow_insecure_http: false,
        }
    }

    /// Permits plain `http://` feed URLs (intended for local integration/unit test servers).
    pub fn with_allow_insecure_http(mut self, allow: bool) -> Self {
        self.allow_insecure_http = allow;
        self
    }

    pub fn sources(&self) -> &[CatalogSourceSpec] {
        &self.sources
    }

    pub async fn search_entries(
        &self,
        source_id: Option<&str>,
        query: Option<&str>,
        limit: usize,
    ) -> Result<Vec<CatalogEntry>, CatalogError> {
        let query_lower = query
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(str::to_ascii_lowercase);
        let max_items = limit.clamp(1, 200);
        let mut results = Vec::new();
        let mut last_error: Option<CatalogError> = None;

        for source in &self.sources {
            if let Some(filter) = source_id
                && source.id != filter
            {
                continue;
            }

            match self.github.list_entries(source).await {
                Ok(entries) => {
                    for entry in entries {
                        if let Some(needle) = &query_lower {
                            let matches = entry.slug.to_ascii_lowercase().contains(needle)
                                || entry.category.to_ascii_lowercase().contains(needle)
                                || entry.description.to_ascii_lowercase().contains(needle)
                                || entry.source_name.to_ascii_lowercase().contains(needle);
                            if !matches {
                                continue;
                            }
                        }

                        results.push(entry);
                    }
                }
                Err(err) => {
                    warn!(source = %source.id, error = %err, "failed listing rule catalog source");
                    last_error = Some(err);
                }
            }
        }

        if results.is_empty()
            && let Some(err) = last_error
        {
            return Err(err);
        }

        results.sort_by(|a, b| {
            a.slug
                .cmp(&b.slug)
                .then_with(|| a.source_id.cmp(&b.source_id))
        });
        results.truncate(max_items);

        Ok(results)
    }

    /// Fetches a raw HTTPS feed body with conditional validators (`If-None-Match` /
    /// `If-Modified-Since`) and short exponential retries with jitter on transient errors.
    pub async fn fetch_text_conditional(
        &self,
        url: &str,
        cond: FetchCondition<'_>,
    ) -> Result<FetchOutcome, CatalogError> {
        let trimmed = url.trim();
        let allowed = trimmed.starts_with("https://")
            || (self.allow_insecure_http && trimmed.starts_with("http://"));

        if !allowed {
            return Err(CatalogError::InvalidUrl(trimmed.to_owned()));
        }

        let backoff = ExponentialBuilder::default()
            .with_min_delay(FETCH_RETRY_MIN_DELAY)
            .with_max_delay(FETCH_RETRY_MAX_DELAY)
            .with_max_times(FETCH_RETRY_MAX_TIMES)
            .with_jitter();

        (|| self.fetch_once(trimmed, cond))
            .retry(backoff)
            .when(CatalogError::is_retryable)
            .notify(|err, dur| {
                warn!(url = %trimmed, error = %err, delay_ms = dur.as_millis() as u64, "transient feed fetch failure; retrying");
            })
            .await
    }

    /// Fetches a raw HTTPS feed body unconditionally for one-shot import.
    pub async fn fetch_text(&self, url: &str) -> Result<String, CatalogError> {
        match self
            .fetch_text_conditional(url, FetchCondition::default())
            .await?
        {
            FetchOutcome::Modified { body, .. } => Ok(body),
            FetchOutcome::NotModified { .. } => Ok(String::new()),
        }
    }

    async fn fetch_once(
        &self,
        url: &str,
        cond: FetchCondition<'_>,
    ) -> Result<FetchOutcome, CatalogError> {
        let mut req = self.http.get(url).header(USER_AGENT, "buh-catalog/0.1");

        if let Some(etag) = cond.etag.map(str::trim).filter(|s| !s.is_empty()) {
            req = req.header(IF_NONE_MATCH, etag);
        }

        if let Some(lm) = cond.last_modified.map(str::trim).filter(|s| !s.is_empty()) {
            req = req.header(IF_MODIFIED_SINCE, lm);
        }

        let resp = req
            .send()
            .await
            .map_err(|err| CatalogError::Transport(err.to_string()))?;

        let etag = header_str(&resp, ETAG);
        let last_modified = header_str(&resp, LAST_MODIFIED);

        if resp.status() == StatusCode::NOT_MODIFIED {
            return Ok(FetchOutcome::NotModified {
                etag: etag.or_else(|| cond.etag.map(str::to_owned)),
                last_modified: last_modified.or_else(|| cond.last_modified.map(str::to_owned)),
            });
        }

        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let message = resp.text().await.unwrap_or_default();
            return Err(CatalogError::Http { status, message });
        }

        let body = resp
            .text()
            .await
            .map_err(|err| CatalogError::Transport(err.to_string()))?;

        Ok(FetchOutcome::Modified {
            body,
            etag,
            last_modified,
        })
    }
}

fn header_str(resp: &reqwest::Response, name: reqwest::header::HeaderName) -> Option<String> {
    resp.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}
