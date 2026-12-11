//! Derived policy dependency graph backed by `petgraph`.
//!
//! Edges point from dependent to dependency (`from -> to`), so traversing
//! [`petgraph::visit::Reversed`] yields direct and transitive backlinks while
//! forward traversal yields all transitive rule sets and topological cascade order.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use petgraph::Direction;
use petgraph::algo::{tarjan_scc, toposort};
use petgraph::graph::{DiGraph, NodeIndex};
use petgraph::visit::{Dfs, EdgeRef, IntoEdges, Reversed};

use crate::{
    BundleItem, ImportTarget, RouteAction, RuleBundle, RuleMatcher, RuleSetItem, RuleSetSource,
    RuleSetSpec, collect_rule_set_names,
};

/// Vertex identity inside a [`PolicyGraph`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PolicyNode {
    RuleSet(String),
    Bundle(String),
    Device(String),
}

impl PolicyNode {
    pub fn id(&self) -> &str {
        match self {
            Self::RuleSet(slug) | Self::Bundle(slug) | Self::Device(slug) => slug,
        }
    }
}

/// Kind of reference connecting one policy module to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefKind {
    Use,
    BundleInclude,
    RuleSetMatcher { action: Option<RouteAction> },
}

/// Exact statement site where a dependency is referenced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefSite {
    pub kind: RefKind,
    /// 0-based statement index in the parent's `BundleItem` / `RuleSetItem` slice.
    pub item_index: Option<usize>,
    /// 1-based rule ordinal (counting `BundleItem::Rule` statements) when used in a rule.
    pub rule_number: Option<usize>,
    /// Local alias when bound via `use <slug> as <alias>`.
    pub alias: Option<String>,
    /// Short preview of the referencing statement.
    pub snippet: String,
}

/// Direct 1-hop dependent with every statement site that references the target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectDependent {
    pub node: PolicyNode,
    pub sites: Vec<RefSite>,
}

/// Indirect (2+ hop) dependent with the shortest intermediate chain leading to the target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransitiveDependent {
    pub node: PolicyNode,
    /// Intermediate nodes between `node` and the target (non-empty, excludes endpoints).
    pub via: Vec<PolicyNode>,
}

/// Combined direct and transitive reverse-dependency view for one [`PolicyNode`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Backlinks {
    pub direct: Vec<DirectDependent>,
    pub transitive: Vec<TransitiveDependent>,
}

impl Backlinks {
    pub fn is_empty(&self) -> bool {
        self.direct.is_empty() && self.transitive.is_empty()
    }
}

/// Minimal device view accepted by [`PolicyGraph::build`] on both server and WASM.
#[derive(Debug, Clone, Copy)]
pub struct DeviceGraphRef<'a> {
    pub id: &'a str,
    pub rules: Option<&'a [BundleItem]>,
    pub included_refs: &'a [String],
}

/// Directed policy dependency graph (`dependent -> dependency`).
#[derive(Debug, Clone, Default)]
pub struct PolicyGraph {
    graph: DiGraph<PolicyNode, Vec<RefSite>>,
    indices: HashMap<PolicyNode, NodeIndex>,
}

