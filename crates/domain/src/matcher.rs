//! Canonical single-source-of-truth schema for leaf routing matchers.
//!
//! DSL lowering, formatting, syntax highlighting, UI editors, client dialects,
//! and upstream list imports all derive names, options, metadata, and leaf
//! parsing from these definitions.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::net::IpAddr;

use ipnet::IpNet;
use regex::Regex;
use serde::{Deserialize, Serialize};
use strum::{AsRefStr, Display, EnumString, IntoStaticStr, VariantArray};
use thiserror::Error;

use crate::{PortParseError, PortSpec, RuleMatcher, TransportProtocol};

static EMPTY_OPTIONS: BTreeSet<MatcherOption> = BTreeSet::new();

/// Canonical comma-separated modifier options attachable to compatible leaf matchers.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    Display,
    EnumString,
    IntoStaticStr,
    VariantArray,
    AsRefStr,
)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum MatcherOption {
    NoResolve,
}

/// Static descriptor for one [`MatcherOption`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatcherOptionDescriptor {
    pub option: MatcherOption,
    pub label: &'static str,
    pub description: &'static str,
}

const OPTION_DESCRIPTORS: [MatcherOptionDescriptor; 1] = [MatcherOptionDescriptor {
    option: MatcherOption::NoResolve,
    label: "no-resolve",
    description: "Skip DNS resolution when evaluating IP CIDR or IP rule-set predicates.",
}];

const _: () = {
    let mut i = 0;

    while i < OPTION_DESCRIPTORS.len() {
        assert!(OPTION_DESCRIPTORS[i].option as usize == i);
        i += 1;
    }
};

impl MatcherOption {
    pub const DESCRIPTORS: &'static [MatcherOptionDescriptor] = &OPTION_DESCRIPTORS;

    pub const fn descriptor(self) -> &'static MatcherOptionDescriptor {
        &OPTION_DESCRIPTORS[self as usize]
    }

    pub fn dsl_name(self) -> &'static str {
        self.into()
    }

    pub fn from_dsl_name(raw: &str) -> Option<Self> {
        raw.trim().to_ascii_lowercase().parse().ok()
    }
}

const NO_RESOLVE_OPTIONS: &[MatcherOption] = &[MatcherOption::NoResolve];

/// Canonical leaf matcher kinds shared across the DSL, UI, renderers, and catalog.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    Display,
    EnumString,
    IntoStaticStr,
    VariantArray,
    AsRefStr,
)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum MatcherKind {
    DomainSuffix,
    Domain,
    DomainKeyword,
    DomainRegex,
    IpCidr,
    SrcIpCidr,
    DstPort,
    SrcPort,
    Network,
    ProcessName,
    RuleSet,
}

/// Typed value shape expected by a leaf matcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MatcherValueKind {
    Domain,
    Text,
    Regex,
    Cidr,
    Port,
    Protocol,
    RuleSet,
}

/// Static descriptor for one leaf matcher kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatcherDescriptor {
    pub kind: MatcherKind,
    pub label: &'static str,
    pub placeholder: &'static str,
    pub default_value: &'static str,
    pub value_kind: MatcherValueKind,
    pub allowed_options: &'static [MatcherOption],
}

/// Validation and parsing failures for a single leaf matcher value or option.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LeafParseError {
    #[error("empty matcher value for `{kind}`")]
    EmptyValue { kind: MatcherKind },

    #[error("invalid regex `{raw}`: {message}")]
    InvalidRegex { raw: String, message: String },

    #[error("missing CIDR prefix length on `{raw}`")]
    BareIpWithoutPrefix { raw: String, suggested_prefix: u8 },

    #[error("invalid CIDR `{raw}`")]
    InvalidCidr { raw: String },

    #[error(transparent)]
    InvalidPort(#[from] PortParseError),

    #[error("invalid network protocol `{raw}`")]
    InvalidProtocol { raw: String },

    #[error("matcher `{kind}` does not support option `{option}`")]
    UnsupportedOption { kind: MatcherKind, option: String },
}

