#[cfg(test)]
mod test;

use std::collections::HashMap;

use domain::{NodeConfig, NodeOverride, RuleBundle, RuleSetSpec};
use store_core::{
    ManagedNodeStore, Store, StoreError, StoredDevice, Versioned, sort_bundles, sort_devices,
    sort_node_overrides, sort_nodes, sort_rule_sets,
};
use tokio::sync::RwLock;

#[derive(Default)]
struct State {
    next_revision: u64,
    managed_nodes: HashMap<String, Versioned<NodeConfig>>,
    node_overrides: HashMap<String, Versioned<NodeOverride>>,
    rule_sets: HashMap<String, Versioned<RuleSetSpec>>,
    bundles: HashMap<String, Versioned<RuleBundle>>,
    devices: HashMap<String, Versioned<StoredDevice>>,
}

impl State {
    fn save_entry<T: Clone>(
        next_revision: &mut u64,
        map: &mut HashMap<String, Versioned<T>>,
        prefix: &str,
        key: &str,
        value: &T,
        expected: Option<u64>,
    ) -> Result<(), StoreError> {
        let current = map.get(key).map_or(0, |entry| entry.revision);

        if let Some(expected_rev) = expected
            && expected_rev != current
        {
            return Err(StoreError::Conflict(format!("{prefix}/{key}")));
        }

        *next_revision += 1;
        map.insert(
            key.to_owned(),
            Versioned {
                value: value.clone(),
                revision: *next_revision,
            },
        );

        Ok(())
    }
}

fn list_sorted<T: Clone>(
    map: &HashMap<String, Versioned<T>>,
    sort: impl FnOnce(&mut [T]),
) -> Vec<T> {
    let mut items: Vec<T> = map.values().map(|entry| entry.value.clone()).collect();
    sort(&mut items);

    items
}

/// In-memory [`Store`] implementation with monotonic revisions and CAS checks.
#[derive(Default)]
pub struct MemoryStore {
    state: RwLock<State>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl ManagedNodeStore for MemoryStore {
    async fn list_managed_nodes(&self) -> Result<Vec<NodeConfig>, StoreError> {
        Ok(list_sorted(
            &self.state.read().await.managed_nodes,
            sort_nodes,
        ))
    }

    async fn get_managed_node(
        &self,
        id: &str,
    ) -> Result<Option<Versioned<NodeConfig>>, StoreError> {
        Ok(self.state.read().await.managed_nodes.get(id).cloned())
    }

    async fn save_managed_node(
        &self,
        node: &NodeConfig,
        expected: Option<u64>,
    ) -> Result<(), StoreError> {
        let state = &mut *self.state.write().await;
        State::save_entry(
            &mut state.next_revision,
            &mut state.managed_nodes,
            "nodes/manual",
            &node.id,
            node,
            expected,
        )
    }

    async fn delete_managed_node(&self, id: &str) -> Result<(), StoreError> {
        self.state.write().await.managed_nodes.remove(id);

        Ok(())
    }
}

impl Store for MemoryStore {
    async fn ping(&self) -> Result<(), StoreError> {
        Ok(())
    }

    async fn list_node_overrides(&self) -> Result<Vec<NodeOverride>, StoreError> {
        Ok(list_sorted(
            &self.state.read().await.node_overrides,
            sort_node_overrides,
        ))
    }

    async fn get_node_override(
        &self,
        node_id: &str,
    ) -> Result<Option<Versioned<NodeOverride>>, StoreError> {
        Ok(self.state.read().await.node_overrides.get(node_id).cloned())
    }

    async fn save_node_override(
        &self,
        override_entry: &NodeOverride,
        expected: Option<u64>,
    ) -> Result<(), StoreError> {
        let state = &mut *self.state.write().await;
        State::save_entry(
            &mut state.next_revision,
            &mut state.node_overrides,
            "nodes/overrides",
            &override_entry.node_id,
            override_entry,
            expected,
        )
    }

    async fn delete_node_override(&self, node_id: &str) -> Result<(), StoreError> {
        self.state.write().await.node_overrides.remove(node_id);

        Ok(())
    }

    async fn list_rule_sets(&self) -> Result<Vec<RuleSetSpec>, StoreError> {
        Ok(list_sorted(
            &self.state.read().await.rule_sets,
            sort_rule_sets,
        ))
    }

    async fn get_rule_set(&self, slug: &str) -> Result<Option<Versioned<RuleSetSpec>>, StoreError> {
        Ok(self.state.read().await.rule_sets.get(slug).cloned())
    }

    async fn save_rule_set(
        &self,
        rule_set: &RuleSetSpec,
        expected: Option<u64>,
    ) -> Result<(), StoreError> {
        let state = &mut *self.state.write().await;
        State::save_entry(
            &mut state.next_revision,
            &mut state.rule_sets,
            "rule_sets",
            &rule_set.slug,
            rule_set,
            expected,
        )
    }

    async fn delete_rule_set(&self, slug: &str) -> Result<(), StoreError> {
        self.state.write().await.rule_sets.remove(slug);

        Ok(())
    }

    async fn list_bundles(&self) -> Result<Vec<RuleBundle>, StoreError> {
        Ok(list_sorted(&self.state.read().await.bundles, sort_bundles))
    }

    async fn get_bundle(&self, slug: &str) -> Result<Option<Versioned<RuleBundle>>, StoreError> {
        Ok(self.state.read().await.bundles.get(slug).cloned())
    }

    async fn save_bundle(
        &self,
        bundle: &RuleBundle,
        expected: Option<u64>,
    ) -> Result<(), StoreError> {
        let state = &mut *self.state.write().await;
        State::save_entry(
            &mut state.next_revision,
            &mut state.bundles,
            "bundles",
            &bundle.slug,
            bundle,
            expected,
        )
    }

    async fn delete_bundle(&self, slug: &str) -> Result<(), StoreError> {
        self.state.write().await.bundles.remove(slug);

        Ok(())
    }

    async fn list_devices(&self) -> Result<Vec<StoredDevice>, StoreError> {
        Ok(list_sorted(&self.state.read().await.devices, sort_devices))
    }

    async fn get_device(&self, id: &str) -> Result<Option<Versioned<StoredDevice>>, StoreError> {
        Ok(self.state.read().await.devices.get(id).cloned())
    }

    async fn save_device(
        &self,
        device: &StoredDevice,
        expected: Option<u64>,
    ) -> Result<(), StoreError> {
        let state = &mut *self.state.write().await;
        State::save_entry(
            &mut state.next_revision,
            &mut state.devices,
            "devices",
            &device.id,
            device,
            expected,
        )
    }

    async fn delete_device(&self, id: &str) -> Result<(), StoreError> {
        self.state.write().await.devices.remove(id);

        Ok(())
    }
}
