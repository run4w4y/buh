use std::borrow::Cow;
use std::collections::HashMap;

use domain::{
    BundleItem, GeoTag, ImportTarget, RuleBundle, RuleMatcher, RuleSetItem, RuleSetKind,
    RuleSetSource, RuleSetView,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Canonical host-assigned identifier used for cycle detection, deduplication,
/// relative-path resolution, and LSP Go-to-Definition.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CanonicalId(pub String);

/// Lightweight metadata surfaced to IDE autocomplete and diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleSummary {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub entry_count: Option<usize>,
}

/// Compacted, indexed headless matcher set produced by Stage 1 compaction.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CompiledRuleSet {
    pub slug: String,
    pub geo_alias: Option<GeoTag>,
    pub matchers: Vec<RuleMatcher>,
    pub raw_count: usize,
    pub compacted_count: usize,
    pub domain_count: usize,
    pub ip_cidr_count: usize,
    pub other_count: usize,
    /// Optional content kind hint (`domain` vs `ip-cidr`) inferred from metadata
    /// while an external synced feed is still cold/opaque.
    pub hint_kind: Option<RuleSetKind>,
    /// True when the rule-set exists externally (e.g. unsynced remote feed or CLI
    /// `--rule-sets` declaration) so static analysis treats it as an opaque atom
    /// rather than proven-empty.
    pub opaque: bool,
}

impl CompiledRuleSet {
    pub fn is_empty(&self) -> bool {
        !self.opaque && self.matchers.is_empty() && self.geo_alias.is_none()
    }
}

/// Outcome of resolving a bundle reference (`@bundle` standalone include).
#[derive(Debug, Clone)]
pub enum ResolvedBundle<'a> {
    Loaded {
        id: CanonicalId,
        items: Cow<'a, [BundleItem]>,
    },
    WrongKindRuleSet {
        id: CanonicalId,
    },
}

/// Outcome of resolving a rule-set reference (`@set` inside an expression or headless set).
#[derive(Debug, Clone)]
pub enum ResolvedRuleSet<'a> {
    Loaded {
        id: CanonicalId,
        set: Cow<'a, CompiledRuleSet>,
    },
    Authored {
        id: CanonicalId,
        items: Cow<'a, [RuleSetItem]>,
    },
    WrongKindBundle {
        id: CanonicalId,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ResolveError {
    #[error("module `{0}` not found")]
    NotFound(String),

    #[error("local file path `{0}` is only supported in the CLI; use a saved slug here")]
    UnsupportedPath(String),

    #[error("failed reading `{path}`: {message}")]
    Io { path: String, message: String },

    #[error("failed parsing `{path}`: {message}")]
    Parse { path: String, message: String },
}

/// Synchronous, host-supplied resolution boundary for `@set` and `use` references.
pub trait RuleResolver {
    fn resolve_bundle<'a>(
        &'a self,
        from: Option<&CanonicalId>,
        target: &ImportTarget,
    ) -> Result<ResolvedBundle<'a>, ResolveError>;

    fn resolve_rule_set<'a>(
        &'a self,
        from: Option<&CanonicalId>,
        target: &ImportTarget,
    ) -> Result<ResolvedRuleSet<'a>, ResolveError>;

    fn known_bundles(&self) -> Vec<ModuleSummary> {
        Vec::new()
    }

    fn known_rule_sets(&self) -> Vec<ModuleSummary> {
        Vec::new()
    }

    fn bundle_metadata(&self, _slug: &str) -> Option<&RuleBundle> {
        None
    }

    fn rule_set_metadata(&self, _slug: &str) -> Option<&RuleSetView> {
        None
    }
}

/// Shared empty resolver instance for contexts without a host catalog.
pub const EMPTY_RESOLVER: EmptyResolver = EmptyResolver;

/// Empty resolver that reports all references as not found (useful for isolated tests).
#[derive(Debug, Clone, Copy, Default)]
pub struct EmptyResolver;

impl RuleResolver for EmptyResolver {
    fn resolve_bundle<'a>(
        &'a self,
        _from: Option<&CanonicalId>,
        target: &ImportTarget,
    ) -> Result<ResolvedBundle<'a>, ResolveError> {
        Err(ResolveError::NotFound(target.display_name().to_owned()))
    }

    fn resolve_rule_set<'a>(
        &'a self,
        _from: Option<&CanonicalId>,
        target: &ImportTarget,
    ) -> Result<ResolvedRuleSet<'a>, ResolveError> {
        Err(ResolveError::NotFound(target.display_name().to_owned()))
    }
}