const DESCRIPTORS: [MatcherDescriptor; 11] = [
    MatcherDescriptor {
        kind: MatcherKind::DomainSuffix,
        label: "Domain suffix",
        placeholder: "openai.com",
        default_value: "",
        value_kind: MatcherValueKind::Domain,
        allowed_options: &[],
    },
    MatcherDescriptor {
        kind: MatcherKind::Domain,
        label: "Domain (exact)",
        placeholder: "chatgpt.com",
        default_value: "",
        value_kind: MatcherValueKind::Domain,
        allowed_options: &[],
    },
    MatcherDescriptor {
        kind: MatcherKind::DomainKeyword,
        label: "Domain keyword",
        placeholder: "anthropic",
        default_value: "",
        value_kind: MatcherValueKind::Text,
        allowed_options: &[],
    },
    MatcherDescriptor {
        kind: MatcherKind::DomainRegex,
        label: "Domain regex",
        placeholder: r"^.*\.openai\.com$",
        default_value: "",
        value_kind: MatcherValueKind::Regex,
        allowed_options: &[],
    },
    MatcherDescriptor {
        kind: MatcherKind::IpCidr,
        label: "Destination IP CIDR",
        placeholder: "10.0.0.0/8 or fc00::/7",
        default_value: "",
        value_kind: MatcherValueKind::Cidr,
        allowed_options: NO_RESOLVE_OPTIONS,
    },
    MatcherDescriptor {
        kind: MatcherKind::SrcIpCidr,
        label: "Source IP CIDR",
        placeholder: "192.168.1.0/24",
        default_value: "",
        value_kind: MatcherValueKind::Cidr,
        allowed_options: &[],
    },
    MatcherDescriptor {
        kind: MatcherKind::DstPort,
        label: "Destination port",
        placeholder: "443 or 8000-8080",
        default_value: "",
        value_kind: MatcherValueKind::Port,
        allowed_options: &[],
    },
    MatcherDescriptor {
        kind: MatcherKind::SrcPort,
        label: "Source port",
        placeholder: "53 or 10000-20000",
        default_value: "",
        value_kind: MatcherValueKind::Port,
        allowed_options: &[],
    },
    MatcherDescriptor {
        kind: MatcherKind::Network,
        label: "Network protocol",
        placeholder: "udp or tcp",
        default_value: "udp",
        value_kind: MatcherValueKind::Protocol,
        allowed_options: &[],
    },
    MatcherDescriptor {
        kind: MatcherKind::ProcessName,
        label: "Process name",
        placeholder: "Google Chrome",
        default_value: "",
        value_kind: MatcherValueKind::Text,
        allowed_options: &[],
    },
    MatcherDescriptor {
        kind: MatcherKind::RuleSet,
        label: "Rule set (@name)",
        placeholder: "ru-ip",
        default_value: "",
        value_kind: MatcherValueKind::RuleSet,
        allowed_options: NO_RESOLVE_OPTIONS,
    },
];

const _: () = {
    let mut i = 0;

    while i < DESCRIPTORS.len() {
        assert!(DESCRIPTORS[i].kind as usize == i);
        i += 1;
    }
};

impl MatcherKind {
    /// Ordered catalog descriptors for UI pickers and documentation.
    pub const DESCRIPTORS: &'static [MatcherDescriptor] = &DESCRIPTORS;