impl PolicyGraph {
    pub fn build(
        rule_sets: &[&RuleSetSpec],
        bundles: &[&RuleBundle],
        devices: &[DeviceGraphRef<'_>],
    ) -> Self {
        let known_rule_sets: HashSet<&str> = rule_sets.iter().map(|s| s.slug.as_str()).collect();
        let known_bundles: HashSet<&str> = bundles.iter().map(|b| b.slug.as_str()).collect();

        let mut pg = Self::default();

        for spec in rule_sets {
            pg.ensure_node(PolicyNode::RuleSet(spec.slug.clone()));
        }

        for bundle in bundles {
            pg.ensure_node(PolicyNode::Bundle(bundle.slug.clone()));
        }

        for device in devices {
            pg.ensure_node(PolicyNode::Device(device.id.to_owned()));
        }

        for spec in rule_sets {
            if let RuleSetSource::Authored { items } = &spec.source {
                let from = PolicyNode::RuleSet(spec.slug.clone());

                for (target_slug, sites) in collect_rule_set_item_sites(items) {
                    let target = PolicyNode::RuleSet(target_slug);
                    pg.add_edge(from.clone(), target, sites);
                }
            }
        }

        for bundle in bundles {
            let from = PolicyNode::Bundle(bundle.slug.clone());

            for (target, sites) in
                collect_bundle_item_sites(&bundle.items, &known_rule_sets, &known_bundles)
            {
                pg.add_edge(from.clone(), target, sites);
            }
        }

        for device in devices {
            let from = PolicyNode::Device(device.id.to_owned());

            if let Some(items) = device.rules {
                for (target, sites) in
                    collect_bundle_item_sites(items, &known_rule_sets, &known_bundles)
                {
                    pg.add_edge(from.clone(), target, sites);
                }
            } else {
                for slug in device.included_refs {
                    let target = classify_slug(slug, &known_rule_sets, &known_bundles, None);
                    let kind = match target {
                        PolicyNode::Bundle(_) => RefKind::BundleInclude,
                        PolicyNode::RuleSet(_) | PolicyNode::Device(_) => {
                            RefKind::RuleSetMatcher { action: None }
                        }
                    };
                    pg.add_edge(
                        from.clone(),
                        target,
                        vec![RefSite {
                            kind,
                            item_index: None,
                            rule_number: None,
                            alias: None,
                            snippet: format!("@{slug}"),
                        }],
                    );
                }
            }
        }

        pg
    }

    /// Returns direct (1-hop, with exact sites) and indirect (2+ hop, with shortest `via` path)
    /// dependents of `target`.
    pub fn backlinks(&self, target: &PolicyNode) -> Backlinks {
        let Some(&target_idx) = self.indices.get(target) else {
            return Backlinks::default();
        };

        let mut direct: Vec<DirectDependent> = self
            .graph
            .edges_directed(target_idx, Direction::Incoming)
            .map(|edge| DirectDependent {
                node: self.graph[edge.source()].clone(),
                sites: edge.weight().clone(),
            })
            .collect();
        direct.sort_by(|a, b| a.node.cmp(&b.node));

        // BFS over the reversed graph to discover shortest paths to indirect dependents.
        let reversed = Reversed(&self.graph);
        let mut queue = VecDeque::new();
        let mut parent: HashMap<NodeIndex, NodeIndex> = HashMap::new();
        let mut depth: HashMap<NodeIndex, usize> = HashMap::new();

        depth.insert(target_idx, 0);
        queue.push_back(target_idx);

        while let Some(curr) = queue.pop_front() {
            let next_depth = depth[&curr] + 1;

            for edge in reversed.edges(curr) {
                let next = edge.target();

                if depth.contains_key(&next) {
                    continue;
                }

                depth.insert(next, next_depth);
                parent.insert(next, curr);
                queue.push_back(next);
            }
        }

        let mut transitive = Vec::new();

        for (idx, d) in depth {
            if d < 2 {
                continue;
            }

            let mut via = Vec::new();
            let mut cursor = parent[&idx];

            while cursor != target_idx {
                via.push(self.graph[cursor].clone());
                cursor = parent[&cursor];
            }

            transitive.push(TransitiveDependent {
                node: self.graph[idx].clone(),
                via,
            });
        }

        transitive.sort_by(|a, b| a.node.cmp(&b.node));

        Backlinks { direct, transitive }
    }

    /// Returns all rule-set slugs transitively referenced by `source` (excluding `source` itself).
    pub fn transitive_rule_sets(&self, source: &PolicyNode) -> Vec<String> {
        let Some(&start_idx) = self.indices.get(source) else {
            return Vec::new();
        };

        let mut dfs = Dfs::new(&self.graph, start_idx);
        let mut slugs = BTreeSet::new();

        while let Some(idx) = dfs.next(&self.graph) {
            if idx == start_idx {
                continue;
            }

            if let PolicyNode::RuleSet(slug) = &self.graph[idx] {
                slugs.insert(slug.clone());
            }
        }

        slugs.into_iter().collect()
    }

    /// Returns all rule-set slugs that transitively depend on `changed_slug`, ordered
    /// bottom-up so inner rule-sets recompile before outer rule-sets that reference them.
    pub fn dependent_rule_sets_topological(&self, changed_slug: &str) -> Vec<String> {
        let target = PolicyNode::RuleSet(changed_slug.to_owned());
        let Some(&target_idx) = self.indices.get(&target) else {
            return Vec::new();
        };

        let reversed = Reversed(&self.graph);
        let mut dfs = Dfs::new(reversed, target_idx);
        let mut affected: HashSet<NodeIndex> = HashSet::new();

        while let Some(idx) = dfs.next(reversed) {
            if idx != target_idx && matches!(self.graph[idx], PolicyNode::RuleSet(_)) {
                affected.insert(idx);
            }
        }

        if affected.is_empty() {
            return Vec::new();
        }

        // Build a compact induced subgraph over the affected rule sets (dependent -> dependency),
        // then reverse its topological order so dependencies appear before dependents.
        let mut sub: DiGraph<String, ()> = DiGraph::new();
        let mut sub_map: HashMap<NodeIndex, NodeIndex> = HashMap::new();

        for &idx in &affected {
            if let PolicyNode::RuleSet(slug) = &self.graph[idx] {
                let sub_idx = sub.add_node(slug.clone());
                sub_map.insert(idx, sub_idx);
            }
        }

        for &from_idx in &affected {
            let sub_from = sub_map[&from_idx];

            for edge in self.graph.edges_directed(from_idx, Direction::Outgoing) {
                if let Some(&sub_to) = sub_map.get(&edge.target()) {
                    sub.add_edge(sub_from, sub_to, ());
                }
            }
        }

        if let Ok(mut ordered) = toposort(&sub, None) {
            ordered.reverse();
            return ordered.into_iter().map(|idx| sub[idx].clone()).collect();
        }

        // Fall back to SCC condensation order when a cyclic reference exists.
        tarjan_scc(&sub)
            .into_iter()
            .flatten()
            .map(|idx| sub[idx].clone())
            .collect()
    }

    /// Returns strongly connected components with a cycle (size > 1 or self-loop).
    pub fn cycles(&self) -> Vec<Vec<PolicyNode>> {
        tarjan_scc(&self.graph)
            .into_iter()
            .filter(|scc| {
                scc.len() > 1 || (scc.len() == 1 && self.graph.contains_edge(scc[0], scc[0]))
            })
            .map(|scc| {
                let mut nodes: Vec<PolicyNode> =
                    scc.into_iter().map(|idx| self.graph[idx].clone()).collect();
                nodes.sort();
                nodes
            })
            .collect()
    }

    fn ensure_node(&mut self, node: PolicyNode) -> NodeIndex {
        if let Some(&idx) = self.indices.get(&node) {
            return idx;
        }

        let idx = self.graph.add_node(node.clone());
        self.indices.insert(node, idx);

        idx
    }

    fn add_edge(&mut self, from: PolicyNode, to: PolicyNode, sites: Vec<RefSite>) {
        let from_idx = self.ensure_node(from);
        let to_idx = self.ensure_node(to);

        if let Some(edge_idx) = self.graph.find_edge(from_idx, to_idx) {
            self.graph[edge_idx].extend(sites);
        } else {
            self.graph.add_edge(from_idx, to_idx, sites);
        }
    }
}

fn classify_slug(
    slug: &str,
    known_rule_sets: &HashSet<&str>,
    known_bundles: &HashSet<&str>,
    prefer_bundle: Option<bool>,
) -> PolicyNode {
    match prefer_bundle {
        Some(true) => {
            if known_bundles.contains(slug) || !known_rule_sets.contains(slug) {
                PolicyNode::Bundle(slug.to_owned())
            } else {
                PolicyNode::RuleSet(slug.to_owned())
            }
        }
        Some(false) => {
            if known_rule_sets.contains(slug) || !known_bundles.contains(slug) {
                PolicyNode::RuleSet(slug.to_owned())
            } else {
                PolicyNode::Bundle(slug.to_owned())
            }
        }
        None => {
            if known_bundles.contains(slug) {
                PolicyNode::Bundle(slug.to_owned())
            } else {
                PolicyNode::RuleSet(slug.to_owned())
            }
        }
    }
}

fn collect_rule_set_item_sites(items: &[RuleSetItem]) -> BTreeMap<String, Vec<RefSite>> {
    let mut aliases: HashMap<&str, (&str, Option<&str>)> = HashMap::new();
    let mut use_only: BTreeMap<String, Vec<RefSite>> = BTreeMap::new();
    let mut active: BTreeMap<String, Vec<RefSite>> = BTreeMap::new();

    for (idx, item) in items.iter().enumerate() {
        match item {
            RuleSetItem::Use(decl) => {
                let ImportTarget::Slug(slug) = &decl.target else {
                    continue;
                };

                let bound = decl.alias.as_deref().unwrap_or(slug.as_str());
                aliases.insert(bound, (slug.as_str(), decl.alias.as_deref()));

                let snippet = match &decl.alias {
                    Some(alias) => format!("use {slug} as {alias}"),
                    None => format!("use {slug}"),
                };
                use_only.entry(slug.clone()).or_default().push(RefSite {
                    kind: RefKind::Use,
                    item_index: Some(idx),
                    rule_number: None,
                    alias: decl.alias.clone(),
                    snippet,
                });
            }
            RuleSetItem::Matcher(matcher) => {
                let mut names = Vec::new();
                collect_rule_set_names(matcher, &mut names);

                for name in names {
                    let (target_slug, alias) = aliases.get(name).copied().unwrap_or((name, None));
                    active
                        .entry(target_slug.to_owned())
                        .or_default()
                        .push(RefSite {
                            kind: RefKind::RuleSetMatcher { action: None },
                            item_index: Some(idx),
                            rule_number: None,
                            alias: alias.map(str::to_owned),
                            snippet: format!("@{name}"),
                        });
                }
            }
        }
    }

    for (slug, sites) in use_only {
        active.entry(slug).or_insert(sites);
    }

    active
}

fn collect_bundle_item_sites(
    items: &[BundleItem],
    known_rule_sets: &HashSet<&str>,
    known_bundles: &HashSet<&str>,
) -> BTreeMap<PolicyNode, Vec<RefSite>> {
    let mut aliases: HashMap<&str, (&str, Option<&str>)> = HashMap::new();
    let mut use_only: BTreeMap<String, Vec<RefSite>> = BTreeMap::new();
    let mut active: BTreeMap<PolicyNode, Vec<RefSite>> = BTreeMap::new();
    let mut rule_ordinal = 0usize;

    for (idx, item) in items.iter().enumerate() {
        match item {
            BundleItem::Use(decl) => {
                let ImportTarget::Slug(slug) = &decl.target else {
                    continue;
                };

                let bound = decl.alias.as_deref().unwrap_or(slug.as_str());
                aliases.insert(bound, (slug.as_str(), decl.alias.as_deref()));

                let snippet = match &decl.alias {
                    Some(alias) => format!("use {slug} as {alias}"),
                    None => format!("use {slug}"),
                };
                use_only.entry(slug.clone()).or_default().push(RefSite {
                    kind: RefKind::Use,
                    item_index: Some(idx),
                    rule_number: None,
                    alias: decl.alias.clone(),
                    snippet,
                });
            }
            BundleItem::Include { name } => {
                let (target_slug, alias) = aliases
                    .get(name.as_str())
                    .copied()
                    .unwrap_or((name.as_str(), None));
                let target = classify_slug(target_slug, known_rule_sets, known_bundles, Some(true));

                active.entry(target).or_default().push(RefSite {
                    kind: RefKind::BundleInclude,
                    item_index: Some(idx),
                    rule_number: None,
                    alias: alias.map(str::to_owned),
                    snippet: format!("@{name}"),
                });
            }
            BundleItem::Rule(rule) => {
                rule_ordinal += 1;

                let mut names = Vec::new();
                collect_rule_set_names(&rule.matcher, &mut names);

                for name in names {
                    let (target_slug, alias) = aliases.get(name).copied().unwrap_or((name, None));
                    let target =
                        classify_slug(target_slug, known_rule_sets, known_bundles, Some(false));
                    let snippet = if matches!(rule.matcher, RuleMatcher::RuleSet { .. }) {
                        format!("@{name} => {}", rule.action.as_ref())
                    } else {
                        format!("…@{name}… => {}", rule.action.as_ref())
                    };

                    active.entry(target).or_default().push(RefSite {
                        kind: RefKind::RuleSetMatcher {
                            action: Some(rule.action),
                        },
                        item_index: Some(idx),
                        rule_number: Some(rule_ordinal),
                        alias: alias.map(str::to_owned),
                        snippet,
                    });
                }
            }
        }
    }

    for (slug, sites) in use_only {
        let target = classify_slug(&slug, known_rule_sets, known_bundles, None);
        active.entry(target).or_insert(sites);
    }

    active
}

#[cfg(test)]
mod test {
    use std::collections::BTreeSet;

