use std::collections::BTreeSet;
use std::fmt::{Display, Formatter, Result as FmtResult};
use std::num::IntErrorKind;
use std::str::FromStr;

use bon::Builder;
use garde::Validate;
use ipnet::IpNet;
use serde::{Deserialize, Serialize};
use serde_with::{DeserializeFromStr, DisplayFromStr, SerializeDisplay, serde_as};
use strum::{
    AsRefStr, Display as StrumDisplay, EnumMessage, EnumString, IntoStaticStr, VariantArray,
};
use thiserror::Error;

use crate::MatcherOption;
use crate::validate::{http_scheme, not_whitespace_only, rule_set_items_rule, slug_chars};

pub const DEFAULT_REFRESH_INTERVAL_SECS: u64 = 86_400;

fn default_refresh_interval_secs() -> u64 {
    DEFAULT_REFRESH_INTERVAL_SECS
}

/// Renderer-agnostic routing action.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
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
pub enum RouteAction {
    #[default]
    #[strum(message = "Proxy")]
    Proxy,
    #[strum(message = "Direct")]
    Direct,
    #[strum(message = "Reject")]
    Reject,
}

impl RouteAction {
    /// Formats all valid routing actions as a human-readable choice list,
    /// optionally prefixed (for example `""` or `"=> "`).
    pub fn choices_text(prefix: &str) -> String {
        let items: Vec<String> = Self::VARIANTS
            .iter()
            .map(|action| format!("`{prefix}{}`", action.as_ref()))
            .collect();

        match items.as_slice() {
            [only] => only.clone(),
            [a, b] => format!("{a} or {b}"),
            [head @ .., last] => format!("{}, or {last}", head.join(", ")),
            [] => String::new(),
        }
    }
}

/// Layer-4 transport protocol matcher.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    StrumDisplay,
    EnumString,
    VariantArray,
    AsRefStr,
)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum TransportProtocol {
    Tcp,
    Udp,
}

/// Hint for parsing plain-text upstream rule lists.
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
    VariantArray,
    AsRefStr,
)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum RuleSetKind {
    #[default]
    Domain,
    IpCidr,
}

/// Geo database namespace for compact client-native references (such as Happ `geosite:` / `geoip:`).
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    StrumDisplay,
    EnumString,
    AsRefStr,
)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum GeoTagKind {
    Geosite,
    Geoip,
}

/// Canonical geo tag attached to a synced rule-set when it corresponds to a standard
/// community `geosite:<tag>` or `geoip:<tag>` dataset.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Builder, Validate)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GeoTag {
    #[garde(skip)]
    pub kind: GeoTagKind,
    #[builder(into)]
    #[garde(length(chars, min = 1), custom(not_whitespace_only))]
    pub tag: String,
}

impl Display for GeoTag {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        write!(f, "{}:{}", self.kind, self.tag)
    }
}

/// Parser dialect hint for synced external rule-sets.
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
pub enum FeedFormat {
    #[default]
    #[strum(message = "Auto-detect")]
    Auto,
    #[strum(message = "Mihomo / Clash")]
    Mihomo,
    #[strum(message = "sing-box JSON")]
    SingBox,
    #[strum(message = "Happ routing")]
    Happ,
    #[strum(message = "Plain domain/CIDR list")]
    PlainList,
}

/// Logical slug or local file path referenced by a `use` declaration.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "kebab-case")]
pub enum ImportTarget {
    Slug(String),
    Path(String),
}

impl ImportTarget {
    pub fn display_name(&self) -> &str {
        match self {
            Self::Slug(slug) | Self::Path(slug) => slug,
        }
    }
}

/// Pure binding declaration (`use <slug | "path"> [as <alias>]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UseDecl {
    pub target: ImportTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
}

impl UseDecl {
    /// Returns the local symbol name bound by this `use` declaration, if derivable.
    pub fn bound_name(&self) -> Option<&str> {
        if let Some(alias) = &self.alias {
            return Some(alias.as_str());
        }

        match &self.target {
            ImportTarget::Slug(slug) => Some(slug.as_str()),
            ImportTarget::Path(path) => path
                .rsplit(['/', '\\'])
                .next()
                .and_then(|file| file.strip_suffix(".buh").or(Some(file)))
                .filter(|name| !name.is_empty()),
        }
    }
}

/// Single top-level statement in a `.buh` routing bundle or device custom-rules policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum BundleItem {
    Use(UseDecl),
    Include { name: String },
    Rule(Rule),
}

/// Single top-level statement in an authored headless `.buh` rule-set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum RuleSetItem {
    Use(UseDecl),
    Matcher(RuleMatcher),
}

/// Origin of a global headless [`RuleSetSpec`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum RuleSetSource {
    /// Headless `.buh` matchers authored directly in `buh` or Terraform.
    Authored {
        #[serde(default)]
        #[garde(custom(rule_set_items_rule))]
        items: Vec<RuleSetItem>,
    },
    /// Upstream HTTPS feed fetched, parsed, compacted, and cached server-side.
    Synced {
        #[garde(url, custom(http_scheme))]
        url: String,
        #[serde(default)]
        #[garde(skip)]
        format: FeedFormat,
        #[serde(default = "default_refresh_interval_secs")]
        #[garde(range(min = 1))]
        refresh_interval_secs: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[garde(dive)]
        geo_alias: Option<GeoTag>,
    },
}

