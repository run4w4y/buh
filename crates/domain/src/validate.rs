use std::collections::BTreeMap;
use std::fmt::{Display, Formatter, Result as FmtResult};

use garde::Validate;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{BundleItem, ImportTarget, NodeConfig, Rule, RuleMatcher, RuleSetItem, UseDecl};

/// Structured per-field and form-level validation errors shared across domain, API, and UI forms.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FieldErrors {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub root: Vec<String>,
}

impl FieldErrors {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_report(report: &garde::Report) -> Self {
        let mut errors = Self::new();

        for (path, error) in report.iter() {
            let key = path.to_string();
            let message = error.message().to_owned();

            if key.is_empty() {
                errors.add_root(message);
            } else {
                errors.insert(key, message);
            }
        }

        errors
    }

    pub fn is_empty(&self) -> bool {
        self.fields.is_empty() && self.root.is_empty()
    }

    pub fn insert(&mut self, field: impl Into<String>, message: impl Into<String>) {
        self.fields
            .entry(field.into())
            .or_default()
            .push(message.into());
    }

    pub fn add_root(&mut self, message: impl Into<String>) {
        self.root.push(message.into());
    }

    pub fn field_messages(&self, field: &str) -> &[String] {
        self.fields.get(field).map_or(&[], Vec::as_slice)
    }

    pub fn has_field(&self, field: &str) -> bool {
        self.fields
            .get(field)
            .is_some_and(|messages| !messages.is_empty())
    }

    pub fn first_message(&self, path: &str) -> Option<&str> {
        self.fields
            .get(path)
            .and_then(|messages| messages.first())
            .map(String::as_str)
    }

    pub fn first_field_path(&self) -> Option<&str> {
        self.fields
            .iter()
            .find(|(_, messages)| !messages.is_empty())
            .map(|(path, _)| path.as_str())
    }

    pub fn first_root(&self) -> Option<&str> {
        self.root.first().map(String::as_str)
    }

    pub fn extend_from(&mut self, other: Self) {
        for (path, messages) in other.fields {
            self.fields.entry(path).or_default().extend(messages);
        }

        self.root.extend(other.root);
    }

    /// Rewrites field keys (for example mapping nested API paths like `"source.url"`
    /// onto a flat UI draft field like `"feed_url"`).
    pub fn remap_fields(self, map: impl Fn(&str) -> &str) -> Self {
        let mut fields = BTreeMap::<String, Vec<String>>::new();

        for (path, messages) in self.fields {
            let next = map(&path).to_owned();
            fields.entry(next).or_default().extend(messages);
        }

        Self {
            fields,
            root: self.root,
        }
    }
}

impl From<garde::Report> for FieldErrors {
    fn from(report: garde::Report) -> Self {
        Self::from_report(&report)
    }
}

impl Display for FieldErrors {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        let mut parts = Vec::new();

        for msg in &self.root {
            parts.push(msg.clone());
        }

        for (field, messages) in &self.fields {
            for msg in messages {
                parts.push(format!("{field}: {msg}"));
            }
        }