    use crate::{FeedFormat, Rule, UseDecl};

    use super::*;

    fn use_slug(slug: &str, alias: Option<&str>) -> UseDecl {
        UseDecl {
            target: ImportTarget::Slug(slug.to_owned()),
            alias: alias.map(str::to_owned),
        }
    }

    #[test]
    fn computes_direct_transitive_backlinks_and_topological_rule_set_cascade() {
        let synced_ads = RuleSetSpec::builder()
            .slug("geosite-ads")
            .name("GeoSite Ads")
            .source(RuleSetSource::Synced {
                url: "https://example.com/ads.yaml".to_owned(),
                format: FeedFormat::Mihomo,
                refresh_interval_secs: 86_400,
                geo_alias: None,
            })
            .build();

        let composed_ads = RuleSetSpec::builder()
            .slug("all-ads")
            .name("All Ads")
            .source(RuleSetSource::Authored {
                items: vec![
                    RuleSetItem::Use(use_slug("geosite-ads", Some("geo"))),
                    RuleSetItem::Matcher(RuleMatcher::RuleSet {
                        name: "geo".to_owned(),
                        options: BTreeSet::new(),
                    }),
                ],
            })
            .build();

        let outer_block = RuleSetSpec::builder()
            .slug("strict-block")
            .name("Strict Block")
            .source(RuleSetSource::Authored {
                items: vec![
                    RuleSetItem::Use(use_slug("all-ads", None)),
                    RuleSetItem::Matcher(RuleMatcher::RuleSet {
                        name: "all-ads".to_owned(),
                        options: BTreeSet::new(),
                    }),
                ],
            })
            .build();

        let block_bundle = RuleBundle::builder()
            .slug("block-ads")
            .name("Block Ads")
            .items(vec![
                BundleItem::Use(use_slug("strict-block", None)),
                BundleItem::Rule(Rule::new(
                    RuleMatcher::RuleSet {
                        name: "strict-block".to_owned(),
                        options: BTreeSet::new(),
                    },
                    RouteAction::Reject,
                )),
            ])
            .build();

        let base_bundle = RuleBundle::builder()
            .slug("base")
            .name("Base")
            .items(vec![
                BundleItem::Use(use_slug("block-ads", None)),
                BundleItem::Include {
                    name: "block-ads".to_owned(),
                },
            ])
            .build();

        let device_refs = vec!["base".to_owned()];
        let graph = PolicyGraph::build(
            &[&synced_ads, &composed_ads, &outer_block],
            &[&block_bundle, &base_bundle],
            &[DeviceGraphRef {
                id: "dev-1",
                rules: None,
                included_refs: &device_refs,
            }],
        );

        let ads_backlinks = graph.backlinks(&PolicyNode::RuleSet("geosite-ads".to_owned()));
        assert_eq!(ads_backlinks.direct.len(), 1);
        assert_eq!(
            ads_backlinks.direct[0].node,
            PolicyNode::RuleSet("all-ads".to_owned())
        );
        assert_eq!(
            ads_backlinks.direct[0].sites[0].alias.as_deref(),
            Some("geo")
        );
        assert_eq!(ads_backlinks.direct[0].sites[0].snippet, "@geo");

        let dev_transitive = ads_backlinks
            .transitive
            .iter()
            .find(|t| t.node == PolicyNode::Device("dev-1".to_owned()))
            .expect("device should appear as transitive dependent");
        assert_eq!(
            dev_transitive.via,
            vec![
                PolicyNode::Bundle("base".to_owned()),
                PolicyNode::Bundle("block-ads".to_owned()),
                PolicyNode::RuleSet("strict-block".to_owned()),
                PolicyNode::RuleSet("all-ads".to_owned()),
            ]
        );

        // Topological cascade must recompile `all-ads` before `strict-block`.
        assert_eq!(
            graph.dependent_rule_sets_topological("geosite-ads"),
            vec!["all-ads".to_owned(), "strict-block".to_owned()]
        );

        // Device forward traversal finds all 3 transitive rule sets.
        assert_eq!(
            graph.transitive_rule_sets(&PolicyNode::Device("dev-1".to_owned())),
            vec![
                "all-ads".to_owned(),
                "geosite-ads".to_owned(),
                "strict-block".to_owned(),
            ]
        );
        assert!(graph.cycles().is_empty());
    }
}
