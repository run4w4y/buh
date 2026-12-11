//! Shared contract assertions run against every [`Store`] implementation.

use domain::{
    BundleItem, DeviceSpec, HysteriaEndpoint, NodeConfig, NodeOverride, RouteAction, Rule,
    RuleBundle, RuleMatcher, RuleSetItem, RuleSetSource, RuleSetSpec, XrayEndpoint,
};
use store_core::{ManagedNodeStore, Store, StoreError, StoredDevice};

pub async fn assert_store_contract(store: &(impl Store + ManagedNodeStore)) {
    store.ping().await.expect("ping");

    assert_managed_nodes_crud_and_cas(store).await;
    assert_node_overrides_crud_and_cas(store).await;
    assert_rule_sets_crud_and_cas(store).await;
    assert_bundles_crud_and_ordering(store).await;
    assert_devices_crud_and_cas(store).await;
}

async fn assert_rule_sets_crud_and_cas(store: &impl Store) {
    assert!(
        store
            .list_rule_sets()
            .await
            .expect("initial sets")
            .is_empty()
    );

    let set = RuleSetSpec::builder()
        .slug("ads")
        .name("Ads")
        .source(RuleSetSource::Authored {
            items: vec![RuleSetItem::Matcher(RuleMatcher::DomainSuffix(
                "doubleclick.net".to_owned(),
            ))],
        })
        .build();

    store
        .save_rule_set(&set, Some(0))
        .await
        .expect("initial rule set save");

    let listed = store.list_rule_sets().await.expect("list rule sets");
    assert_eq!(listed, vec![set.clone()]);

    let loaded = store
        .get_rule_set("ads")
        .await
        .expect("get rule set")
        .expect("rule set exists");
    assert_eq!(loaded.value, set);
    assert!(loaded.revision > 0);

    let conflict = store.save_rule_set(&set, Some(0)).await;
    assert!(matches!(conflict, Err(StoreError::Conflict(_))));

    store
        .save_rule_set(&set, Some(loaded.revision))
        .await
        .expect("save rule set with current revision");

    store.delete_rule_set("ads").await.expect("delete rule set");
    assert!(store.get_rule_set("ads").await.unwrap().is_none());
}

async fn assert_managed_nodes_crud_and_cas(store: &impl ManagedNodeStore) {
    assert!(store.list_managed_nodes().await.unwrap().is_empty());

    let node = NodeConfig::builder()
        .id("primary")
        .code("us")
        .label("Primary")
        .address("203.0.113.10")
        .hysteria(HysteriaEndpoint::builder().sni("sync.example.com").build())
        .xray(XrayEndpoint::builder().sni("www.example.com").build())
        .build();

    store
        .save_managed_node(&node, Some(0))
        .await
        .expect("initial managed node save with expected=0");

    let listed = store
        .list_managed_nodes()
        .await
        .expect("list managed nodes");
    assert_eq!(listed, vec![node.clone()]);

    let loaded = store
        .get_managed_node("primary")
        .await
        .expect("get managed node")
        .expect("node exists");
    assert_eq!(loaded.value, node);
    assert!(loaded.revision > 0);

    let conflict = store.save_managed_node(&node, Some(0)).await;
    assert!(matches!(conflict, Err(StoreError::Conflict(_))));

    store
        .save_managed_node(&node, Some(loaded.revision))
        .await
        .expect("save with current revision");

    store
        .delete_managed_node("primary")
        .await
        .expect("delete managed node");
    assert!(store.get_managed_node("primary").await.unwrap().is_none());
}

async fn assert_node_overrides_crud_and_cas(store: &impl Store) {
    assert!(store.list_node_overrides().await.unwrap().is_empty());

    let ov = NodeOverride::builder()
        .node_id("host1")
        .label("Custom US")
        .enabled(false)
        .build();

    store
        .save_node_override(&ov, Some(0))
        .await
        .expect("initial override save");

    let listed = store
        .list_node_overrides()
        .await
        .expect("list node overrides");
    assert_eq!(listed, vec![ov.clone()]);

    let loaded = store
        .get_node_override("host1")
        .await
        .expect("get override")
        .expect("override exists");
    assert_eq!(loaded.value, ov);

    let conflict = store.save_node_override(&ov, Some(0)).await;
    assert!(matches!(conflict, Err(StoreError::Conflict(_))));

    store
        .delete_node_override("host1")
        .await
        .expect("delete override");
    assert!(store.get_node_override("host1").await.unwrap().is_none());
}

async fn assert_bundles_crud_and_ordering(store: &impl Store) {
    let later = RuleBundle::builder()
        .slug("z-late")
        .name("Late")
        .items(vec![BundleItem::Rule(Rule::new(
            RuleMatcher::DomainSuffix("example.org".to_owned()),
            RouteAction::Proxy,
        ))])
        .build();
    let earlier = RuleBundle::builder().slug("a-early").name("Early").build();

    store.save_bundle(&later, Some(0)).await.expect("save late");
    store
        .save_bundle(&earlier, Some(0))
        .await
        .expect("save early");

    let listed = store.list_bundles().await.expect("list bundles");
    let slugs: Vec<&str> = listed.iter().map(|b| b.slug.as_str()).collect();
    assert_eq!(slugs, vec!["a-early", "z-late"]);

    let loaded = store
        .get_bundle("z-late")
        .await
        .expect("get bundle")
        .expect("bundle exists");
    assert_eq!(loaded.value, later);

    let conflict = store.save_bundle(&later, Some(0)).await;
    assert!(matches!(conflict, Err(StoreError::Conflict(_))));

    store.delete_bundle("z-late").await.expect("delete bundle");
    assert!(store.get_bundle("z-late").await.unwrap().is_none());
}

async fn assert_devices_crud_and_cas(store: &impl Store) {
    let first = StoredDevice {
        id: "dev-1".to_owned(),
        spec: DeviceSpec::builder().name("Work-PC").build(),
        token_sha256: "hash-1".to_owned(),
        encrypted_credentials: "vault:v1:abc".to_owned(),
        created_at: "2026-01-01T00:00:00Z".to_owned(),
        updated_at: "2026-01-01T00:00:00Z".to_owned(),
    };
    let second = StoredDevice {
        id: "dev-2".to_owned(),
        spec: DeviceSpec::builder().name("android-phone").build(),
        token_sha256: "hash-2".to_owned(),
        encrypted_credentials: "vault:v1:def".to_owned(),
        created_at: "2026-01-01T00:00:00Z".to_owned(),
        updated_at: "2026-01-01T00:00:00Z".to_owned(),
    };

    store
        .save_device(&first, Some(0))
        .await
        .expect("save first device");
    store
        .save_device(&second, Some(0))
        .await
        .expect("save second device");

    let listed = store.list_devices().await.expect("list devices");
    let names: Vec<&str> = listed.iter().map(|d| d.spec.name.as_str()).collect();
    assert_eq!(names, vec!["android-phone", "Work-PC"]);

    let loaded = store
        .get_device("dev-1")
        .await
        .expect("get device")
        .expect("device exists");
    assert_eq!(loaded.value.spec.name, "Work-PC");

    let conflict = store.save_device(&first, Some(0)).await;
    assert!(matches!(conflict, Err(StoreError::Conflict(_))));

    store.delete_device("dev-1").await.expect("delete device");
    assert!(store.get_device("dev-1").await.unwrap().is_none());
}
