use dioxus::prelude::*;
use domain::{FeedFormat, RouteAction, RuleBundle};

#[cfg(feature = "server")]
use api::{ImportRulesInput, RuleBundleInput};

use crate::ui::state::ImportedDslPayload;

#[cfg(feature = "server")]
use crate::session::{authenticated_context, csrf_context, map_api_err, map_err};

#[server]
pub async fn list_bundles() -> Result<Vec<RuleBundle>, ServerFnError> {
    let ctx = authenticated_context().await?;
    let dtos = ctx.api.list_bundles().await.map_err(map_err)?;

    dtos.into_iter()
        .map(|dto| RuleBundle::try_from(dto).map_err(map_err))
        .collect()
}

#[server]
pub async fn save_bundle(
    csrf_token: String,
    bundle: RuleBundle,
) -> Result<RuleBundle, ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;
    let slug = bundle.slug.clone();
    let dto = ctx
        .api
        .upsert_bundle(&slug, &RuleBundleInput::from(&bundle))
        .await
        .map_err(map_api_err)?;

    RuleBundle::try_from(dto).map_err(map_err)
}

#[server]
pub async fn delete_bundle(csrf_token: String, slug: String) -> Result<(), ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;

    ctx.api.delete_bundle(&slug).await.map_err(map_api_err)
}

#[server]
pub async fn import_rules_url(
    csrf_token: String,
    url: String,
    format: FeedFormat,
    action: RouteAction,
) -> Result<ImportedDslPayload, ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;
    let dto = ctx
        .api
        .import_rules(&ImportRulesInput {
            format,
            content: None,
            url: Some(url),
            action: Some(action),
        })
        .await
        .map_err(map_api_err)?;

    Ok(ImportedDslPayload {
        dsl: dto.dsl,
        raw_count: dto.raw_count,
        compacted_count: dto.compacted_count,
        diagnostics: dto.diagnostics,
    })
}

#[server]
pub async fn import_rules_text(
    csrf_token: String,
    content: String,
    format: FeedFormat,
    action: RouteAction,
) -> Result<ImportedDslPayload, ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;
    let dto = ctx
        .api
        .import_rules(&ImportRulesInput {
            format,
            content: Some(content),
            url: None,
            action: Some(action),
        })
        .await
        .map_err(map_api_err)?;

    Ok(ImportedDslPayload {
        dsl: dto.dsl,
        raw_count: dto.raw_count,
        compacted_count: dto.compacted_count,
        diagnostics: dto.diagnostics,
    })
}
