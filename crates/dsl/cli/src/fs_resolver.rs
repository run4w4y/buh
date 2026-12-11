//! Filesystem-backed [`RuleResolver`] for the `buh-dsl` CLI and LSP.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use domain::{BundleItem, ImportTarget, RuleSetItem};
use dsl_lower::{ParsedDocument, parse_auto_document};
use rules_opt::{
    CanonicalId, CompiledRuleSet, ModuleSummary, ResolveError, ResolvedBundle, ResolvedRuleSet,
    RuleResolver,
};

#[derive(Debug, Clone)]
enum LoadedFile {
    Bundle { items: Vec<BundleItem> },
    RuleSet { items: Vec<RuleSetItem> },
}

/// Synchronously resolves relative file paths, sibling `.buh` slugs, and
/// explicitly declared external rule-set slugs from a preloaded workspace snapshot.
#[derive(Debug, Default)]
pub struct FsResolver {
    by_path: HashMap<PathBuf, LoadedFile>,
    by_slug: HashMap<String, PathBuf>,
    external_rule_sets: HashSet<String>,
}

impl FsResolver {
    pub fn from_files(paths: &[PathBuf], external_rule_sets: &[String]) -> Self {
        let mut resolver = Self {
            external_rule_sets: external_rule_sets.iter().cloned().collect(),
            ..Self::default()
        };

        for path in paths {
            resolver.load_file(path);
        }

        resolver
    }

    pub fn load_file(&mut self, path: &Path) {
        let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let Ok(source) = fs::read_to_string(&canonical) else {
            return;
        };

        self.load_source(&canonical, &source);
    }

    pub fn load_source(&mut self, path: &Path, source: &str) {
        let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());

        let loaded = match parse_auto_document(source) {
            Ok(ParsedDocument::Bundle(items)) => LoadedFile::Bundle { items },
            Ok(ParsedDocument::RuleSet(items)) => LoadedFile::RuleSet { items },
            Err(_) => return,
        };

        if let Some(stem) = canonical.file_stem().and_then(|s| s.to_str()) {
            self.by_slug
                .entry(stem.to_owned())
                .or_insert_with(|| canonical.clone());
        }

        self.by_path.insert(canonical, loaded);
    }

    pub fn load_dir_siblings(&mut self, file: &Path) {
        let Some(dir) = file.parent() else {
            return;
        };
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "buh") {
                self.load_file(&path);
            }
        }
    }

    fn resolve_path(
        &self,
        from: Option<&CanonicalId>,
        reference: &ImportTarget,
    ) -> Option<PathBuf> {
        match reference {
            ImportTarget::Slug(slug) => self.by_slug.get(slug).cloned(),
            ImportTarget::Path(rel) => {
                let base_dir = from
                    .and_then(|id| Path::new(id.0.as_str()).parent())
                    .unwrap_or_else(|| Path::new("."));
                let joined = base_dir.join(rel);
                let canonical = fs::canonicalize(&joined).unwrap_or(joined);
                self.by_path.contains_key(&canonical).then_some(canonical)
            }
        }
    }
}

impl RuleResolver for FsResolver {
    fn resolve_bundle<'a>(
        &'a self,
        from: Option<&CanonicalId>,
        reference: &ImportTarget,
    ) -> Result<ResolvedBundle<'a>, ResolveError> {
        if let Some(path) = self.resolve_path(from, reference) {
            let id = CanonicalId(path.to_string_lossy().into_owned());

            return match self.by_path.get(&path) {
                Some(LoadedFile::Bundle { items }) => Ok(ResolvedBundle::Loaded {
                    id,
                    items: Cow::Borrowed(items),
                }),
                Some(LoadedFile::RuleSet { .. }) => Ok(ResolvedBundle::WrongKindRuleSet { id }),
                None => Err(ResolveError::NotFound(reference.display_name().to_owned())),
            };
        }

        if let ImportTarget::Slug(slug) = reference
            && self.external_rule_sets.contains(slug)
        {
            return Ok(ResolvedBundle::WrongKindRuleSet {
                id: CanonicalId(format!("rule-set:{slug}")),
            });
        }

        Err(ResolveError::NotFound(reference.display_name().to_owned()))
    }

    fn resolve_rule_set<'a>(
        &'a self,
        from: Option<&CanonicalId>,
        reference: &ImportTarget,
    ) -> Result<ResolvedRuleSet<'a>, ResolveError> {
        if let Some(path) = self.resolve_path(from, reference) {
            let id = CanonicalId(path.to_string_lossy().into_owned());

            return match self.by_path.get(&path) {
                Some(LoadedFile::RuleSet { items }) => Ok(ResolvedRuleSet::Authored {
                    id,
                    items: Cow::Borrowed(items),
                }),
                Some(LoadedFile::Bundle { .. }) => Ok(ResolvedRuleSet::WrongKindBundle { id }),
                None => Err(ResolveError::NotFound(reference.display_name().to_owned())),
            };
        }

        if let ImportTarget::Slug(slug) = reference
            && self.external_rule_sets.contains(slug)
        {
            return Ok(ResolvedRuleSet::Loaded {
                id: CanonicalId(format!("rule-set:{slug}")),
                set: Cow::Owned(CompiledRuleSet {
                    slug: slug.clone(),
                    opaque: true,
                    ..CompiledRuleSet::default()
                }),
            });
        }

        Err(ResolveError::NotFound(reference.display_name().to_owned()))
    }

    fn known_bundles(&self) -> Vec<ModuleSummary> {
        let mut out = Vec::new();

        for (slug, path) in &self.by_slug {
            if let Some(LoadedFile::Bundle { items }) = self.by_path.get(path) {
                out.push(ModuleSummary {
                    slug: slug.clone(),
                    name: slug.clone(),
                    description: path.to_string_lossy().into_owned(),
                    entry_count: Some(items.len()),
                });
            }
        }

        out.sort_by(|a, b| a.slug.cmp(&b.slug));
        out
    }

    fn known_rule_sets(&self) -> Vec<ModuleSummary> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();

        for (slug, path) in &self.by_slug {
            if let Some(LoadedFile::RuleSet { items }) = self.by_path.get(path)
                && seen.insert(slug.clone())
            {
                out.push(ModuleSummary {
                    slug: slug.clone(),
                    name: slug.clone(),
                    description: path.to_string_lossy().into_owned(),
                    entry_count: Some(items.len()),
                });
            }
        }

        for slug in &self.external_rule_sets {
            if seen.insert(slug.clone()) {
                out.push(ModuleSummary {
                    slug: slug.clone(),
                    name: slug.clone(),
                    description: "External rule-set".to_owned(),
                    entry_count: None,
                });
            }
        }

        out.sort_by(|a, b| a.slug.cmp(&b.slug));
        out
    }
}