/// Global named headless matcher set referenced via `@<slug>` from any bundle or device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder, Validate)]
pub struct RuleSetSpec {
    #[builder(into)]
    #[garde(length(min = 1, max = 48), custom(slug_chars))]
    pub slug: String,
    #[builder(into)]
    #[garde(length(chars, min = 1), custom(not_whitespace_only))]
    pub name: String,
    #[builder(into, default)]
    #[garde(skip)]
    pub description: String,
    #[garde(dive)]
    pub source: RuleSetSource,
}

/// Output dialect when inspecting a compiled rule-set's full contents.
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
pub enum CompiledRuleSetFormat {
    #[default]
    #[strum(message = "Canonical (.buh)")]
    Buh,
    #[strum(message = "Mihomo (.txt)")]
    Mihomo,
    #[strum(message = "sing-box (.json)")]
    SingBox,
}

/// Runtime sync & compaction telemetry for a [`RuleSetSpec`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default, Builder)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RuleSetStatus {
    pub synced: bool,
    #[serde(default)]
    #[builder(default)]
    pub stale: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    pub last_synced_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    pub last_attempt_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    pub next_sync_at: Option<String>,
    #[serde(default)]
    #[builder(default)]
    pub consecutive_failures: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    pub content_sha256: Option<String>,
    pub raw_count: usize,
    pub compacted_count: usize,
    pub domain_count: usize,
    pub ip_cidr_count: usize,
    pub other_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[builder(into)]
    pub last_error: Option<String>,
}

/// Combined spec + live indexing status returned to the console and API.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Builder)]
pub struct RuleSetView {
    #[serde(flatten)]
    pub spec: RuleSetSpec,
    #[builder(default)]
    pub status: RuleSetStatus,
}

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum PortParseError {
    #[error("port must be between 1 and 65535 (got 0)")]
    Zero,

    #[error("port `{0}` exceeds maximum 65535")]
    OutOfRange(String),

    #[error("port range `{start}-{end}` is reversed (start must be <= end)")]
    ReversedRange { start: u16, end: u16 },

    #[error("invalid port `{0}` (expected 1..=65535 or start-end)")]
    Invalid(String),
}

/// Single TCP/UDP port or inclusive port range (`start-end`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, SerializeDisplay, DeserializeFromStr)]
pub enum PortSpec {
    Single(u16),
    Range { start: u16, end: u16 },
}

impl PortSpec {
    pub const fn start(self) -> u16 {
        match self {
            Self::Single(port) => port,
            Self::Range { start, .. } => start,
        }
    }

    pub const fn end(self) -> u16 {
        match self {
            Self::Single(port) => port,
            Self::Range { end, .. } => end,
        }
    }
}

impl Display for PortSpec {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        match *self {
            Self::Single(port) => write!(f, "{port}"),
            Self::Range { start, end } => write!(f, "{start}-{end}"),
        }
    }
}

impl FromStr for PortSpec {
    type Err = PortParseError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let trimmed = raw.trim();

        if let Some((start_s, end_s)) = trimmed.split_once('-') {
            let start = parse_nonzero_port(start_s)?;
            let end = parse_nonzero_port(end_s)?;

            if start > end {
                return Err(PortParseError::ReversedRange { start, end });
            }

            return Ok(Self::Range { start, end });
        }

        let port = parse_nonzero_port(trimmed)?;

        Ok(Self::Single(port))
    }
}

fn parse_nonzero_port(raw: &str) -> Result<u16, PortParseError> {
    let trimmed = raw.trim();

    match trimmed.parse::<u16>() {
        Ok(0) => Err(PortParseError::Zero),
        Ok(port) => Ok(port),
        Err(err) if *err.kind() == IntErrorKind::PosOverflow => {
            Err(PortParseError::OutOfRange(trimmed.to_owned()))
        }
        Err(_) => Err(PortParseError::Invalid(trimmed.to_owned())),
    }
}

/// Renderer-agnostic routing matcher expression.
#[serde_as]
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "kebab-case")]
pub enum RuleMatcher {
    Domain(String),
    DomainSuffix(String),
    DomainKeyword(String),
    DomainRegex(String),
    IpCidr {
        #[serde_as(as = "DisplayFromStr")]
        cidr: IpNet,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        options: BTreeSet<MatcherOption>,
    },
    SrcIpCidr(#[serde_as(as = "DisplayFromStr")] IpNet),
    DstPort(PortSpec),
    SrcPort(PortSpec),
    Network(TransportProtocol),
    ProcessName(String),
    RuleSet {
        name: String,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        options: BTreeSet<MatcherOption>,
    },
    Match,
    All(Vec<RuleMatcher>),
    Any(Vec<RuleMatcher>),
    Not(Box<RuleMatcher>),
}

/// Typed, renderer-agnostic routing rule.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rule {
    pub matcher: RuleMatcher,
    pub action: RouteAction,
}

impl Rule {
    pub fn new(matcher: RuleMatcher, action: RouteAction) -> Self {
        Self { matcher, action }
    }
}
