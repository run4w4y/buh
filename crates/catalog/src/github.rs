use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use bon::bon;
use domain::{
    CatalogEntry, CatalogSourceKind, CatalogSourceSpec, FeedFormat, GeoTag, GeoTagKind, RuleSetKind,
};
use moka::future::Cache;
use reqwest::Client;
use serde::Deserialize;

use crate::CatalogError;

const DEFAULT_GITHUB_API: &str = "https://api.github.com";
const DEFAULT_GITHUB_RAW: &str = "https://raw.githubusercontent.com";

#[derive(Debug, Deserialize)]
struct GitHubTreeResponse {
    tree: Vec<GitHubTreeItem>,
}

#[derive(Debug, Deserialize)]
struct GitHubTreeItem {
    path: String,
    #[serde(rename = "type")]
    item_type: String,
}

/// GitHub-backed catalog indexer supporting MetaCubeX, Loyalsoldier, and blackmatrix7 layouts.
pub struct GitHubCatalog {
    client: Client,
    api_base: String,
    raw_base: String,
    token: Option<String>,
    cache: Cache<String, Vec<CatalogEntry>>,
}

#[bon]
impl GitHubCatalog {
    #[builder]
    pub fn new(
        client: Client,
        #[builder(into, default = DEFAULT_GITHUB_API.to_owned())] api_base: String,
        #[builder(into, default = DEFAULT_GITHUB_RAW.to_owned())] raw_base: String,
        token: Option<String>,
    ) -> Self {
        let cache = Cache::builder()
            .max_capacity(64)
            .time_to_live(Duration::from_secs(900))
            .build();

        Self {
            client,
            api_base: api_base.trim_end_matches('/').to_owned(),
            raw_base: raw_base.trim_end_matches('/').to_owned(),
            token,
            cache,
        }
    }

    pub async fn list_entries(
        &self,
        source: &CatalogSourceSpec,
    ) -> Result<Vec<CatalogEntry>, CatalogError> {
        let key = format!("{}:{}:{}", source.repo, source.branch, source.path_prefix);

        self.cache
            .try_get_with(key, self.fetch_entries(source))
            .await
            .map_err(|err: Arc<CatalogError>| {
                Arc::try_unwrap(err)
                    .unwrap_or_else(|shared| CatalogError::Transport(shared.to_string()))
            })
    }

    async fn fetch_entries(
        &self,
        source: &CatalogSourceSpec,
    ) -> Result<Vec<CatalogEntry>, CatalogError> {
        let url = format!(
            "{}/repos/{}/git/trees/{}?recursive=1",
            self.api_base,
            source.repo.trim(),
            source.branch.trim()
        );

        let mut req = self
            .client
            .get(&url)
            .header("User-Agent", "buh-catalog/0.1")
            .header("Accept", "application/vnd.github+json");

        if let Some(token) = &self.token
            && !token.trim().is_empty()
        {
            req = req.bearer_auth(token.trim());
        }

        let resp = req
            .send()
            .await
            .map_err(|err| CatalogError::Transport(err.to_string()))?;

        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let message = resp.text().await.unwrap_or_default();
            return Err(CatalogError::Http { status, message });
        }

        let tree: GitHubTreeResponse = resp
            .json()
            .await
            .map_err(|err| CatalogError::Parse(err.to_string()))?;

        let blob_paths: Vec<&str> = tree
            .tree
            .iter()
            .filter(|item| item.item_type == "blob")
            .map(|item| item.path.as_str())
            .collect();

        let entries = match source.kind {
            CatalogSourceKind::Metacubex => index_metacubex(&self.raw_base, source, &blob_paths),
            CatalogSourceKind::Loyalsoldier => {
                index_loyalsoldier(&self.raw_base, source, &blob_paths)
            }
            CatalogSourceKind::Blackmatrix7 => {
                index_blackmatrix7(&self.raw_base, source, &blob_paths)
            }
        };

        Ok(entries)
    }
}

fn raw_url(raw_base: &str, source: &CatalogSourceSpec, path: &str) -> String {
    format!(
        "{}/{}/{}/{}",
        raw_base,
        source.repo.trim(),
        source.branch.trim(),
        path.trim_start_matches('/')
    )
}

