use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use catalog::CatalogClient;
use clients_core::ClientCatalog;
use clients_happ::HappClient;
use clients_mihomo::MihomoClient;
use clients_singbox::SingBoxClient;
use clients_uri::UriClient;
use domain::{
    BundleItem, DevicePreset, DeviceSpec, EdgeProtocol, HysteriaEndpoint, NodeConfig, NodeHealth,
    NodeOverride, RouteAction, Rule, RuleBundle, RuleMatcher, RuleSetItem, RuleSetSource,
    RuleSetSpec, XrayEndpoint, XrayOverride,
};
use edge_core::{
    ActiveDevice, EdgeDispatcher, EdgeError, EdgeSyncReport, EdgeTarget, NoopEdgeDispatcher,
};
use nodes_api::ApiNodeSource;
use nodes_core::{CompositeNodeSource, DiscoveredNode, StaticNodeSource};
use secrets_core::MemorySecrets;
use store_memory::MemoryStore;

use crate::{BuhService, ServiceError, SubscriptionResult};

const TEST_CLIENTS: ClientCatalog =
    ClientCatalog::new(&[&MihomoClient, &SingBoxClient, &HappClient, &UriClient]);

#[derive(Default)]
struct RecordedEdgeState {
    last_reconciled: Vec<ActiveDevice>,
    revoked: Vec<String>,
}

struct RecordingEdge {
    state: Arc<Mutex<RecordedEdgeState>>,
}

impl EdgeDispatcher for RecordingEdge {
    async fn reconcile_target(
        &self,
        _target: &EdgeTarget,
        desired: &[ActiveDevice],
    ) -> Result<EdgeSyncReport, EdgeError> {
        let count = desired.len();
        self.state.lock().expect("lock").last_reconciled = desired.to_vec();

        Ok(EdgeSyncReport {
            active_users: count,
            detail: Some(format!("{count} synced")),
        })
    }

    async fn revoke_target(
        &self,
        _target: &EdgeTarget,
        device_names: &[&str],
    ) -> Result<(), EdgeError> {
        let names = device_names.iter().map(|name| (*name).to_owned());
        self.state.lock().expect("lock").revoked.extend(names);

        Ok(())
    }
}

type TestService =
    BuhService<Arc<MemoryStore>, MemorySecrets, ApiNodeSource<Arc<MemoryStore>>, RecordingEdge>;

fn build_test_service() -> (TestService, Arc<Mutex<RecordedEdgeState>>) {
    let store = Arc::new(MemoryStore::new());
    let mem_secrets = MemorySecrets::default();
    let runtime = mem_secrets.runtime.clone();
    let edge_state = Arc::new(Mutex::new(RecordedEdgeState::default()));
    let edge = RecordingEdge {
        state: Arc::clone(&edge_state),
    };

    let service = BuhService::builder()
        .store(Arc::clone(&store))
        .cipher(mem_secrets)
        .fallback_edge_targets(vec![
            EdgeTarget::builder()
                .node_id("")
                .node_label("Test Edge")
                .protocol(EdgeProtocol::Xray)
                .api_addr("http://127.0.0.1:10085")
                .build(),
        ])
        .edge_dispatcher(edge)
        .node_source(ApiNodeSource::new(store))
        .clients(TEST_CLIENTS)
        .catalog(CatalogClient::new(None).with_allow_insecure_http(true))
        .secrets(runtime)
        .public_base_url("https://edge.example.com")
        .build();

    (service, edge_state)
}

