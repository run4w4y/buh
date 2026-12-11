use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use backon::{BackoffBuilder, ExponentialBuilder};
use bytes::Bytes;
use catalog::{FetchCondition, FetchOutcome};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use clients_core::{RenderedFeed, sanitize_filename};
use domain::validate::validate_slug;
use domain::{
    BundleItem, CatalogEntry, CatalogSourceSpec, CompiledRuleSetFormat, ConfigDiagnostic,
    FeedFormat, ImportTarget, PolicyGraph, RouteAction, Rule, RuleBundle, RuleMatcher, RuleSetItem,
    RuleSetKind, RuleSetSource, RuleSetSpec, RuleSetStatus, RuleSetView,
};
use dsl_fmt::{format_bundle_items, format_rule_set_items};
use futures::StreamExt;
use futures::stream::FuturesUnordered;
use garde::Validate;
use rand::Rng;
use rules_opt::{
    CanonicalId, CompiledRuleSet, ModuleSummary, ResolveError, ResolvedBundle, ResolvedRuleSet,
    RuleResolver, compact_matchers, compile_authored_rule_set,
};
use store_core::Store;
use tokio::sync::{Mutex, Semaphore, mpsc};
use tokio::time::MissedTickBehavior;
use tokio_util::time::{DelayQueue, delay_queue};
use tracing::{instrument, warn};

use crate::{BuhService, ServiceError, sha256_hex};

const MAX_CONCURRENT_RULE_SET_SYNCS: usize = 4;
const MIN_RETRY_BACKOFF_SECS: u64 = 30;
const MAX_RETRY_BACKOFF_SECS: u64 = 3_600;
const SCHEDULER_RECONCILE_SECS: u64 = 60;
const STARTUP_STAGGER_MS: u64 = 150;

#[derive(Debug, Clone)]
pub(crate) enum RuleSetScheduleCmd {
    SyncNow(String),
    Reschedule(String),
    Remove(String),
}

pub(crate) struct RuleSetSchedulerChannel {
    pub tx: mpsc::UnboundedSender<RuleSetScheduleCmd>,
    pub rx: Mutex<Option<mpsc::UnboundedReceiver<RuleSetScheduleCmd>>>,
}

impl Default for RuleSetSchedulerChannel {
    fn default() -> Self {
        let (tx, rx) = mpsc::unbounded_channel();

        Self {
            tx,
            rx: Mutex::new(Some(rx)),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct CachedRuleSet {
    pub compiled: Option<Arc<CompiledRuleSet>>,
    pub content_sha256: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub last_synced_at: Option<String>,
    pub last_attempt_at: Option<String>,
    pub next_sync_at: Option<DateTime<Utc>>,
    pub consecutive_failures: u32,
    pub last_error: Option<String>,
}

/// Paginated canonical entries returned for inspecting a compiled rule-set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleSetEntriesPage {
    pub slug: String,
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub entries: Vec<String>,
}

/// Full compiled rule-set content returned for the dedicated IDE contents viewer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledRuleSetContent {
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

/// Result of a one-shot rule import from pasted text or an HTTPS URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedRulesView {
    pub rules: Vec<Rule>,
    pub matchers: Vec<RuleMatcher>,
    pub dsl: String,
    pub raw_count: usize,
    pub compacted_count: usize,
    pub diagnostics: Vec<ConfigDiagnostic>,
}

/// Synchronous point-in-time [`RuleResolver`] backed by a store snapshot and
/// shared `Arc<CompiledRuleSet>` references from the service cache.
#[derive(Debug, Clone, Default)]
pub struct StoreSnapshotResolver {
    bundles: HashMap<String, RuleBundle>,
    rule_sets: HashMap<String, RuleSetSpec>,
    compiled: HashMap<String, Arc<CompiledRuleSet>>,
}

impl StoreSnapshotResolver {
    pub fn new(
        bundles: Vec<RuleBundle>,
        rule_sets: Vec<RuleSetSpec>,
        compiled: HashMap<String, Arc<CompiledRuleSet>>,
    ) -> Self {
        let bundle_map = bundles.into_iter().map(|b| (b.slug.clone(), b)).collect();
        let set_map = rule_sets.into_iter().map(|s| (s.slug.clone(), s)).collect();

        Self {
            bundles: bundle_map,
            rule_sets: set_map,
            compiled,
        }
    }

    pub fn compiled_map(&self) -> BTreeMap<String, CompiledRuleSet> {
        let mut out = BTreeMap::new();

        for (slug, spec) in &self.rule_sets {
            if let Some(compiled) = self.compiled.get(slug) {
                out.insert(slug.clone(), (**compiled).clone());
                continue;
            }

            match &spec.source {
                RuleSetSource::Authored { items } => {
                    let id = CanonicalId(format!("rule-set:{slug}"));
                    let (compiled, _diags) =
                        compile_authored_rule_set(slug, Some(&id), items, self);
                    out.insert(slug.clone(), compiled);
                }
                RuleSetSource::Synced { url, geo_alias, .. } => {
                    out.insert(
                        slug.clone(),
                        cold_synced_placeholder(slug, url, geo_alias.as_ref()),
                    );
                }
            }
        }

        out
    }