/// In-memory [`RuleResolver`] backed by workspace [`RuleBundle`]s and [`RuleSetView`]s
/// (shared by the console UI and off-main-thread WASM IDE worker).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceResolver {
    bundles: HashMap<String, RuleBundle>,
    rule_sets: HashMap<String, RuleSetView>,
}

impl WorkspaceResolver {
    pub fn new(
        bundles: impl IntoIterator<Item = RuleBundle>,
        rule_sets: impl IntoIterator<Item = RuleSetView>,
    ) -> Self {
        let bundles = bundles.into_iter().map(|b| (b.slug.clone(), b)).collect();
        let rule_sets = rule_sets
            .into_iter()
            .map(|s| (s.spec.slug.clone(), s))
            .collect();

        Self { bundles, rule_sets }
    }
}

impl RuleResolver for WorkspaceResolver {
    fn resolve_bundle<'a>(
        &'a self,
        _from: Option<&CanonicalId>,
        target: &ImportTarget,
    ) -> Result<ResolvedBundle<'a>, ResolveError> {
        let slug = match target {
            ImportTarget::Slug(slug) => slug,
            ImportTarget::Path(path) => return Err(ResolveError::UnsupportedPath(path.clone())),
        };

        if let Some(bundle) = self.bundles.get(slug) {
            return Ok(ResolvedBundle::Loaded {
                id: CanonicalId(format!("bundle:{slug}")),
                items: Cow::Borrowed(&bundle.items),
            });
        }

        if self.rule_sets.contains_key(slug) {
            return Ok(ResolvedBundle::WrongKindRuleSet {
                id: CanonicalId(format!("rule-set:{slug}")),
            });
        }

        Err(ResolveError::NotFound(slug.clone()))
    }

    fn resolve_rule_set<'a>(
        &'a self,
        _from: Option<&CanonicalId>,
        target: &ImportTarget,
    ) -> Result<ResolvedRuleSet<'a>, ResolveError> {
        let slug = match target {
            ImportTarget::Slug(slug) => slug,
            ImportTarget::Path(path) => return Err(ResolveError::UnsupportedPath(path.clone())),
        };

        if let Some(view) = self.rule_sets.get(slug) {
            let id = CanonicalId(format!("rule-set:{slug}"));

            return match &view.spec.source {
                RuleSetSource::Authored { items } => Ok(ResolvedRuleSet::Authored {
                    id,
                    items: Cow::Borrowed(items),
                }),
                RuleSetSource::Synced { geo_alias, .. } => Ok(ResolvedRuleSet::Loaded {
                    id,
                    set: Cow::Owned(CompiledRuleSet {
                        slug: slug.clone(),
                        geo_alias: geo_alias.clone(),
                        raw_count: view.status.raw_count,
                        compacted_count: view.status.compacted_count,
                        domain_count: view.status.domain_count,
                        ip_cidr_count: view.status.ip_cidr_count,
                        other_count: view.status.other_count,
                        matchers: Vec::new(),
                        hint_kind: None,
                        opaque: true,
                    }),
                }),
            };
        }

        if self.bundles.contains_key(slug) {
            return Ok(ResolvedRuleSet::WrongKindBundle {
                id: CanonicalId(format!("bundle:{slug}")),
            });
        }

        Err(ResolveError::NotFound(slug.clone()))
    }

    fn known_bundles(&self) -> Vec<ModuleSummary> {
        self.bundles
            .values()
            .map(|b| ModuleSummary {
                slug: b.slug.clone(),
                name: b.name.clone(),
                description: b.description.clone(),
                entry_count: Some(b.items.len()),
            })
            .collect()
    }

    fn known_rule_sets(&self) -> Vec<ModuleSummary> {
        self.rule_sets
            .values()
            .map(|s| ModuleSummary {
                slug: s.spec.slug.clone(),
                name: s.spec.name.clone(),
                description: s.spec.description.clone(),
                entry_count: Some(s.status.compacted_count),
            })
            .collect()
    }

    fn bundle_metadata(&self, slug: &str) -> Option<&RuleBundle> {
        self.bundles.get(slug)
    }

    fn rule_set_metadata(&self, slug: &str) -> Option<&RuleSetView> {
        self.rule_sets.get(slug)
    }
}
