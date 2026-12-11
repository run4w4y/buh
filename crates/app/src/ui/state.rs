use dioxus::prelude::*;
use domain::{
    ClientFormatInfo, ConfigDiagnostic, DeviceGraphRef, DeviceSummary, EdgeProtocol,
    EdgeSyncStatus, NodeView, NodesOverview, PolicyGraph, RouteAction, RuleBundle, RuleSetSpec,
    RuleSetView, SessionInfo,
};
use rules_opt::WorkspaceResolver;
use serde::{Deserialize, Serialize};
use ui_kit::{IconName, StatusTone};

#[derive(Debug, Clone, Default, PartialEq, Eq, Store)]
pub struct SessionState {
    pub authenticated: bool,
    pub username: String,
    pub csrf_token: String,
}

impl From<SessionInfo> for SessionState {
    fn from(info: SessionInfo) -> Self {
        Self {
            authenticated: info.authenticated,
            username: info.username.unwrap_or_else(|| "admin".to_owned()),
            csrf_token: info.csrf_token.unwrap_or_default(),
        }
    }
}

#[store(pub)]
impl<Lens> Store<SessionState, Lens> {
    fn set_session(&mut self, info: SessionInfo) {
        self.set(SessionState::from(info));
    }

    fn clear(&mut self) {
        self.set(SessionState::default());
    }
}

/// Imported DSL snippet handed off from the import sheet to a bundle or rule-set editor.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportedDslPayload {
    pub dsl: String,
    pub raw_count: usize,
    pub compacted_count: usize,
    #[serde(default)]
    pub diagnostics: Vec<ConfigDiagnostic>,
}

#[derive(Debug, Clone, Default, PartialEq, Store)]
pub struct ConsoleData {
    pub devices: Vec<DeviceSummary>,
    pub bundles: Vec<RuleBundle>,
    pub rule_sets: Vec<RuleSetView>,
    pub client_formats: Vec<ClientFormatInfo>,
    pub nodes: Vec<NodeView>,
    pub can_manage_nodes: bool,
    pub has_node_sources: bool,
}

#[derive(Clone, Copy)]
pub struct ConsoleCache {
    pub data: Store<ConsoleData>,
    refresh_rule_sets: Action<(), ()>,
    pending_bundle_import: Signal<Option<ImportedDslPayload>>,
}

impl ConsoleCache {
    pub fn new(
        data: Store<ConsoleData>,
        refresh_rule_sets: Action<(), ()>,
        pending_bundle_import: Signal<Option<ImportedDslPayload>>,
    ) -> Self {
        Self {
            data,
            refresh_rule_sets,
            pending_bundle_import,
        }
    }

    pub fn set_devices(&mut self, devices: Vec<DeviceSummary>) {
        self.data.devices().set(devices);
    }

    pub fn upsert_device(&mut self, device: DeviceSummary) {
        self.data.devices().with_mut(|devices| {
            if let Some(existing) = devices.iter_mut().find(|item| item.id == device.id) {
                *existing = device;
            } else {
                devices.push(device);
            }
        });
    }

    pub fn remove_device(&mut self, id: &str) {
        self.data
            .devices()
            .with_mut(|devices| devices.retain(|item| item.id != id));
    }

    pub fn set_pending_bundle_import(&mut self, payload: ImportedDslPayload) {
        self.pending_bundle_import.set(Some(payload));
    }

    pub fn take_pending_bundle_import(&mut self) -> Option<ImportedDslPayload> {
        self.pending_bundle_import.write().take()
    }

    pub fn invalidate_rule_sets(&mut self) {
        self.refresh_rule_sets.call();
    }

    pub fn upsert_bundle(&mut self, bundle: RuleBundle) {
        self.data.bundles().with_mut(|bundles| {
            if let Some(existing) = bundles.iter_mut().find(|item| item.slug == bundle.slug) {
                *existing = bundle;
            } else {
                bundles.push(bundle);
            }
        });
    }

    pub fn remove_bundle(&mut self, slug: &str) {
        self.data
            .bundles()
            .with_mut(|bundles| bundles.retain(|item| item.slug != slug));
    }

    pub fn upsert_rule_set(&mut self, set: RuleSetView) {
        self.data.rule_sets().with_mut(|sets| {
            if let Some(existing) = sets.iter_mut().find(|item| item.spec.slug == set.spec.slug) {
                *existing = set;
            } else {
                sets.push(set);
                sets.sort_by(|a, b| a.spec.slug.cmp(&b.spec.slug));
            }
        });
    }

    pub fn remove_rule_set(&mut self, slug: &str) {
        self.data
            .rule_sets()
            .with_mut(|sets| sets.retain(|item| item.spec.slug != slug));
    }