#[tokio::test]
async fn full_device_subscription_rotation_and_edge_lifecycle() {
    let (svc, edge_state) = build_test_service();

    svc.create_manual_node(
        NodeConfig::builder()
            .id("primary")
            .code("us")
            .label("US Edge")
            .address("203.0.113.10")
            .hysteria(HysteriaEndpoint::builder().sni("sync.example.com").build())
            .xray(XrayEndpoint::builder().sni("www.example.com").build())
            .build(),
    )
    .await
    .unwrap();

    svc.save_rule_set(
        RuleSetSpec::builder()
            .slug("ads")
            .name("Ads")
            .source(RuleSetSource::Authored {
                items: vec![RuleSetItem::Matcher(RuleMatcher::DomainSuffix(
                    "doubleclick.net".to_owned(),
                ))],
            })
            .build(),
    )
    .await
    .unwrap();

    svc.save_bundle(
        RuleBundle::builder()
            .slug("ai-dev")
            .name("AI Tools")
            .items(vec![
                BundleItem::Use(domain::UseDecl {
                    target: domain::ImportTarget::Slug("ads".to_owned()),
                    alias: None,
                }),
                BundleItem::Rule(Rule::new(
                    RuleMatcher::DomainSuffix("openai.com".to_owned()),
                    RouteAction::Proxy,
                )),
                BundleItem::Rule(Rule::new(
                    RuleMatcher::RuleSet {
                        name: "ads".to_owned(),
                        options: BTreeSet::new(),
                    },
                    RouteAction::Reject,
                )),
            ])
            .build(),
    )
    .await
    .unwrap();

    let created = svc
        .create_device(
            DeviceSpec::builder()
                .name("laptop")
                .preset(DevicePreset::Desktop)
                .rules(vec![
                    BundleItem::Use(domain::UseDecl {
                        target: domain::ImportTarget::Slug("ai-dev".to_owned()),
                        alias: None,
                    }),
                    BundleItem::Rule(Rule::new(
                        RuleMatcher::DomainSuffix("internal.example.org".to_owned()),
                        RouteAction::Direct,
                    )),
                    BundleItem::Include {
                        name: "ai-dev".to_owned(),
                    },
                    BundleItem::Rule(Rule::new(RuleMatcher::Match, RouteAction::Proxy)),
                ])
                .build(),
        )
        .await
        .unwrap();

    let token = created
        .subscription_url
        .rsplit_once('/')
        .unwrap()
        .1
        .to_owned();

    // Browser User-Agent receives 404.
    let browser = svc
        .serve_profile(&token, None, "Mozilla/5.0 Chrome/120")
        .await
        .unwrap();
    assert!(matches!(browser, SubscriptionResult::NotFound));

    // Clash client receives valid YAML with Hysteria password, rule, and remote rule-provider.
    let clash = svc
        .serve_profile(&token, None, "clash-verge/v2.2.3")
        .await
        .unwrap();
    let SubscriptionResult::Profile(rendered) = clash else {
        panic!("expected served profile");
    };
    assert!(
        rendered
            .body
            .contains("DOMAIN-SUFFIX,internal.example.org,DIRECT")
    );
    assert!(rendered.body.contains("DOMAIN-SUFFIX,openai.com,PERSONAL"));
    assert!(rendered.body.contains("RULE-SET,ads,REJECT"));
    assert!(rendered.body.contains("MATCH,PERSONAL"));
    assert!(
        rendered
            .body
            .find("DOMAIN-SUFFIX,internal.example.org,DIRECT")
            < rendered.body.find("DOMAIN-SUFFIX,openai.com,PERSONAL")
    );
    assert!(rendered.body.find("RULE-SET,ads,REJECT") < rendered.body.find("MATCH,PERSONAL"));

    // Serving the Mihomo rule-set feed works for the device token.
    let feed = svc
        .serve_feed(&token, "ads.txt", "clash-verge/v2.2.3", None)
        .await
        .unwrap();
    let SubscriptionResult::Feed(rendered_feed) = feed else {
        panic!("expected served feed");
    };
    assert!(rendered_feed.body.contains("+.doubleclick.net"));
    let etag = rendered_feed.etag.expect("feed etag");

    let not_modified = svc
        .serve_feed(&token, "ads.txt", "clash-verge/v2.2.3", Some(&etag))
        .await
        .unwrap();
    assert!(matches!(
        not_modified,
        SubscriptionResult::NotModified { .. }
    ));

    // Explicit ?format=happ with Happ UA renders Happ routing profile.
    let happ = svc
        .serve_profile(&token, Some("happ"), "Happ/2.4.1/iOS/123")
        .await
        .unwrap();
    let SubscriptionResult::Profile(happ_profile) = happ else {
        panic!("expected happ profile");
    };
    assert!(happ_profile.body.contains("vless://"));
    assert!(happ_profile.body.contains("hy2://"));

    // Extract rendered Hysteria2 auth string (`laptop:<pw>`) and verify auth callback.
    let hy2_auth = rendered
        .body
        .lines()
        .find_map(|line| line.trim().strip_prefix("password: "))
        .unwrap();
    assert_eq!(
        svc.verify_hysteria_auth(hy2_auth).await.as_deref(),
        Some("laptop")
    );
    assert_eq!(svc.verify_hysteria_auth("laptop:wrong").await, None);

    // Rotating subscription invalidates the previous token.
    let rotated = svc.rotate_device_subscription(&created.id).await.unwrap();
    assert_ne!(rotated.subscription_url, created.subscription_url);

    let old_fetch = svc
        .serve_profile(&token, None, "clash-verge/v2.2.3")
        .await
        .unwrap();
    assert!(matches!(old_fetch, SubscriptionResult::NotFound));

    // Rotating device credentials revokes live edge sessions and updates reconciled UUID.
    let before_uuid = edge_state.lock().unwrap().last_reconciled[0]
        .xray_uuid
        .clone();
    svc.rotate_device_credentials(&created.id).await.unwrap();
    let after_uuid = edge_state.lock().unwrap().last_reconciled[0]
        .xray_uuid
        .clone();
    assert_ne!(before_uuid, after_uuid);
    assert_eq!(edge_state.lock().unwrap().revoked, vec!["laptop"]);
    assert_eq!(svc.verify_hysteria_auth(hy2_auth).await, None);

    // Disabling device revokes active edge sessions and removes it from reconciled active list.
    svc.toggle_device(&created.id, false).await.unwrap();
    let statuses = svc.edge_statuses().await;
    assert_eq!(statuses.len(), 1);
    assert!(statuses[0].healthy);
    assert_eq!(statuses[0].active_users, 0);
    assert_eq!(edge_state.lock().unwrap().revoked, vec!["laptop", "laptop"]);
}