    pub fn resolve_compiled(&self, slug: &str) -> Option<Arc<CompiledRuleSet>> {
        if let Some(compiled) = self.compiled.get(slug) {
            return Some(Arc::clone(compiled));
        }

        let spec = self.rule_sets.get(slug)?;

        match &spec.source {
            RuleSetSource::Authored { items } => {
                let id = CanonicalId(format!("rule-set:{slug}"));
                let (compiled, _diags) = compile_authored_rule_set(slug, Some(&id), items, self);
                Some(Arc::new(compiled))
            }
            RuleSetSource::Synced { url, geo_alias, .. } => Some(Arc::new(
                cold_synced_placeholder(slug, url, geo_alias.as_ref()),
            )),
        }
    }
}

impl RuleResolver for StoreSnapshotResolver {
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

        if let Some(compiled) = self.compiled.get(slug) {
            return Ok(ResolvedRuleSet::Loaded {
                id: CanonicalId(format!("rule-set:{slug}")),
                set: Cow::Borrowed(compiled.as_ref()),
            });
        }

        if let Some(spec) = self.rule_sets.get(slug) {
            let id = CanonicalId(format!("rule-set:{slug}"));

            return match &spec.source {
                RuleSetSource::Authored { items } => Ok(ResolvedRuleSet::Authored {
                    id,
                    items: Cow::Borrowed(items),
                }),
                RuleSetSource::Synced { url, geo_alias, .. } => Ok(ResolvedRuleSet::Loaded {
                    id,
                    set: Cow::Owned(cold_synced_placeholder(slug, url, geo_alias.as_ref())),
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
                slug: s.slug.clone(),
                name: s.name.clone(),
                description: s.description.clone(),
                entry_count: self.compiled.get(&s.slug).map(|c| c.compacted_count),
            })
            .collect()
    }

    fn bundle_metadata(&self, slug: &str) -> Option<&RuleBundle> {
        self.bundles.get(slug)
    }
}

impl<S, C, N, D> BuhService<S, C, N, D> {
    pub fn list_catalog_sources(&self) -> Vec<CatalogSourceSpec> {
        self.catalog.sources().to_vec()
    }

    #[instrument(skip(self), err)]
    pub async fn search_catalog(
        &self,
        source_id: Option<&str>,
        query: Option<&str>,
        limit: usize,
    ) -> Result<Vec<CatalogEntry>, ServiceError> {
        Ok(self.catalog.search_entries(source_id, query, limit).await?)
    }

    fn notify_scheduler(&self, cmd: RuleSetScheduleCmd) {
        let _ = self.rule_set_scheduler.tx.send(cmd);
    }