    pub fn set_nodes(&mut self, nodes: Vec<NodeView>) {
        self.data.nodes().set(nodes);
    }

    pub fn upsert_node(&mut self, node: NodeView) {
        self.data.nodes().with_mut(|nodes| {
            if let Some(existing) = nodes
                .iter_mut()
                .find(|item| item.config.id == node.config.id)
            {
                *existing = node;
            } else {
                nodes.push(node);
            }
        });
    }

    pub fn remove_node(&mut self, id: &str) {
        self.data
            .nodes()
            .with_mut(|nodes| nodes.retain(|item| item.config.id != id));
    }

    pub fn set_nodes_overview(&mut self, overview: &NodesOverview) {
        self.data.nodes().set(overview.nodes.clone());
        self.data.can_manage_nodes().set(overview.can_manage_nodes);
        self.data
            .has_node_sources()
            .set(!overview.sources.is_empty());
    }

    pub fn rule_set_slugs(&self) -> Vec<String> {
        self.data
            .rule_sets()
            .read()
            .iter()
            .map(|s| s.spec.slug.clone())
            .collect()
    }

    pub fn bundle_slugs(&self) -> Vec<String> {
        self.data
            .bundles()
            .read()
            .iter()
            .map(|b| b.slug.clone())
            .collect()
    }

    pub fn resolver(&self) -> WorkspaceResolver {
        let data = self.data.read();
        WorkspaceResolver::new(data.bundles.iter().cloned(), data.rule_sets.iter().cloned())
    }

    pub fn policy_graph(&self) -> PolicyGraph {
        let data = self.data.read();
        let rule_set_refs: Vec<&RuleSetSpec> = data.rule_sets.iter().map(|v| &v.spec).collect();
        let bundle_refs: Vec<&RuleBundle> = data.bundles.iter().collect();
        let device_refs: Vec<DeviceGraphRef<'_>> = data
            .devices
            .iter()
            .map(|d| DeviceGraphRef {
                id: d.id.as_str(),
                rules: None,
                included_refs: &d.included_refs,
            })
            .collect();

        PolicyGraph::build(&rule_set_refs, &bundle_refs, &device_refs)
    }
}

pub(crate) fn action_icon(action: RouteAction) -> IconName {
    match action {
        RouteAction::Proxy => IconName::ActionProxy,
        RouteAction::Direct => IconName::ActionDirect,
        RouteAction::Reject => IconName::ActionReject,
    }
}

pub(crate) fn action_tone(action: RouteAction) -> StatusTone {
    match action {
        RouteAction::Proxy => StatusTone::Primary,
        RouteAction::Direct => StatusTone::Success,
        RouteAction::Reject => StatusTone::Destructive,
    }
}

pub(crate) fn find_protocol_sync(
    statuses: &[EdgeSyncStatus],
    protocol: EdgeProtocol,
) -> Option<&EdgeSyncStatus> {
    statuses.iter().find(|st| st.protocol == Some(protocol))
}

pub(crate) fn toggle_selection(selected: &[String], id: &str) -> Vec<String> {
    let mut next = selected.to_vec();

    if let Some(pos) = next.iter().position(|item| item == id) {
        next.remove(pos);
    } else {
        next.push(id.to_owned());
    }

    next
}

pub(crate) fn set_visible_selection(
    selected: &[String],
    visible_ids: &[String],
    checked: bool,
) -> Vec<String> {
    let mut next = selected.to_vec();

    if checked {
        for id in visible_ids {
            if !next.iter().any(|existing| existing == id) {
                next.push(id.clone());
            }
        }
    } else {
        next.retain(|existing| !visible_ids.iter().any(|id| id == existing));
    }

    next
}

#[cfg(test)]
mod test {
    use super::{set_visible_selection, toggle_selection};

    #[test]
    fn toggle_selection_adds_and_removes_without_affecting_others() {
        let initial = vec!["a".to_owned(), "b".to_owned()];

        assert_eq!(
            toggle_selection(&initial, "c"),
            vec!["a".to_owned(), "b".to_owned(), "c".to_owned()]
        );
        assert_eq!(toggle_selection(&initial, "a"), vec!["b".to_owned()]);
    }

    #[test]
    fn set_visible_selection_preserves_off_page_entries() {
        let selected = vec!["off-page".to_owned(), "row-1".to_owned()];
        let visible = vec!["row-1".to_owned(), "row-2".to_owned()];

        assert_eq!(
            set_visible_selection(&selected, &visible, true),
            vec![
                "off-page".to_owned(),
                "row-1".to_owned(),
                "row-2".to_owned()
            ]
        );
        assert_eq!(
            set_visible_selection(&selected, &visible, false),
            vec!["off-page".to_owned()]
        );
    }
}