        if parts.is_empty() {
            f.write_str("validation failed")
        } else {
            f.write_str(&parts.join("; "))
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DomainError {
    #[error("{0}")]
    Validation(FieldErrors),

    #[error("name must be 1..=48 characters using [A-Za-z0-9._-]")]
    InvalidDeviceName,

    #[error("slug must be 1..=48 characters using lowercase [a-z0-9-]")]
    InvalidSlug,

    #[error("node id must be 1..=64 characters using [A-Za-z0-9._-]")]
    InvalidNodeId,

    #[error("import declaration `{0}` is invalid")]
    InvalidImport(String),

    #[error("rule matcher cannot contain empty values")]
    EmptyRuleMatcher,

    #[error("catch-all `*` matcher cannot be combined with `!`, `&&`, or `||`")]
    NestedCatchAllMatcher,

    #[error("catch-all `*` matcher is not valid inside a headless rule-set")]
    CatchAllInRuleSet,

    #[error("invalid domain regex `{0}`")]
    InvalidRuleRegex(String),

    #[error("duplicate node id `{0}`")]
    DuplicateNodeId(String),

    #[error("duplicate device name `{0}`")]
    DuplicateDeviceName(String),

    #[error("unknown client format `{0}`")]
    UnknownClientFormat(String),
}

impl DomainError {
    /// Returns structured field-keyed validation or conflict messages when attributable to fields.
    pub fn field_errors(&self) -> BTreeMap<String, Vec<String>> {
        match self {
            Self::Validation(errors) => errors.fields.clone(),
            Self::InvalidDeviceName | Self::DuplicateDeviceName(_) => {
                BTreeMap::from([("name".to_owned(), vec![self.to_string()])])
            }
            Self::InvalidSlug => BTreeMap::from([("slug".to_owned(), vec![self.to_string()])]),
            Self::InvalidNodeId | Self::DuplicateNodeId(_) => {
                BTreeMap::from([("id".to_owned(), vec![self.to_string()])])
            }
            Self::UnknownClientFormat(_) => {
                BTreeMap::from([("client_format".to_owned(), vec![self.to_string()])])
            }
            Self::InvalidImport(_)
            | Self::EmptyRuleMatcher
            | Self::NestedCatchAllMatcher
            | Self::CatchAllInRuleSet
            | Self::InvalidRuleRegex(_) => BTreeMap::new(),
        }
    }
}

impl From<garde::Report> for DomainError {
    fn from(report: garde::Report) -> Self {
        Self::Validation(FieldErrors::from(report))
    }
}

pub fn ident_chars(value: &str, _: &()) -> garde::Result {
    if value.is_empty() {
        return Ok(());
    }

    let valid = value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));

    if !valid {
        return Err(garde::Error::new(
            "use only letters, digits, '.', '_', or '-'",
        ));
    }

    Ok(())
}

pub fn slug_chars(value: &str, _: &()) -> garde::Result {
    if value.is_empty() {
        return Ok(());
    }

    let valid = value
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !value.starts_with('-')
        && !value.ends_with('-');

    if !valid {
        return Err(garde::Error::new(
            "use lowercase letters, digits, and '-' (cannot start or end with '-')",
        ));
    }

    Ok(())
}

pub fn not_whitespace_only(value: &str, _: &()) -> garde::Result {
    if !value.is_empty() && value.trim().is_empty() {
        return Err(garde::Error::new("cannot be blank"));
    }

    Ok(())
}

pub fn http_scheme(value: &str, _: &()) -> garde::Result {
    let trimmed = value.trim();

    if trimmed.is_empty() {
        return Ok(());
    }

    if trimmed.contains("://")
        && !(trimmed.starts_with("https://") || trimmed.starts_with("http://"))
    {
        return Err(garde::Error::new("URL must use https:// or http://"));
    }

    Ok(())
}

pub fn bundle_items_rule(items: &[BundleItem], _: &()) -> garde::Result {
    for item in items {
        validate_bundle_item(item).map_err(|err| garde::Error::new(err.to_string()))?;
    }

    Ok(())
}

pub fn rule_set_items_rule(items: &[RuleSetItem], _: &()) -> garde::Result {
    for item in items {
        validate_rule_set_item(item).map_err(|err| garde::Error::new(err.to_string()))?;
    }

    Ok(())
}

pub fn validate_device_name(name: &str) -> Result<(), DomainError> {
    let valid = !name.is_empty() && name.len() <= 48 && ident_chars(name, &()).is_ok();

    if !valid {
        return Err(DomainError::InvalidDeviceName);
    }

    Ok(())
}

pub fn validate_slug(slug: &str) -> Result<(), DomainError> {
    let valid = !slug.is_empty() && slug.len() <= 48 && slug_chars(slug, &()).is_ok();

    if !valid {
        return Err(DomainError::InvalidSlug);
    }

    Ok(())
}