    fn sync_lock_for(&self, slug: &str) -> Arc<Mutex<()>> {
        self.rule_set_sync_locks
            .get_with(slug.to_owned(), || Arc::new(Mutex::new(())))
    }
}

impl<S, C, N, D> BuhService<S, C, N, D>
where
    S: Store,
{
    pub(crate) async fn build_resolver_snapshot(
        &self,
    ) -> Result<StoreSnapshotResolver, ServiceError> {
        let bundles = self.store.list_bundles().await?;
        let rule_sets = self.store.list_rule_sets().await?;
        let compiled: HashMap<String, Arc<CompiledRuleSet>> = self
            .rule_set_cache
            .read()
            .await
            .iter()
            .filter_map(|(slug, entry)| {
                entry
                    .compiled
                    .as_ref()
                    .map(|set| (slug.clone(), Arc::clone(set)))
            })
            .collect();

        Ok(StoreSnapshotResolver::new(bundles, rule_sets, compiled))
    }

    pub(crate) async fn cached_compiled_snapshot(
        &self,
        slug: &str,
    ) -> Option<(Arc<CompiledRuleSet>, Option<String>)> {
        let cache = self.rule_set_cache.read().await;
        let entry = cache.get(slug)?;
        let compiled = entry.compiled.as_ref()?;

        Some((Arc::clone(compiled), entry.content_sha256.clone()))
    }

    pub(crate) fn render_feed_cached(
        &self,
        format_id: &str,
        compiled: &CompiledRuleSet,
        content_sha256: Option<&str>,
    ) -> Result<Option<RenderedFeed>, ServiceError> {
        let Some(mut feed) = self.clients.render_feed(format_id, compiled)? else {
            return Ok(None);
        };

        if let Some(hash) = content_sha256 {
            let key = (compiled.slug.clone(), hash.to_owned(), format_id.to_owned());
            let cached = self
                .feed_render_cache
                .get_with(key, || Bytes::from(feed.body.clone()));
            feed.body = String::from_utf8_lossy(&cached).into_owned();
            feed.etag = Some(format!("\"{hash}\""));
        }

        Ok(Some(feed))
    }

    #[instrument(skip(self), err)]
    pub async fn list_rule_sets(&self) -> Result<Vec<RuleSetView>, ServiceError> {
        let specs = self.store.list_rule_sets().await?;
        let resolver = self.build_resolver_snapshot().await?;
        let cache = self.rule_set_cache.read().await;
        let mut views = Vec::with_capacity(specs.len());

        for spec in specs {
            let status = build_rule_set_status(&spec, cache.get(&spec.slug), &resolver);
            views.push(RuleSetView { spec, status });
        }

        Ok(views)
    }

    #[instrument(skip(self), fields(slug = %slug), err)]
    pub async fn get_rule_set(&self, slug: &str) -> Result<RuleSetView, ServiceError> {
        let slug = slug.trim();
        validate_slug(slug)?;

        let spec = self
            .store
            .get_rule_set(slug)
            .await?
            .map(|v| v.value)
            .ok_or_else(|| ServiceError::NotFound(format!("rule-set `{slug}`")))?;
        let resolver = self.build_resolver_snapshot().await?;
        let cache = self.rule_set_cache.read().await;
        let status = build_rule_set_status(&spec, cache.get(&spec.slug), &resolver);

        Ok(RuleSetView { spec, status })
    }

    #[instrument(skip(self, spec), fields(slug = %spec.slug), err)]
    pub async fn save_rule_set(&self, mut spec: RuleSetSpec) -> Result<RuleSetView, ServiceError> {
        spec.slug = spec.slug.trim().to_owned();
        spec.name = spec.name.trim().to_owned();
        spec.description = spec.description.trim().to_owned();

        spec.validate()?;

        let existing = self.store.get_rule_set(&spec.slug).await?;
        let expected = existing.as_ref().map_or(0, |v| v.revision);
        let source_changed = existing
            .as_ref()
            .is_none_or(|prev| prev.value.source != spec.source);

        self.store.save_rule_set(&spec, Some(expected)).await?;

        if source_changed {
            self.rule_set_cache.write().await.remove(&spec.slug);
        }

        match &spec.source {
            RuleSetSource::Authored { items } => {
                let resolver = self.build_resolver_snapshot().await?;
                let id = CanonicalId(format!("rule-set:{}", spec.slug));
                let (compiled, _diagnostics) =
                    compile_authored_rule_set(&spec.slug, Some(&id), items, &resolver);
                let content_sha256 = compiled_content_sha256(&compiled);

                self.rule_set_cache.write().await.insert(
                    spec.slug.clone(),
                    CachedRuleSet {
                        compiled: Some(Arc::new(compiled)),
                        content_sha256: Some(content_sha256),
                        ..CachedRuleSet::default()
                    },
                );
                self.notify_scheduler(RuleSetScheduleCmd::Remove(spec.slug.clone()));
                self.recompile_dependent_authored_rule_sets(&spec.slug)
                    .await;
            }
            RuleSetSource::Synced { .. } => {
                if source_changed {
                    self.notify_scheduler(RuleSetScheduleCmd::SyncNow(spec.slug.clone()));
                } else {
                    self.notify_scheduler(RuleSetScheduleCmd::Reschedule(spec.slug.clone()));
                }
            }
        }

        self.get_rule_set(&spec.slug).await
    }

    #[instrument(skip(self), fields(slug = %slug), err)]
    pub async fn delete_rule_set(&self, slug: &str) -> Result<(), ServiceError> {
        validate_slug(slug)?;
        self.store.delete_rule_set(slug).await?;
        self.rule_set_cache.write().await.remove(slug);
        self.notify_scheduler(RuleSetScheduleCmd::Remove(slug.to_owned()));
        self.recompile_dependent_authored_rule_sets(slug).await;

        Ok(())
    }

    #[instrument(skip(self), fields(slug = %slug), err)]
    pub async fn sync_rule_set(&self, slug: &str) -> Result<RuleSetView, ServiceError> {
        let slug = slug.trim();
        validate_slug(slug)?;

        let _guard = self.sync_lock_for(slug).lock_owned().await;
        let _ = self.sync_rule_set_locked(slug).await?;
        self.notify_scheduler(RuleSetScheduleCmd::Reschedule(slug.to_owned()));

        self.get_rule_set(slug).await
    }

    async fn sync_rule_set_locked(&self, slug: &str) -> Result<Option<Duration>, ServiceError> {
        let spec = self
            .store
            .get_rule_set(slug)
            .await?
            .map(|v| v.value)
            .ok_or_else(|| ServiceError::NotFound(format!("rule-set `{slug}`")))?;

        match &spec.source {
            RuleSetSource::Authored { items } => {
                let resolver = self.build_resolver_snapshot().await?;
                let id = CanonicalId(format!("rule-set:{}", spec.slug));
                let (compiled, _diagnostics) =
                    compile_authored_rule_set(&spec.slug, Some(&id), items, &resolver);
                let content_sha256 = compiled_content_sha256(&compiled);
                let now_str = Utc::now().to_rfc3339();

                self.rule_set_cache.write().await.insert(
                    spec.slug.clone(),
                    CachedRuleSet {
                        compiled: Some(Arc::new(compiled)),
                        content_sha256: Some(content_sha256),
                        last_synced_at: Some(now_str.clone()),
                        last_attempt_at: Some(now_str),
                        ..CachedRuleSet::default()
                    },
                );
                self.recompile_dependent_authored_rule_sets(&spec.slug)
                    .await;

                Ok(None)
            }
            RuleSetSource::Synced {
                url,
                format,
                refresh_interval_secs,
                geo_alias,
            } => {
                let (prev_etag, prev_last_modified, has_snapshot, prev_hash) = {
                    let cache = self.rule_set_cache.read().await;
                    cache
                        .get(&spec.slug)
                        .map_or((None, None, false, None), |e| {
                            (
                                e.etag.clone(),
                                e.last_modified.clone(),
                                e.compiled.is_some(),
                                e.content_sha256.clone(),
                            )
                        })
                };

                let cond = if has_snapshot {
                    FetchCondition {
                        etag: prev_etag.as_deref(),
                        last_modified: prev_last_modified.as_deref(),
                    }
                } else {
                    FetchCondition::default()
                };

                let now = Utc::now();
                let now_str = now.to_rfc3339();
                let default_kind = infer_rule_set_kind(url, geo_alias.as_ref());

                match self.catalog.fetch_text_conditional(url, cond).await {
                    Ok(FetchOutcome::NotModified {
                        etag,
                        last_modified,
                    }) if has_snapshot => {
                        let next_delay = jitter_refresh_delay(*refresh_interval_secs);
                        let next_sync_at = next_sync_timestamp(now, next_delay);

                        let mut cache = self.rule_set_cache.write().await;

                        if let Some(entry) = cache.get_mut(&spec.slug) {
                            entry.etag = etag;
                            entry.last_modified = last_modified;
                            entry.last_synced_at = Some(now_str.clone());
                            entry.last_attempt_at = Some(now_str);
                            entry.next_sync_at = Some(next_sync_at);
                            entry.consecutive_failures = 0;
                            entry.last_error = None;
                        }

                        Ok(Some(next_delay))
                    }
                    Ok(FetchOutcome::Modified {
                        body,
                        etag,
                        last_modified,
                    }) => {
                        match self.clients.import_feed(
                            *format,
                            &body,
                            default_kind,
                            RouteAction::Proxy,
                        ) {
                            Ok(imported) => {
                                let raw_matchers: Vec<RuleMatcher> =
                                    if !imported.matchers.is_empty() {
                                        imported.matchers
                                    } else {
                                        imported.rules.into_iter().map(|r| r.matcher).collect()
                                    };
                                let compiled =
                                    compact_matchers(&spec.slug, geo_alias.clone(), &raw_matchers);
                                let content_sha256 = compiled_content_sha256(&compiled);
                                let content_changed =
                                    prev_hash.as_deref() != Some(content_sha256.as_str());
                                let next_delay = jitter_refresh_delay(*refresh_interval_secs);
                                let next_sync_at = next_sync_timestamp(now, next_delay);

                                self.rule_set_cache.write().await.insert(
                                    spec.slug.clone(),
                                    CachedRuleSet {
                                        compiled: Some(Arc::new(compiled)),
                                        content_sha256: Some(content_sha256),
                                        etag,
                                        last_modified,
                                        last_synced_at: Some(now_str.clone()),
                                        last_attempt_at: Some(now_str),
                                        next_sync_at: Some(next_sync_at),
                                        consecutive_failures: 0,
                                        last_error: None,
                                    },
                                );

                                if content_changed {
                                    self.recompile_dependent_authored_rule_sets(&spec.slug)
                                        .await;
                                }

                                Ok(Some(next_delay))
                            }
                            Err(err) => {
                                let delay = self
                                    .record_sync_failure(
                                        &spec.slug,
                                        now,
                                        *refresh_interval_secs,
                                        err.to_string(),
                                    )
                                    .await;
                                Ok(Some(delay))
                            }
                        }
                    }
                    Ok(FetchOutcome::NotModified { .. }) => {
                        // Upstream returned 304 without a local snapshot; schedule immediate retry.
                        let delay = self
                            .record_sync_failure(
                                &spec.slug,
                                now,
                                *refresh_interval_secs,
                                "upstream returned 304 Not Modified without a cached snapshot"
                                    .to_owned(),
                            )
                            .await;
                        Ok(Some(delay))
                    }
                    Err(err) => {
                        let delay = self
                            .record_sync_failure(
                                &spec.slug,
                                now,
                                *refresh_interval_secs,
                                err.to_string(),
                            )
                            .await;
                        Ok(Some(delay))
                    }
                }
            }
        }
    }

    async fn record_sync_failure(
        &self,
        slug: &str,
        now: DateTime<Utc>,
        refresh_interval_secs: u64,
        error: String,
    ) -> Duration {
        let mut cache = self.rule_set_cache.write().await;
        let entry = cache.entry(slug.to_owned()).or_default();

        entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
        let retry_delay = next_retry_backoff(entry.consecutive_failures, refresh_interval_secs);

        entry.last_attempt_at = Some(now.to_rfc3339());
        entry.next_sync_at = Some(next_sync_timestamp(now, retry_delay));
        entry.last_error = Some(error.clone());

        warn!(
            slug = %slug,
            consecutive_failures = entry.consecutive_failures,
            retry_in_secs = retry_delay.as_secs(),
            has_stale_snapshot = entry.compiled.is_some(),
            error = %error,
            "rule-set sync failed; scheduled backoff retry"
        );

        retry_delay
    }

    /// Recompiles any authored rule sets that transitively depend on `changed_slug`,
    /// ordered bottom-up via [`PolicyGraph::dependent_rule_sets_topological`].
    async fn recompile_dependent_authored_rule_sets(&self, changed_slug: &str) {
        let Ok(specs) = self.store.list_rule_sets().await else {
            return;
        };

        let spec_refs: Vec<&RuleSetSpec> = specs.iter().collect();
        let graph = PolicyGraph::build(&spec_refs, &[], &[]);
        let dependents = graph.dependent_rule_sets_topological(changed_slug);

        if dependents.is_empty() {
            return;
        }

        let by_slug: HashMap<&str, &RuleSetSpec> =
            specs.iter().map(|s| (s.slug.as_str(), s)).collect();

        for dep_slug in dependents {
            let Some(RuleSetSpec {
                source: RuleSetSource::Authored { items },
                ..
            }) = by_slug.get(dep_slug.as_str())
            else {
                continue;
            };

            let Ok(resolver) = self.build_resolver_snapshot().await else {
                return;
            };

            let id = CanonicalId(format!("rule-set:{dep_slug}"));
            let (compiled, _diags) =
                compile_authored_rule_set(&dep_slug, Some(&id), items, &resolver);
            let content_sha256 = compiled_content_sha256(&compiled);

            self.rule_set_cache.write().await.insert(
                dep_slug,
                CachedRuleSet {
                    compiled: Some(Arc::new(compiled)),
                    content_sha256: Some(content_sha256),
                    ..CachedRuleSet::default()
                },
            );
        }
    }

    /// Refreshes all synced rule-sets whose scheduled `next_sync_at` has elapsed
    /// (or which have never been attempted).
    pub async fn sync_due_rule_sets(&self) -> usize {
        let Ok(specs) = self.store.list_rule_sets().await else {
            return 0;
        };

        let now = Utc::now();
        let mut attempted = 0usize;

        for spec in specs {
            if !matches!(spec.source, RuleSetSource::Synced { .. }) {
                continue;
            }

            let due = {
                let cache = self.rule_set_cache.read().await;
                match cache.get(&spec.slug).and_then(|e| e.next_sync_at) {
                    Some(next) => now >= next,
                    None => true,
                }
            };

            if due {
                let _guard = self.sync_lock_for(&spec.slug).lock_owned().await;
                if self.sync_rule_set_locked(&spec.slug).await.is_ok() {
                    attempted += 1;
                }
            }
        }

        attempted
    }

    /// Dedicated background scheduler for synced rule-sets backed by [`DelayQueue`]
    /// and bounded concurrency (`Semaphore`), decoupled from edge reconciliation.
    pub async fn run_rule_set_scheduler(&self) {
        let Some(mut rx) = self.rule_set_scheduler.rx.lock().await.take() else {
            return;
        };

        let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_RULE_SET_SYNCS));
        let mut queue: DelayQueue<String> = DelayQueue::new();
        let mut keys: HashMap<String, delay_queue::Key> = HashMap::new();
        let mut in_flight_slugs: HashSet<String> = HashSet::new();
        let mut requeue_immediate: HashSet<String> = HashSet::new();
        let mut in_flight = FuturesUnordered::new();