    pub const fn descriptor(self) -> &'static MatcherDescriptor {
        &DESCRIPTORS[self as usize]
    }

    pub fn dsl_name(self) -> &'static str {
        self.into()
    }

    pub fn from_dsl_name(raw: &str) -> Option<Self> {
        raw.to_ascii_lowercase().parse().ok()
    }

    pub const fn allowed_options(self) -> &'static [MatcherOption] {
        self.descriptor().allowed_options
    }

    pub fn supports_option(self, option: MatcherOption) -> bool {
        self.allowed_options().contains(&option)
    }

    /// Parses and validates a single leaf matcher value and modifier options.
    pub fn parse_matcher(
        self,
        raw_value: &str,
        options: impl IntoIterator<Item = MatcherOption>,
    ) -> Result<RuleMatcher, LeafParseError> {
        self.parse_matcher_inner(raw_value, options.into_iter().collect(), false)
    }

    /// Parses a leaf matcher value while also admitting bare IP addresses (promoted to `/32` or `/128`)
    /// for upstream list imports.
    pub fn parse_upstream_matcher(
        self,
        raw_value: &str,
        options: impl IntoIterator<Item = MatcherOption>,
    ) -> Result<RuleMatcher, LeafParseError> {
        self.parse_matcher_inner(raw_value, options.into_iter().collect(), true)
    }

    fn parse_matcher_inner(
        self,
        raw_value: &str,
        options: BTreeSet<MatcherOption>,
        allow_bare_ip: bool,
    ) -> Result<RuleMatcher, LeafParseError> {
        for &option in &options {
            if !self.supports_option(option) {
                return Err(LeafParseError::UnsupportedOption {
                    kind: self,
                    option: option.dsl_name().to_owned(),
                });
            }
        }

        let trimmed = raw_value.trim();

        if trimmed.is_empty() {
            return Err(LeafParseError::EmptyValue { kind: self });
        }

        match self {
            Self::Domain => Ok(RuleMatcher::Domain(trimmed.to_owned())),
            Self::DomainSuffix => Ok(RuleMatcher::DomainSuffix(trimmed.to_owned())),
            Self::DomainKeyword => Ok(RuleMatcher::DomainKeyword(trimmed.to_owned())),
            Self::DomainRegex => {
                validate_regex(trimmed)?;
                Ok(RuleMatcher::DomainRegex(trimmed.to_owned()))
            }
            Self::IpCidr => {
                let cidr = parse_cidr(trimmed, allow_bare_ip)?;
                Ok(RuleMatcher::IpCidr { cidr, options })
            }
            Self::SrcIpCidr => {
                let cidr = parse_cidr(trimmed, allow_bare_ip)?;
                Ok(RuleMatcher::SrcIpCidr(cidr))
            }
            Self::DstPort => Ok(RuleMatcher::DstPort(trimmed.parse::<PortSpec>()?)),
            Self::SrcPort => Ok(RuleMatcher::SrcPort(trimmed.parse::<PortSpec>()?)),
            Self::Network => {
                let proto = trimmed
                    .to_ascii_lowercase()
                    .parse::<TransportProtocol>()
                    .map_err(|_| LeafParseError::InvalidProtocol {
                        raw: trimmed.to_owned(),
                    })?;
                Ok(RuleMatcher::Network(proto))
            }
            Self::ProcessName => Ok(RuleMatcher::ProcessName(trimmed.to_owned())),
            Self::RuleSet => Ok(RuleMatcher::RuleSet {
                name: trimmed.to_owned(),
                options,
            }),
        }
    }
}

impl RuleMatcher {
    /// Returns the leaf matcher kind, or `None` for boolean combinators (`All`, `Any`, `Not`).
    pub fn kind(&self) -> Option<MatcherKind> {
        match self {
            Self::Domain(_) => Some(MatcherKind::Domain),
            Self::DomainSuffix(_) => Some(MatcherKind::DomainSuffix),
            Self::DomainKeyword(_) => Some(MatcherKind::DomainKeyword),
            Self::DomainRegex(_) => Some(MatcherKind::DomainRegex),
            Self::IpCidr { .. } => Some(MatcherKind::IpCidr),
            Self::SrcIpCidr(_) => Some(MatcherKind::SrcIpCidr),
            Self::DstPort(_) => Some(MatcherKind::DstPort),
            Self::SrcPort(_) => Some(MatcherKind::SrcPort),
            Self::Network(_) => Some(MatcherKind::Network),
            Self::ProcessName(_) => Some(MatcherKind::ProcessName),
            Self::RuleSet { .. } => Some(MatcherKind::RuleSet),
            Self::Match | Self::All(_) | Self::Any(_) | Self::Not(_) => None,
        }
    }

    /// Returns the modifier options attached to this leaf matcher (empty for matchers without options).
    pub fn options(&self) -> &BTreeSet<MatcherOption> {
        match self {
            Self::IpCidr { options, .. } | Self::RuleSet { options, .. } => options,
            _ => &EMPTY_OPTIONS,
        }
    }