struct RecordingDispatcher {
    reconciled: Arc<Mutex<Vec<String>>>,
}

impl EdgeDispatcher for RecordingDispatcher {
    async fn reconcile_target(
        &self,
        target: &EdgeTarget,
        desired: &[ActiveDevice],
    ) -> Result<EdgeSyncReport, EdgeError> {
        self.reconciled
            .lock()
            .expect("lock")
            .push(format!("{}:{}", target.node_id, target.api_addr));

        Ok(EdgeSyncReport {
            active_users: desired.len(),
            detail: Some(format!("{} synced", desired.len())),
        })
    }

    async fn revoke_target(
        &self,
        _target: &EdgeTarget,
        _device_names: &[&str],
    ) -> Result<(), EdgeError> {
        Ok(())
    }
}

#[tokio::test]
async fn discovered_nodes_support_overrides_per_device_filtering_and_multi_node_sync() {
    let mem_secrets = MemorySecrets::default();
    let runtime = mem_secrets.runtime.clone();
    let reconciled = Arc::new(Mutex::new(Vec::new()));

    let source = StaticNodeSource::new(
        "nomad",
        "Nomad Cluster",
        vec![
            DiscoveredNode::builder()
                .external_id("uuid-1")
                .config(
                    NodeConfig::builder()
                        .id("host1")
                        .code("us")
                        .label("US East")
                        .address("203.0.113.10")
                        .xray(
                            XrayEndpoint::builder()
                                .sni("www.example.com")
                                .api_addr("http://10.0.0.10:24101")
                                .build(),
                        )
                        .hysteria(
                            HysteriaEndpoint::builder()
                                .sni("sync.example.com")
                                .api_addr("http://10.0.0.10:25101")
                                .build(),
                        )
                        .build(),
                )
                .health(NodeHealth::Online)
                .build(),
            DiscoveredNode::builder()
                .external_id("uuid-2")
                .config(
                    NodeConfig::builder()
                        .id("host2")
                        .code("de")
                        .label("Frankfurt")
                        .address("203.0.113.20")
                        .xray(
                            XrayEndpoint::builder()
                                .sni("www.example.com")
                                .api_addr("http://10.0.0.20:24102")
                                .build(),
                        )
                        .build(),
                )
                .health(NodeHealth::Online)
                .build(),
        ],
    );

    let svc = BuhService::builder()
        .store(MemoryStore::new())
        .cipher(mem_secrets)
        .edge_dispatcher(RecordingDispatcher {
            reconciled: Arc::clone(&reconciled),
        })
        .node_source(source)
        .clients(TEST_CLIENTS)
        .secrets(runtime)
        .public_base_url("https://edge.example.com")
        .build();

    let overview = svc.refresh_nodes().await.unwrap();
    assert_eq!(overview.sources.len(), 1);
    assert_eq!(overview.sources[0].discovered_count, 2);
    assert_eq!(overview.nodes.len(), 2);

    // Override discovered node label + Xray port.
    let updated = svc
        .save_node_override(
            "host2",
            NodeOverride::builder()
                .node_id("host2")
                .label("Frankfurt Custom")
                .xray(XrayOverride::builder().port(8443).build())
                .build(),
        )
        .await
        .unwrap();
    assert!(updated.customized);
    assert_eq!(updated.config.label, "Frankfurt Custom");
    assert_eq!(updated.config.xray.as_ref().unwrap().port, 8443);

    // Device restricted to host2 only gets XRAY-DE (no US proxies).
    let dev = svc
        .create_device(
            DeviceSpec::builder()
                .name("eu-only")
                .node_ids(vec!["host2".to_owned()])
                .build(),
        )
        .await
        .unwrap();
    let preview = svc.preview_device_config(&dev.id, None).await.unwrap();
    let yaml = &preview.body;
    assert!(yaml.contains("XRAY-DE"));
    assert!(yaml.contains("port: 8443"));
    assert!(!yaml.contains("XRAY-US"));
    assert!(!yaml.contains("HY2-US"));

    // Multi-node reconciliation hit all 3 discovered per-node endpoints.
    let targets = reconciled.lock().unwrap().clone();
    assert!(targets.contains(&"host1:http://10.0.0.10:24101".to_owned()));
    assert!(targets.contains(&"host1:http://10.0.0.10:25101".to_owned()));
    assert!(targets.contains(&"host2:http://10.0.0.20:24102".to_owned()));

    // Resetting override restores discovered defaults.
    let reset = svc.reset_node_override("host2").await.unwrap().unwrap();
    assert!(!reset.customized);
    assert_eq!(reset.config.label, "Frankfurt");
    assert_eq!(reset.config.xray.as_ref().unwrap().port, 443);

    // Read-only sources forbid direct node mutations and report `can_manage_nodes = false`.
    let overview = svc.list_nodes_overview().await.unwrap();
    assert!(!overview.can_manage_nodes);

    let forbidden = svc
        .create_manual_node(
            NodeConfig::builder()
                .id("manual-blocked")
                .code("gb")
                .label("Blocked")
                .address("198.51.100.99")
                .xray(XrayEndpoint::builder().sni("www.example.com").build())
                .build(),
        )
        .await;
    assert!(matches!(forbidden, Err(ServiceError::Forbidden(_))));
}