        // Warm all configured synced rule sets on startup with a gentle stagger.
        if let Ok(specs) = self.store.list_rule_sets().await {
            let mut synced_idx = 0u64;

            for spec in specs {
                if matches!(spec.source, RuleSetSource::Synced { .. }) {
                    let delay = Duration::from_millis(synced_idx * STARTUP_STAGGER_MS);
                    schedule_slug(&mut queue, &mut keys, spec.slug, delay);
                    synced_idx += 1;
                }
            }
        }

        let mut reconcile_tick =
            tokio::time::interval(Duration::from_secs(SCHEDULER_RECONCILE_SECS));
        reconcile_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
        // Consume the immediate first tick since we already loaded specs above.
        reconcile_tick.tick().await;

        loop {
            tokio::select! {
                maybe_cmd = rx.recv() => {
                    let Some(cmd) = maybe_cmd else {
                        break;
                    };

                    match cmd {
                        RuleSetScheduleCmd::SyncNow(slug) => {
                            if in_flight_slugs.contains(&slug) {
                                requeue_immediate.insert(slug);
                            } else {
                                schedule_slug(&mut queue, &mut keys, slug, Duration::ZERO);
                            }
                        }
                        RuleSetScheduleCmd::Reschedule(slug) => {
                            if in_flight_slugs.contains(&slug) {
                                continue;
                            }

                            if let Some(delay) = self.remaining_delay_for(&slug).await {
                                schedule_slug(&mut queue, &mut keys, slug, delay);
                            } else {
                                remove_scheduled(&mut queue, &mut keys, &slug);
                            }
                        }
                        RuleSetScheduleCmd::Remove(slug) => {
                            requeue_immediate.remove(&slug);
                            remove_scheduled(&mut queue, &mut keys, &slug);
                        }
                    }
                }
                Some(expired) = queue.next(), if !queue.is_empty() => {
                    let slug = expired.into_inner();
                    keys.remove(&slug);

                    if !in_flight_slugs.insert(slug.clone()) {
                        continue;
                    }

                    let permit_sem = Arc::clone(&semaphore);
                    in_flight.push(async move {
                        let _permit = permit_sem.acquire_owned().await;
                        let _guard = self.sync_lock_for(&slug).lock_owned().await;
                        let next_delay = self
                            .sync_rule_set_locked(&slug)
                            .await
                            .ok()
                            .flatten();

                        (slug, next_delay)
                    });
                }
                Some((slug, next_delay)) = in_flight.next(), if !in_flight.is_empty() => {
                    in_flight_slugs.remove(&slug);

                    if requeue_immediate.remove(&slug) {
                        schedule_slug(&mut queue, &mut keys, slug, Duration::ZERO);
                    } else if let Some(delay) = next_delay {
                        schedule_slug(&mut queue, &mut keys, slug, delay);
                    }
                }
                _ = reconcile_tick.tick() => {
                    let Ok(specs) = self.store.list_rule_sets().await else {
                        continue;
                    };

                    let synced_slugs: HashSet<String> = specs
                        .into_iter()
                        .filter(|s| matches!(s.source, RuleSetSource::Synced { .. }))
                        .map(|s| s.slug)
                        .collect();

                    let stale_keys: Vec<String> = keys
                        .keys()
                        .filter(|slug| !synced_slugs.contains(*slug))
                        .cloned()
                        .collect();

                    for slug in stale_keys {
                        remove_scheduled(&mut queue, &mut keys, &slug);
                    }

                    for slug in synced_slugs {
                        if !keys.contains_key(&slug) && !in_flight_slugs.contains(&slug) {
                            let delay = self
                                .remaining_delay_for(&slug)
                                .await
                                .unwrap_or(Duration::ZERO);
                            schedule_slug(&mut queue, &mut keys, slug, delay);
                        }
                    }
                }
            }
        }
    }