    pub fn has_option(&self, option: MatcherOption) -> bool {
        self.options().contains(&option)
    }

    /// Decomposes a leaf matcher into `(kind, canonical value text, options)`.
    ///
    /// Returns `None` for the catch-all (`Match`) and combinator nodes (`All`, `Any`, `Not`).
    pub fn as_leaf(&self) -> Option<(MatcherKind, Cow<'_, str>, &BTreeSet<MatcherOption>)> {
        match self {
            Self::Domain(v) => Some((MatcherKind::Domain, Cow::Borrowed(v), &EMPTY_OPTIONS)),
            Self::DomainSuffix(v) => {
                Some((MatcherKind::DomainSuffix, Cow::Borrowed(v), &EMPTY_OPTIONS))
            }
            Self::DomainKeyword(v) => {
                Some((MatcherKind::DomainKeyword, Cow::Borrowed(v), &EMPTY_OPTIONS))
            }
            Self::DomainRegex(v) => {
                Some((MatcherKind::DomainRegex, Cow::Borrowed(v), &EMPTY_OPTIONS))
            }
            Self::IpCidr { cidr, options } => {
                Some((MatcherKind::IpCidr, Cow::Owned(cidr.to_string()), options))
            }
            Self::SrcIpCidr(cidr) => Some((
                MatcherKind::SrcIpCidr,
                Cow::Owned(cidr.to_string()),
                &EMPTY_OPTIONS,
            )),
            Self::DstPort(port) => Some((
                MatcherKind::DstPort,
                Cow::Owned(port.to_string()),
                &EMPTY_OPTIONS,
            )),
            Self::SrcPort(port) => Some((
                MatcherKind::SrcPort,
                Cow::Owned(port.to_string()),
                &EMPTY_OPTIONS,
            )),
            Self::Network(proto) => Some((
                MatcherKind::Network,
                Cow::Borrowed(proto.as_ref()),
                &EMPTY_OPTIONS,
            )),
            Self::ProcessName(v) => {
                Some((MatcherKind::ProcessName, Cow::Borrowed(v), &EMPTY_OPTIONS))
            }
            Self::RuleSet { name, options } => {
                Some((MatcherKind::RuleSet, Cow::Borrowed(name), options))
            }
            Self::Match | Self::All(_) | Self::Any(_) | Self::Not(_) => None,
        }
    }
}

/// Parses either a CIDR block (`10.0.0.0/8`) or a bare IP address (promoted to `/32` or `/128`).
pub fn parse_ip_or_cidr(raw: &str) -> Option<IpNet> {
    if let Ok(net) = raw.parse::<IpNet>() {
        return Some(net);
    }

    raw.parse::<IpAddr>().ok().map(IpNet::from)
}

pub(crate) fn validate_regex(pattern: &str) -> Result<(), LeafParseError> {
    Regex::new(pattern)
        .map(|_| ())
        .map_err(|err| LeafParseError::InvalidRegex {
            raw: pattern.to_owned(),
            message: concise_regex_error(&err),
        })
}

fn concise_regex_error(err: &regex::Error) -> String {
    match err {
        regex::Error::Syntax(msg) => msg
            .lines()
            .rev()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(|line| line.strip_prefix("error: ").unwrap_or(line).to_owned())
            .unwrap_or_else(|| "invalid regex syntax".to_owned()),
        other => other.to_string(),
    }
}

fn parse_cidr(raw: &str, allow_bare_ip: bool) -> Result<IpNet, LeafParseError> {
    if let Ok(net) = raw.parse::<IpNet>() {
        return Ok(net);
    }

    if let Ok(addr) = raw.parse::<IpAddr>() {
        if allow_bare_ip {
            return Ok(IpNet::from(addr));
        }

        let suggested_prefix = match addr {
            IpAddr::V4(_) => 32,
            IpAddr::V6(_) => 128,
        };

        return Err(LeafParseError::BareIpWithoutPrefix {
            raw: raw.to_owned(),
            suggested_prefix,
        });
    }

    Err(LeafParseError::InvalidCidr {
        raw: raw.to_owned(),
    })
}
