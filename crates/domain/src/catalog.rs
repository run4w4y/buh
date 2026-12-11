use bon::Builder;
use serde::{Deserialize, Serialize};
use strum::{
    AsRefStr, Display as StrumDisplay, EnumMessage, EnumString, IntoStaticStr, VariantArray,
};

use crate::{FeedFormat, GeoTag, RuleSetKind};

/// Upstream community catalog layout kind used for discovery.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    StrumDisplay,
    EnumString,
    EnumMessage,
    IntoStaticStr,
    VariantArray,
    AsRefStr,
)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum CatalogSourceKind {
    #[default]
    #[strum(message = "MetaCubeX (meta-rules-dat)")]
    Metacubex,
    #[strum(message = "Loyalsoldier (clash-rules)")]
    Loyalsoldier,
    #[strum(message = "blackmatrix7 (ios_rule_script)")]
    Blackmatrix7,
}

/// Built-in community catalog repository descriptor used by the discovery browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CatalogSourceSpec {
    #[builder(into)]
    pub id: String,
    #[builder(into)]
    pub name: String,
    pub kind: CatalogSourceKind,
    #[builder(into)]
    pub repo: String,
    #[builder(into)]
    pub branch: String,
    #[builder(into, default)]
    pub path_prefix: String,
}

/// Discoverable upstream rule-list entry returned by the community catalog browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CatalogEntry {
    #[builder(into)]
    pub id: String,
    #[builder(into)]
    pub source_id: String,
    #[builder(into)]
    pub source_name: String,
    #[builder(into)]
    pub slug: String,
    #[builder(into)]
    pub category: String,
    pub kind: RuleSetKind,
    pub format: FeedFormat,
    #[builder(into)]
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geo_alias: Option<GeoTag>,
    #[builder(into)]
    pub description: String,
}

/// Built-in community rule catalogs available for browsing and creating synced rule-sets.
pub fn default_catalog_sources() -> Vec<CatalogSourceSpec> {
    vec![
        CatalogSourceSpec::builder()
            .id("metacubex-geo")
            .name("MetaCubeX GeoSite & GeoIP")
            .kind(CatalogSourceKind::Metacubex)
            .repo("MetaCubeX/meta-rules-dat")
            .branch("meta")
            .path_prefix("geo")
            .build(),
        CatalogSourceSpec::builder()
            .id("loyalsoldier-clash")
            .name("Loyalsoldier Rules")
            .kind(CatalogSourceKind::Loyalsoldier)
            .repo("Loyalsoldier/clash-rules")
            .branch("release")
            .build(),
        CatalogSourceSpec::builder()
            .id("blackmatrix7-services")
            .name("blackmatrix7 Service Rules")
            .kind(CatalogSourceKind::Blackmatrix7)
            .repo("blackmatrix7/ios_rule_script")
            .branch("master")
            .path_prefix("rule/Clash")
            .build(),
    ]
}