struct CountingCipher {
    inner: MemorySecrets,
    decrypt_calls: Arc<AtomicUsize>,
}

impl secrets_core::EnvelopeCipher for CountingCipher {
    async fn encrypt(&self, plaintext: &[u8]) -> Result<String, secrets_core::SecretsError> {
        self.inner.encrypt(plaintext).await
    }

    async fn decrypt(&self, ciphertext: &str) -> Result<Vec<u8>, secrets_core::SecretsError> {
        self.decrypt_calls.fetch_add(1, Ordering::SeqCst);
        self.inner.decrypt(ciphertext).await
    }
}

#[tokio::test]
async fn list_device_summaries_avoids_credential_decryption() {
    let inner = MemorySecrets::default();
    let runtime = inner.runtime.clone();
    let decrypt_calls = Arc::new(AtomicUsize::new(0));

    let svc = BuhService::builder()
        .store(MemoryStore::new())
        .cipher(CountingCipher {
            inner,
            decrypt_calls: Arc::clone(&decrypt_calls),
        })
        .edge_dispatcher(NoopEdgeDispatcher)
        .node_source(CompositeNodeSource::empty())
        .clients(TEST_CLIENTS)
        .secrets(runtime)
        .public_base_url("https://edge.example.com")
        .build();

    let created = svc
        .create_device(
            DeviceSpec::builder()
                .name("iphone")
                .preset(DevicePreset::Mobile)
                .note("Daily driver")
                .build(),
        )
        .await
        .unwrap();

    decrypt_calls.store(0, Ordering::SeqCst);

    let summaries = svc.list_device_summaries().await.unwrap();
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].id, created.id);
    assert_eq!(summaries[0].name, "iphone");
    assert_eq!(summaries[0].note, "Daily driver");
    assert_eq!(decrypt_calls.load(Ordering::SeqCst), 0);

    let views = svc.list_devices().await.unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!(decrypt_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn synced_rule_set_handles_cold_503_backoff_stale_cascade_and_referenced_only_profiles() {
    use std::collections::BTreeSet;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use chrono::{DateTime, Utc};
    use domain::{
        CompiledRuleSetFormat, FeedFormat, GeoTag, GeoTagKind, ImportTarget, RuleSetItem,
        RuleSetSource, RuleSetSpec, UseDecl,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let mode = Arc::new(AtomicUsize::new(0));
    let mode_srv = Arc::clone(&mode);

    let server = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf).await;
            let req = String::from_utf8_lossy(&buf);

            let response = match mode_srv.load(Ordering::SeqCst) {
                0 => {
                    // 404 (non-retryable) so cold-start failure completes immediately.
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 4\r\nConnection: close\r\n\r\ndown"
                        .to_owned()
                }
                1 => {
                    if req
                        .to_ascii_lowercase()
                        .contains("if-none-match: \"etag-1\"")
                    {
                        "HTTP/1.1 304 Not Modified\r\nETag: \"etag-1\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_owned()
                    } else {
                        let body = "+.tracker.example\n+.ads.example\n";
                        format!(
                            "HTTP/1.1 200 OK\r\nETag: \"etag-1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    }
                }
                _ => "HTTP/1.1 403 Forbidden\r\nContent-Length: 4\r\nConnection: close\r\n\r\ndown"
                    .to_owned(),
            };

            let _ = stream.write_all(response.as_bytes()).await;
        }
    });

    let (svc, _) = build_test_service();
    svc.create_manual_node(
        NodeConfig::builder()
            .id("eu-1")
            .code("de")
            .label("Frankfurt")
            .address("198.51.100.10")
            .xray(XrayEndpoint::builder().sni("www.example.com").build())
            .build(),
    )
    .await
    .unwrap();

    // Synced feed with 24h refresh interval + geosite alias.
    svc.save_rule_set(
        RuleSetSpec::builder()
            .slug("remote-ads")
            .name("Remote Ads")
            .source(RuleSetSource::Synced {
                url: format!("http://{addr}/ads.list"),
                format: FeedFormat::PlainList,
                refresh_interval_secs: 86_400,
                geo_alias: Some(GeoTag {
                    kind: GeoTagKind::Geosite,
                    tag: "category-ads-all".to_owned(),
                }),
            })
            .build(),
    )
    .await
    .unwrap();

    // Authored rule set composing `@remote-ads`.
    svc.save_rule_set(
        RuleSetSpec::builder()
            .slug("combined-ads")
            .name("Combined Ads")
            .source(RuleSetSource::Authored {
                items: vec![
                    RuleSetItem::Use(UseDecl {
                        target: ImportTarget::Slug("remote-ads".to_owned()),
                        alias: None,
                    }),
                    RuleSetItem::Matcher(RuleMatcher::RuleSet {
                        name: "remote-ads".to_owned(),
                        options: BTreeSet::new(),
                    }),
                    RuleSetItem::Matcher(RuleMatcher::DomainSuffix("custom.example".to_owned())),
                ],
            })
            .build(),
    )
    .await
    .unwrap();

    // Unreferenced global rule set that must NOT leak into device profiles.
    svc.save_rule_set(
        RuleSetSpec::builder()
            .slug("unused-set")
            .name("Unused")
            .source(RuleSetSource::Authored {
                items: vec![RuleSetItem::Matcher(RuleMatcher::Domain(
                    "unused.example".to_owned(),
                ))],
            })
            .build(),
    )
    .await
    .unwrap();

    let device = svc
        .create_device(
            DeviceSpec::builder()
                .name("laptop")
                .client_format("mihomo")
                .rules(vec![
                    BundleItem::Use(UseDecl {
                        target: ImportTarget::Slug("remote-ads".to_owned()),
                        alias: None,
                    }),
                    BundleItem::Rule(Rule::new(
                        RuleMatcher::RuleSet {
                            name: "remote-ads".to_owned(),
                            options: BTreeSet::new(),
                        },
                        RouteAction::Reject,
                    )),
                ])
                .build(),
        )
        .await
        .unwrap();
    let token = device
        .subscription_url
        .rsplit_once('/')
        .unwrap()
        .1
        .to_owned();

    // 1. Cold Mihomo profile only includes `remote-ads` (not `unused-set`) and infers `behavior: domain`.
    let SubscriptionResult::Profile(cold_mihomo) = svc
        .serve_profile(&token, Some("mihomo"), "clash-verge/v2.2.3")
        .await
        .unwrap()
    else {
        panic!("expected mihomo profile");
    };
    assert!(cold_mihomo.body.contains("remote-ads:"));
    assert!(cold_mihomo.body.contains("behavior: domain"));
    assert!(!cold_mihomo.body.contains("unused-set"));

    // sing-box profile emits `update_interval: "1h"` and omits `unused-set`.
    let SubscriptionResult::Profile(cold_sb) = svc
        .serve_profile(&token, Some("sing-box"), "sing-box/1.11.0")
        .await
        .unwrap()
    else {
        panic!("expected sing-box profile");
    };
    assert!(cold_sb.body.contains("\"update_interval\": \"1h\""));
    assert!(!cold_sb.body.contains("unused-set"));

    // 2. Cold feed failure returns Unavailable (503) and schedules short backoff (< 120s, not 24h!).
    let cold_feed = svc
        .serve_feed(&token, "remote-ads.txt", "clash-verge/v2.2.3", None)
        .await
        .unwrap();
    assert!(matches!(cold_feed, SubscriptionResult::Unavailable));

    let failed_view = svc.get_rule_set("remote-ads").await.unwrap();
    assert!(!failed_view.status.synced);
    assert!(!failed_view.status.stale);
    assert_eq!(failed_view.status.consecutive_failures, 1);
    let next_sync =
        DateTime::parse_from_rfc3339(failed_view.status.next_sync_at.as_deref().unwrap())
            .unwrap()
            .with_timezone(&Utc);
    assert!((next_sync - Utc::now()).num_seconds() < 120);

    // 3. Upstream recovers -> sync populates `remote-ads` AND cascades into `combined-ads`.
    mode.store(1, Ordering::SeqCst);
    let synced_view = svc.sync_rule_set("remote-ads").await.unwrap();
    assert!(synced_view.status.synced);
    assert!(!synced_view.status.stale);
    assert_eq!(synced_view.status.compacted_count, 2);
    assert_eq!(synced_view.status.consecutive_failures, 0);

    let combined_view = svc.get_rule_set("combined-ads").await.unwrap();
    assert_eq!(combined_view.status.compacted_count, 3);

    // Conditional re-sync hits 304 Not Modified without losing matchers.
    let revalidated = svc.sync_rule_set("remote-ads").await.unwrap();
    assert!(revalidated.status.synced);
    assert_eq!(revalidated.status.compacted_count, 2);

    // Full compiled content endpoint works for all 3 formats.
    let buh = svc
        .compiled_rule_set_content("remote-ads", CompiledRuleSetFormat::Buh)
        .await
        .unwrap();
    assert!(buh.content.contains("domain-suffix:tracker.example"));
    let mihomo = svc
        .compiled_rule_set_content("remote-ads", CompiledRuleSetFormat::Mihomo)
        .await
        .unwrap();
    assert!(mihomo.content.contains("+.tracker.example"));
    let singbox = svc
        .compiled_rule_set_content("remote-ads", CompiledRuleSetFormat::SingBox)
        .await
        .unwrap();
    assert!(singbox.content.contains("\"domain_suffix\""));

    // 4. Subsequent upstream failure marks `stale = true` while STILL serving the cached snapshot.
    mode.store(2, Ordering::SeqCst);
    let stale_view = svc.sync_rule_set("remote-ads").await.unwrap();
    assert!(!stale_view.status.synced);
    assert!(stale_view.status.stale);
    assert_eq!(stale_view.status.compacted_count, 2);
    assert_eq!(stale_view.status.consecutive_failures, 1);

    let stale_feed = svc
        .serve_feed(&token, "remote-ads.txt", "clash-verge/v2.2.3", None)
        .await
        .unwrap();
    let SubscriptionResult::Feed(stale_rendered) = stale_feed else {
        panic!("expected stale snapshot to still be served");
    };
    assert!(stale_rendered.body.contains("+.tracker.example"));

    server.abort();
}