    async fn remaining_delay_for(&self, slug: &str) -> Option<Duration> {
        let spec = self.store.get_rule_set(slug).await.ok().flatten()?.value;

        let RuleSetSource::Synced {
            refresh_interval_secs,
            ..
        } = spec.source
        else {
            return None;
        };

        let next = self
            .rule_set_cache
            .read()
            .await
            .get(slug)
            .and_then(|e| e.next_sync_at);

        let delay = match next {
            Some(target) => {
                let remaining = target - Utc::now();
                remaining.to_std().unwrap_or(Duration::ZERO)
            }
            None => Duration::from_secs(refresh_interval_secs),
        };

        Some(delay)
    }

    #[instrument(skip(self), fields(slug = %slug), err)]
    pub async fn rule_set_entries(
        &self,
        slug: &str,
        query: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> Result<RuleSetEntriesPage, ServiceError> {
        let slug = slug.trim();
        validate_slug(slug)?;

        if self.store.get_rule_set(slug).await?.is_none() {
            return Err(ServiceError::NotFound(format!("rule-set `{slug}`")));
        }

        let resolver = self.build_resolver_snapshot().await?;
        let compiled = resolver
            .resolve_compiled(slug)
            .unwrap_or_else(|| Arc::new(CompiledRuleSet::default()));
        let needle = query
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(str::to_ascii_lowercase);

        let formatted = format_compiled_buh(&compiled);
        let formatted_lines: Vec<String> = formatted
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .filter(|line| {
                needle
                    .as_ref()
                    .is_none_or(|q| line.to_ascii_lowercase().contains(q))
            })
            .map(ToOwned::to_owned)
            .collect();

        let total = formatted_lines.len();
        let clamped_limit = limit.clamp(1, 500);
        let page = formatted_lines
            .into_iter()
            .skip(offset)
            .take(clamped_limit)
            .collect();

        Ok(RuleSetEntriesPage {
            slug: slug.to_owned(),
            total,
            offset,
            limit: clamped_limit,
            entries: page,
        })
    }

    /// Returns the full compiled payload of a rule set in the requested dialect
    /// (`buh`, `mihomo`, or `sing-box`), backed by the byte-weighted Moka render cache.
    #[instrument(skip(self), fields(slug = %slug, format = %format), err)]
    pub async fn compiled_rule_set_content(
        &self,
        slug: &str,
        format: CompiledRuleSetFormat,
    ) -> Result<CompiledRuleSetContent, ServiceError> {
        let slug = slug.trim();
        validate_slug(slug)?;

        let spec = self
            .store
            .get_rule_set(slug)
            .await?
            .map(|v| v.value)
            .ok_or_else(|| ServiceError::NotFound(format!("rule-set `{slug}`")))?;

        let resolver = self.build_resolver_snapshot().await?;
        let status = {
            let cache = self.rule_set_cache.read().await;
            build_rule_set_status(&spec, cache.get(slug), &resolver)
        };
        let compiled = resolver
            .resolve_compiled(slug)
            .unwrap_or_else(|| Arc::new(CompiledRuleSet::default()));

        let has_snapshot = status.synced || status.stale;
        let safe_stem = sanitize_filename(slug);

        let (content_type, filename, content) = if !has_snapshot {
            match format {
                CompiledRuleSetFormat::Buh => (
                    "text/plain; charset=utf-8".to_owned(),
                    format!("{safe_stem}.buh"),
                    String::new(),
                ),
                CompiledRuleSetFormat::Mihomo => (
                    "text/plain; charset=utf-8".to_owned(),
                    format!("{safe_stem}.txt"),
                    String::new(),
                ),
                CompiledRuleSetFormat::SingBox => (
                    "application/json; charset=utf-8".to_owned(),
                    format!("{safe_stem}.json"),
                    String::new(),
                ),
            }
        } else {
            let cache_hash = status
                .content_sha256
                .clone()
                .unwrap_or_else(|| compiled_content_sha256(&compiled));

            match format {
                CompiledRuleSetFormat::Buh => {
                    let key = (slug.to_owned(), cache_hash, "buh".to_owned());
                    let bytes = self
                        .feed_render_cache
                        .get_with(key, || Bytes::from(format_compiled_buh(&compiled)));
                    (
                        "text/plain; charset=utf-8".to_owned(),
                        format!("{safe_stem}.buh"),
                        String::from_utf8_lossy(&bytes).into_owned(),
                    )
                }
                CompiledRuleSetFormat::Mihomo => {
                    let feed = self
                        .render_feed_cached("mihomo", &compiled, Some(&cache_hash))?
                        .ok_or_else(|| {
                            ServiceError::Internal("mihomo client failed rendering feed".to_owned())
                        })?;
                    (feed.content_type.to_owned(), feed.filename, feed.body)
                }
                CompiledRuleSetFormat::SingBox => {
                    let feed = self
                        .render_feed_cached("sing-box", &compiled, Some(&cache_hash))?
                        .ok_or_else(|| {
                            ServiceError::Internal(
                                "sing-box client failed rendering feed".to_owned(),
                            )
                        })?;
                    (feed.content_type.to_owned(), feed.filename, feed.body)
                }
            }
        };

        Ok(CompiledRuleSetContent {
            slug: slug.to_owned(),
            format,
            content_type,
            filename,
            content_sha256: status.content_sha256,
            raw_count: status.raw_count,
            compacted_count: status.compacted_count,
            synced: status.synced,
            stale: status.stale,
            last_synced_at: status.last_synced_at,
            content,
        })
    }

    /// One-shot import of rules or headless matchers from pasted content or an HTTPS URL.
    #[instrument(skip(self, content), err)]
    pub async fn import_rules(
        &self,
        format: FeedFormat,
        content: Option<&str>,
        url: Option<&str>,
        action: Option<RouteAction>,
    ) -> Result<ImportedRulesView, ServiceError> {
        let raw_text = match (content, url) {
            (Some(text), _) if !text.trim().is_empty() => text.to_owned(),
            (_, Some(u)) if !u.trim().is_empty() => self.catalog.fetch_text(u).await?,
            _ => {
                return Err(ServiceError::Domain(domain::DomainError::InvalidImport(
                    "provide either `content` or `url`".to_owned(),
                )));
            }
        };

        let default_kind = url
            .map(|u| infer_rule_set_kind(u, None))
            .unwrap_or(RuleSetKind::Domain);
        let default_action = action.unwrap_or(RouteAction::Proxy);

        let imported = self
            .clients
            .import_feed(format, &raw_text, default_kind, default_action)?;

        if action.is_some() {
            let mut rules = imported.rules;

            if rules.is_empty() && !imported.matchers.is_empty() {
                rules = imported
                    .matchers
                    .into_iter()
                    .map(|m| Rule::new(m, default_action))
                    .collect();
            }

            let raw_count = rules.len();
            let bundle_items: Vec<BundleItem> =
                rules.iter().cloned().map(BundleItem::Rule).collect();
            let dsl = format_bundle_items(&bundle_items);

            Ok(ImportedRulesView {
                rules,
                matchers: Vec::new(),
                dsl,
                raw_count,
                compacted_count: raw_count,
                diagnostics: imported.diagnostics,
            })
        } else {
            let raw_matchers: Vec<RuleMatcher> = if !imported.matchers.is_empty() {
                imported.matchers
            } else {
                imported.rules.into_iter().map(|r| r.matcher).collect()
            };
            let raw_count = raw_matchers.len();
            let compiled = compact_matchers("imported", None, &raw_matchers);
            let diags = imported.diagnostics;
            let dsl = format_compiled_buh(&compiled);

            Ok(ImportedRulesView {
                rules: Vec::new(),
                matchers: compiled.matchers,
                dsl,
                raw_count,
                compacted_count: compiled.compacted_count,
                diagnostics: diags,
            })
        }
    }
}

fn schedule_slug(
    queue: &mut DelayQueue<String>,
    keys: &mut HashMap<String, delay_queue::Key>,
    slug: String,
    delay: Duration,
) {
    if let Some(existing) = keys.get(&slug) {
        queue.reset(existing, delay);
    } else {
        let key = queue.insert(slug.clone(), delay);
        keys.insert(slug, key);
    }
}

fn remove_scheduled(
    queue: &mut DelayQueue<String>,
    keys: &mut HashMap<String, delay_queue::Key>,
    slug: &str,
) {
    if let Some(key) = keys.remove(slug) {
        queue.remove(&key);
    }
}

fn cold_synced_placeholder(
    slug: &str,
    url: &str,
    geo_alias: Option<&domain::GeoTag>,
) -> CompiledRuleSet {
    CompiledRuleSet {
        slug: slug.to_owned(),
        geo_alias: geo_alias.cloned(),
        hint_kind: Some(infer_rule_set_kind(url, geo_alias)),
        opaque: true,
        ..CompiledRuleSet::default()
    }
}

fn format_compiled_buh(compiled: &CompiledRuleSet) -> String {
    let items: Vec<RuleSetItem> = compiled
        .matchers
        .iter()
        .cloned()
        .map(RuleSetItem::Matcher)
        .collect();

    format_rule_set_items(&items)
}

fn compiled_content_sha256(compiled: &CompiledRuleSet) -> String {
    sha256_hex(&format_compiled_buh(compiled))
}

fn next_retry_backoff(consecutive_failures: u32, refresh_interval_secs: u64) -> Duration {
    let max_secs = refresh_interval_secs.clamp(1, MAX_RETRY_BACKOFF_SECS);
    let min_secs = MIN_RETRY_BACKOFF_SECS.min(max_secs);
    let max_delay = Duration::from_secs(max_secs);

    let builder = ExponentialBuilder::default()
        .with_min_delay(Duration::from_secs(min_secs))
        .with_max_delay(max_delay)
        .with_factor(2.0)
        .with_max_times(32)
        .with_jitter();

    let attempt_idx = consecutive_failures.saturating_sub(1) as usize;
    builder.build().nth(attempt_idx).unwrap_or(max_delay)
}

fn jitter_refresh_delay(refresh_interval_secs: u64) -> Duration {
    let base = refresh_interval_secs.max(1);

    if base < 20 {
        return Duration::from_secs(base);
    }

    let spread = (base / 20).max(1);
    let offset = rand::rng().random_range(0..=spread);

    Duration::from_secs(base.saturating_add(offset))
}

fn next_sync_timestamp(now: DateTime<Utc>, delay: Duration) -> DateTime<Utc> {
    let delta = ChronoDuration::from_std(delay).unwrap_or_else(|_| ChronoDuration::hours(24));

    now + delta
}

fn build_rule_set_status(
    spec: &RuleSetSpec,
    cached: Option<&CachedRuleSet>,
    resolver: &StoreSnapshotResolver,
) -> RuleSetStatus {
    if let Some(entry) = cached {
        let has_snapshot = entry.compiled.is_some();
        let has_error = entry.last_error.is_some();

        return RuleSetStatus {
            synced: has_snapshot && !has_error,
            stale: has_snapshot && has_error,
            last_synced_at: entry.last_synced_at.clone(),
            last_attempt_at: entry.last_attempt_at.clone(),
            next_sync_at: entry.next_sync_at.map(|ts| ts.to_rfc3339()),
            consecutive_failures: entry.consecutive_failures,
            content_sha256: entry.content_sha256.clone(),
            raw_count: entry.compiled.as_ref().map_or(0, |c| c.raw_count),
            compacted_count: entry.compiled.as_ref().map_or(0, |c| c.compacted_count),
            domain_count: entry.compiled.as_ref().map_or(0, |c| c.domain_count),
            ip_cidr_count: entry.compiled.as_ref().map_or(0, |c| c.ip_cidr_count),
            other_count: entry.compiled.as_ref().map_or(0, |c| c.other_count),
            last_error: entry.last_error.clone(),
        };
    }

    if let RuleSetSource::Authored { items } = &spec.source {
        let id = CanonicalId(format!("rule-set:{}", spec.slug));
        let (compiled, _diagnostics) =
            compile_authored_rule_set(&spec.slug, Some(&id), items, resolver);
        let content_sha256 = compiled_content_sha256(&compiled);

        return RuleSetStatus {
            synced: true,
            stale: false,
            last_synced_at: None,
            last_attempt_at: None,
            next_sync_at: None,
            consecutive_failures: 0,
            content_sha256: Some(content_sha256),
            raw_count: compiled.raw_count,
            compacted_count: compiled.compacted_count,
            domain_count: compiled.domain_count,
            ip_cidr_count: compiled.ip_cidr_count,
            other_count: compiled.other_count,
            last_error: None,
        };
    }

    RuleSetStatus::default()
}

fn infer_rule_set_kind(url: &str, geo_alias: Option<&domain::GeoTag>) -> RuleSetKind {
    if let Some(tag) = geo_alias {
        return match tag.kind {
            domain::GeoTagKind::Geoip => RuleSetKind::IpCidr,
            domain::GeoTagKind::Geosite => RuleSetKind::Domain,
        };
    }

    let lower = url.to_ascii_lowercase();

    if lower.contains("geoip") || lower.contains("cidr") || lower.contains("ip-") {
        RuleSetKind::IpCidr
    } else {
        RuleSetKind::Domain
    }
}