fn index_metacubex(
    raw_base: &str,
    source: &CatalogSourceSpec,
    blob_paths: &[&str],
) -> Vec<CatalogEntry> {
    let prefix = source.path_prefix.trim_matches('/');
    let geosite_prefix = if prefix.is_empty() {
        "geosite/".to_owned()
    } else {
        format!("{prefix}/geosite/")
    };
    let geoip_prefix = if prefix.is_empty() {
        "geoip/".to_owned()
    } else {
        format!("{prefix}/geoip/")
    };

    let all_set: HashSet<&str> = blob_paths.iter().copied().collect();
    let mut seen_stems = HashSet::new();
    let mut entries = Vec::new();

    for &path in blob_paths {
        let Some(stem) = path
            .strip_suffix(".list")
            .or_else(|| path.strip_suffix(".yaml"))
        else {
            continue;
        };

        if !seen_stems.insert(stem) {
            continue;
        }

        let (category, kind, slug, geo_alias) =
            if let Some(name) = stem.strip_prefix(&geosite_prefix) {
                if name.contains('/') {
                    continue;
                }
                (
                    "geosite",
                    RuleSetKind::Domain,
                    format!("geosite-{}", sanitize_slug(name)),
                    Some(GeoTag {
                        kind: GeoTagKind::Geosite,
                        tag: name.to_owned(),
                    }),
                )
            } else if let Some(name) = stem.strip_prefix(&geoip_prefix) {
                if name.contains('/') {
                    continue;
                }
                (
                    "geoip",
                    RuleSetKind::IpCidr,
                    format!("geoip-{}", sanitize_slug(name)),
                    Some(GeoTag {
                        kind: GeoTagKind::Geoip,
                        tag: name.to_owned(),
                    }),
                )
            } else {
                continue;
            };

        let list_path = format!("{stem}.list");
        let yaml_path = format!("{stem}.yaml");
        let (feed_path, format) = if all_set.contains(list_path.as_str()) {
            (list_path, FeedFormat::PlainList)
        } else if all_set.contains(yaml_path.as_str()) {
            (yaml_path, FeedFormat::Mihomo)
        } else {
            continue;
        };

        entries.push(
            CatalogEntry::builder()
                .id(format!("{}:{feed_path}", source.id))
                .source_id(source.id.clone())
                .source_name(source.name.clone())
                .slug(slug)
                .category(category)
                .kind(kind)
                .format(format)
                .url(raw_url(raw_base, source, &feed_path))
                .maybe_geo_alias(geo_alias)
                .description(format!("MetaCubeX {category} rule-set ({feed_path})"))
                .build(),
        );
    }

    entries.sort_by(|a, b| a.slug.cmp(&b.slug));

    entries
}

fn index_loyalsoldier(
    raw_base: &str,
    source: &CatalogSourceSpec,
    blob_paths: &[&str],
) -> Vec<CatalogEntry> {
    let mut entries = Vec::new();

    for &path in blob_paths {
        if path.contains('/') {
            continue;
        }

        let Some(stem) = path.strip_suffix(".txt") else {
            continue;
        };

        let kind = if stem.ends_with("cidr") {
            RuleSetKind::IpCidr
        } else {
            RuleSetKind::Domain
        };

        entries.push(
            CatalogEntry::builder()
                .id(format!("{}:{path}", source.id))
                .source_id(source.id.clone())
                .source_name(source.name.clone())
                .slug(format!("loyalsoldier-{}", sanitize_slug(stem)))
                .category(if kind == RuleSetKind::IpCidr {
                    "ip-cidr"
                } else {
                    "domain"
                })
                .kind(kind)
                .format(FeedFormat::Mihomo)
                .url(raw_url(raw_base, source, path))
                .description(format!("Loyalsoldier YAML payload ({path})"))
                .build(),
        );
    }

    entries.sort_by(|a, b| a.slug.cmp(&b.slug));

    entries
}

fn index_blackmatrix7(
    raw_base: &str,
    source: &CatalogSourceSpec,
    blob_paths: &[&str],
) -> Vec<CatalogEntry> {
    let prefix = source.path_prefix.trim_matches('/');
    let prefix_slash = if prefix.is_empty() {
        String::new()
    } else {
        format!("{prefix}/")
    };

    let mut entries = Vec::new();

    for &path in blob_paths {
        let Some(rel) = path.strip_prefix(&prefix_slash) else {
            continue;
        };

        let Some((dir, file)) = rel.split_once('/') else {
            continue;
        };

        if file.contains('/') {
            continue;
        }

        let expected_yaml = format!("{dir}.yaml");
        if file != expected_yaml {
            continue;
        }

        let slug = sanitize_slug(dir);

        entries.push(
            CatalogEntry::builder()
                .id(format!("{}:{path}", source.id))
                .source_id(source.id.clone())
                .source_name(source.name.clone())
                .slug(format!("bm7-{slug}"))
                .category("service")
                .kind(RuleSetKind::Domain)
                .format(FeedFormat::Mihomo)
                .url(raw_url(raw_base, source, path))
                .description(format!("blackmatrix7 service rules for {dir}"))
                .build(),
        );
    }

    entries.sort_by(|a, b| a.slug.cmp(&b.slug));

    entries
}

pub fn sanitize_slug(raw: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len().min(48));
    let mut prev_hyphen = true;

    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            cleaned.push(ch.to_ascii_lowercase());
            prev_hyphen = false;
        } else if !prev_hyphen {
            cleaned.push('-');
            prev_hyphen = true;
        }

        if cleaned.len() >= 48 {
            break;
        }
    }

    let trimmed = cleaned.trim_end_matches('-');

    if trimmed.is_empty() {
        "imported-ruleset".to_owned()
    } else {
        trimmed.to_owned()
    }
}