pub fn validate_node_id(id: &str) -> Result<(), DomainError> {
    let valid = !id.is_empty() && id.len() <= 64 && ident_chars(id, &()).is_ok();

    if !valid {
        return Err(DomainError::InvalidNodeId);
    }

    Ok(())
}

pub fn validate_node(node: &NodeConfig) -> Result<(), DomainError> {
    let mut errors = match node.validate() {
        Ok(()) => FieldErrors::new(),
        Err(report) => FieldErrors::from(report),
    };

    if node.xray.is_none() && node.hysteria.is_none() {
        errors.add_root("must configure at least one protocol (Xray or Hysteria 2)");
    }

    if !errors.is_empty() {
        return Err(DomainError::Validation(errors));
    }

    Ok(())
}

pub fn validate_bundle_item(item: &BundleItem) -> Result<(), DomainError> {
    match item {
        BundleItem::Use(decl) => validate_use_decl(decl),
        BundleItem::Include { name } => {
            if name.trim().is_empty() {
                return Err(DomainError::InvalidImport("empty include name".to_owned()));
            }

            Ok(())
        }
        BundleItem::Rule(rule) => validate_rule(rule),
    }
}

pub fn validate_rule_set_item(item: &RuleSetItem) -> Result<(), DomainError> {
    match item {
        RuleSetItem::Use(decl) => validate_use_decl(decl),
        RuleSetItem::Matcher(RuleMatcher::Match) => Err(DomainError::CatchAllInRuleSet),
        RuleSetItem::Matcher(matcher) => validate_matcher(matcher, false),
    }
}

fn validate_use_decl(decl: &UseDecl) -> Result<(), DomainError> {
    match &decl.target {
        ImportTarget::Slug(slug) if slug.trim().is_empty() => {
            return Err(DomainError::InvalidImport("empty slug".to_owned()));
        }

        ImportTarget::Path(path) if path.trim().is_empty() => {
            return Err(DomainError::InvalidImport("empty path".to_owned()));
        }

        _ => {}
    }

    if let Some(alias) = &decl.alias
        && alias.trim().is_empty()
    {
        return Err(DomainError::InvalidImport("empty alias".to_owned()));
    }

    Ok(())
}

pub fn validate_rule(rule: &Rule) -> Result<(), DomainError> {
    validate_matcher(&rule.matcher, true)
}

fn validate_matcher(matcher: &RuleMatcher, allow_catch_all: bool) -> Result<(), DomainError> {
    match matcher {
        RuleMatcher::Domain(v)
        | RuleMatcher::DomainSuffix(v)
        | RuleMatcher::DomainKeyword(v)
        | RuleMatcher::ProcessName(v) => {
            if v.trim().is_empty() {
                return Err(DomainError::EmptyRuleMatcher);
            }
        }
        RuleMatcher::DomainRegex(v) => {
            if v.trim().is_empty() {
                return Err(DomainError::EmptyRuleMatcher);
            }

            if crate::matcher::validate_regex(v).is_err() {
                return Err(DomainError::InvalidRuleRegex(v.clone()));
            }
        }
        RuleMatcher::RuleSet { name, .. } => {
            if name.trim().is_empty() {
                return Err(DomainError::EmptyRuleMatcher);
            }
        }
        RuleMatcher::Match => {
            if !allow_catch_all {
                return Err(DomainError::NestedCatchAllMatcher);
            }
        }
        RuleMatcher::All(items) | RuleMatcher::Any(items) => {
            if items.is_empty() {
                return Err(DomainError::EmptyRuleMatcher);
            }

            for item in items {
                validate_matcher(item, false)?;
            }
        }
        RuleMatcher::Not(inner) => validate_matcher(inner, false)?,
        RuleMatcher::IpCidr { .. }
        | RuleMatcher::SrcIpCidr(_)
        | RuleMatcher::DstPort(_)
        | RuleMatcher::SrcPort(_)
        | RuleMatcher::Network(_) => {}
    }

    Ok(())
}
