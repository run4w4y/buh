use dioxus::prelude::*;
use domain::{CatalogEntry, CatalogSourceSpec, CompiledRuleSetFormat, RuleSetSpec, RuleSetView};
use serde::{Deserialize, Serialize};

#[cfg(feature = "server")]
use api::RuleSetInput;

#[cfg(feature = "server")]
use crate::session::{authenticated_context, csrf_context, map_api_err, map_err};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompiledRuleSetData {
    pub slug: String,
    pub format: CompiledRuleSetFormat,
    pub content_type: String,
    pub filename: String,
    pub content_sha256: Option<String>,
    pub raw_count: usize,
    pub compacted_count: usize,
    pub synced: bool,
    pub stale: bool,
    pub last_synced_at: Option<String>,
    pub content: String,
}

#[server]
pub async fn list_rule_sets() -> Result<Vec<RuleSetView>, ServerFnError> {
    let ctx = authenticated_context().await?;
    let dtos = ctx.api.list_rule_sets().await.map_err(map_err)?;

    dtos.into_iter()
        .map(|dto| RuleSetView::try_from(dto).map_err(map_err))
        .collect()
}

#[server]
pub async fn save_rule_set(
    csrf_token: String,
    spec: RuleSetSpec,
) -> Result<RuleSetView, ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;
    let slug = spec.slug.clone();
    let dto = ctx
        .api
        .upsert_rule_set(&slug, &RuleSetInput::from(&spec))
        .await
        .map_err(map_api_err)?;

    RuleSetView::try_from(dto).map_err(map_err)
}

#[server]
pub async fn delete_rule_set(csrf_token: String, slug: String) -> Result<(), ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;

    ctx.api.delete_rule_set(&slug).await.map_err(map_err)
}

#[server]
pub async fn sync_rule_set(csrf_token: String, slug: String) -> Result<RuleSetView, ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;
    let dto = ctx.api.sync_rule_set(&slug).await.map_err(map_err)?;

    RuleSetView::try_from(dto).map_err(map_err)
}

#[server]
pub async fn get_compiled_rule_set(
    slug: String,
    format: CompiledRuleSetFormat,
) -> Result<CompiledRuleSetData, ServerFnError> {
    let ctx = authenticated_context().await?;
    let dto = ctx
        .api
        .get_compiled_rule_set(&slug, format)
        .await
        .map_err(map_err)?;

    Ok(CompiledRuleSetData {
        slug: dto.slug,
        format: dto.format,
        content_type: dto.content_type,
        filename: dto.filename,
        content_sha256: dto.content_sha256,
        raw_count: dto.raw_count,
        compacted_count: dto.compacted_count,
        synced: dto.synced,
        stale: dto.stale,
        last_synced_at: dto.last_synced_at,
        content: dto.content,
    })
}

#[server]
pub async fn list_catalog_sources() -> Result<Vec<CatalogSourceSpec>, ServerFnError> {
    let ctx = authenticated_context().await?;

    ctx.api.list_catalog_sources().await.map_err(map_err)
}

#[server]
pub async fn search_catalog_entries(
    source_id: Option<String>,
    query: Option<String>,
    limit: usize,
) -> Result<Vec<CatalogEntry>, ServerFnError> {
    let ctx = authenticated_context().await?;

    ctx.api
        .search_catalog_entries(source_id.as_deref(), query.as_deref(), limit)
        .await
        .map_err(map_err)
}
