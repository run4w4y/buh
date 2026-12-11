use std::collections::HashSet;

use chrono::Utc;
use clients_core::{RenderContext, RenderError, RenderedFeed, RenderedProfile};
use domain::{EdgeSyncStatus, NodeConfig, NodeHealth, RuleSetSource};
use edge_core::{ActiveDevice, EdgeDispatcher, EdgeTarget};
use futures::future::join_all;
use nodes_core::NodeSourceCatalog;
use rules_opt::compile_policy;
use secrecy::ExposeSecret;
use secrets_core::{EnvelopeCipher, constant_time_eq};
use store_core::{DeviceCredentials, Store, StoredDevice};
use tracing::{info, instrument, warn};

use crate::{BuhService, LastSeen, ServiceError, sha256_hex};

/// Outcome of a public subscription profile or rule-set feed request.
pub enum SubscriptionResult {
    Profile(RenderedProfile),
    Feed(RenderedFeed),
    NotModified { etag: String },
    Unavailable,
    NotFound,
}

impl<S, C, N, D> BuhService<S, C, N, D> {
    pub fn verify_hysteria_secret(&self, candidate: &str) -> bool {
        constant_time_eq(candidate, self.secrets.hy2_auth_secret.expose_secret())
    }

    pub async fn edge_statuses(&self) -> Vec<EdgeSyncStatus> {
        let cached = self.edge_statuses.read().await;

        if !cached.is_empty() {
            return cached.clone();
        }

        self.fallback_edge_targets
            .iter()
            .map(target_initial_status)
            .collect()
    }
}

impl<S, C, N, D> BuhService<S, C, N, D>
where
    S: Store,
    C: EnvelopeCipher,
{
    #[instrument(skip(self, raw_auth))]
    pub async fn verify_hysteria_auth(&self, raw_auth: &str) -> Option<String> {
        let (device_name, password) = raw_auth.split_once(':')?;

        if device_name.is_empty() || password.is_empty() {
            return None;
        }

        let devices = self.store.list_devices().await.ok()?;

        for device in devices {
            if !device.spec.enabled || device.spec.name != device_name {
                continue;
            }

            let Ok(creds) = self
                .decrypt_credentials(&device.encrypted_credentials)
                .await
            else {
                continue;
            };

            if constant_time_eq(creds.hysteria_password.expose_secret(), password) {
                return Some(device.spec.name);
            }
        }

        None
    }

    async fn find_device_by_token(
        &self,
        token: &str,
    ) -> Result<Option<(StoredDevice, DeviceCredentials)>, ServiceError> {
        let candidate_hash = sha256_hex(token);
        let devices = self.store.list_devices().await?;

        for device in devices {
            if !device.spec.enabled {
                continue;
            }

            if !constant_time_eq(&device.token_sha256, &candidate_hash) {
                continue;
            }

            let Ok(creds) = self
                .decrypt_credentials(&device.encrypted_credentials)
                .await
            else {
                continue;
            };

            if constant_time_eq(creds.subscription_token.expose_secret(), token) {
                return Ok(Some((device, creds)));
            }
        }

        Ok(None)
    }
}

impl<S, C, N, D> BuhService<S, C, N, D>
where
    S: Store,
    C: EnvelopeCipher,
    N: NodeSourceCatalog,
{
    #[instrument(skip(self, token), err)]
    pub async fn serve_profile(
        &self,
        token: &str,
        requested_format: Option<&str>,
        user_agent: &str,
    ) -> Result<SubscriptionResult, ServiceError> {
        let Some((device, creds)) = self.find_device_by_token(token).await? else {
            return Ok(SubscriptionResult::NotFound);
        };

        let Some(format_id) =
            self.clients
                .resolve_format(requested_format, &device.spec.client_format, user_agent)
        else {
            info!(
                device = %device.spec.name,
                ua = %user_agent,
                "rejected subscription fetch due to User-Agent"
            );
            return Ok(SubscriptionResult::NotFound);
        };

        let rendered = self
            .render_device_profile(&device, &creds, Some(format_id))
            .await?;

        self.last_seen.insert(
            device.id.clone(),
            LastSeen {
                at: Utc::now().to_rfc3339(),
                user_agent: user_agent.chars().take(160).collect(),
            },
        );

        info!(
            device = %device.spec.name,
            format = %format_id,
            "served client profile"
        );

        Ok(SubscriptionResult::Profile(rendered))
    }

    #[instrument(skip(self, token), fields(feed = %slug_with_ext), err)]
    pub async fn serve_feed(
        &self,
        token: &str,
        slug_with_ext: &str,
        user_agent: &str,
        if_none_match: Option<&str>,
    ) -> Result<SubscriptionResult, ServiceError> {
        let Some((device, _creds)) = self.find_device_by_token(token).await? else {
            return Ok(SubscriptionResult::NotFound);
        };

        let (slug, requested_format) = if let Some(s) = slug_with_ext.strip_suffix(".txt") {
            (s, Some("mihomo"))
        } else if let Some(s) = slug_with_ext.strip_suffix(".json") {
            (s, Some("sing-box"))
        } else {
            (slug_with_ext, None)
        };

        let Some(format_id) =
            self.clients
                .resolve_format(requested_format, &device.spec.client_format, user_agent)
        else {
            return Ok(SubscriptionResult::NotFound);
        };

        let Some(spec) = self.store.get_rule_set(slug).await?.map(|v| v.value) else {
            return Ok(SubscriptionResult::NotFound);
        };

        let (compiled, content_sha256) = if matches!(spec.source, RuleSetSource::Synced { .. }) {
            if self.cached_compiled_snapshot(slug).await.is_none() {
                let _ = self.sync_rule_set(slug).await;
            }

            let Some(snapshot) = self.cached_compiled_snapshot(slug).await else {
                return Ok(SubscriptionResult::Unavailable);
            };
            snapshot
        } else if let Some(snapshot) = self.cached_compiled_snapshot(slug).await {
            snapshot
        } else {
            let resolver = self.build_resolver_snapshot().await?;
            let Some(compiled) = resolver.resolve_compiled(slug) else {
                return Ok(SubscriptionResult::NotFound);
            };
            (compiled, None)
        };

        if let Some(hash) = &content_sha256 {
            let etag = format!("\"{hash}\"");

            if if_none_match.is_some_and(|hdr| etag_matches(hdr, &etag)) {
                return Ok(SubscriptionResult::NotModified { etag });
            }
        }

        let Some(feed) =
            self.render_feed_cached(format_id, &compiled, content_sha256.as_deref())?
        else {
            return Ok(SubscriptionResult::NotFound);
        };

        Ok(SubscriptionResult::Feed(feed))
    }

    pub(crate) async fn render_device_profile(
        &self,
        device: &StoredDevice,
        creds: &DeviceCredentials,
        format_override: Option<&str>,
    ) -> Result<RenderedProfile, ServiceError> {
        let format_id = format_override.unwrap_or(&device.spec.client_format);

        if !self.clients.has_format(format_id) {
            return Err(RenderError::UnsupportedFormat(format_id.to_owned()).into());
        }

        let resolved_nodes = self.list_node_views().await?;
        let allowed_nodes: HashSet<&str> =
            device.spec.node_ids.iter().map(String::as_str).collect();
        let nodes: Vec<NodeConfig> = resolved_nodes
            .into_iter()
            .filter(|view| view.config.enabled && view.health != NodeHealth::Missing)
            .filter(|view| {
                allowed_nodes.is_empty() || allowed_nodes.contains(view.config.id.as_str())
            })
            .map(|view| view.config)
            .collect();

        let resolver = self.build_resolver_snapshot().await?;
        let target_caps = self.clients.rule_capabilities(format_id);
        let compiled = compile_policy(None, &device.spec.rules, &resolver, target_caps.as_ref());
        let feed_base = self.feed_base_url(creds.subscription_token.expose_secret());

        let ctx = RenderContext::builder()
            .device_name(&device.spec.name)
            .preset(device.spec.preset)
            .rules(&compiled.rules)
            .rule_sets(&compiled.referenced_sets)
            .maybe_bucket_plan(compiled.bucket_plan.as_ref())
            .feed_base_url(feed_base.as_str())
            .xray_uuid(&creds.xray_uuid)
            .hysteria_password(creds.hysteria_password.expose_secret())
            .nodes(&nodes)
            .xray_public_key(&self.secrets.xray_public_key)
            .xray_short_id(&self.secrets.xray_short_id)
            .hysteria_obfs_password(self.secrets.hysteria_obfs_password.expose_secret())
            .build();

        let mut rendered = self.clients.render_profile(format_id, &ctx)?;

        if !compiled.diagnostics.is_empty() {
            let mut combined_diags = compiled.config_diagnostics();

            for diag in rendered.diagnostics {
                if !combined_diags
                    .iter()
                    .any(|existing| existing.code == diag.code && existing.message == diag.message)
                {
                    combined_diags.push(diag);
                }
            }

            rendered.diagnostics = combined_diags;
        }

        Ok(rendered)
    }
}

impl<S, C, N, D> BuhService<S, C, N, D>
where
    S: Store,
    N: NodeSourceCatalog,
    D: EdgeDispatcher,
{
    #[instrument(skip(self))]
    pub(crate) async fn revoke_edges(&self, device_names: &[&str]) {
        if device_names.is_empty() {
            return;
        }

        let targets = self.active_edge_targets().await.unwrap_or_default();

        let target_futures = targets.iter().map(|target| async move {
            if let Err(err) = self
                .edge_dispatcher
                .revoke_target(target, device_names)
                .await
            {
                warn!(
                    node_id = %target.node_id,
                    protocol = %target.protocol,
                    error = %err,
                    "failed revoking active sessions on node edge backend"
                );
            }
        });

        join_all(target_futures).await;
    }
}

impl<S, C, N, D> BuhService<S, C, N, D>
where
    S: Store,
    C: EnvelopeCipher,
    N: NodeSourceCatalog,
    D: EdgeDispatcher,
{
    #[instrument(skip(self))]
    pub async fn reconcile_edges(&self) -> Vec<EdgeSyncStatus> {
        let targets = self.active_edge_targets().await.unwrap_or_default();

        let devices = match self.store.list_devices().await {
            Ok(devices) => devices,
            Err(err) => {
                let now = Utc::now().to_rfc3339();
                let message = format!("store read failed: {err}");
                let statuses: Vec<EdgeSyncStatus> = targets
                    .iter()
                    .map(|target| target_error_status(target, now.clone(), message.clone()))
                    .collect();

                *self.edge_statuses.write().await = statuses.clone();
                return statuses;
            }
        };

        let mut desired = Vec::new();

        for device in devices {
            if !device.spec.enabled {
                continue;
            }

            match self
                .decrypt_credentials(&device.encrypted_credentials)
                .await
            {
                Ok(creds) => desired.push(
                    ActiveDevice::builder()
                        .name(device.spec.name)
                        .xray_uuid(creds.xray_uuid)
                        .build(),
                ),
                Err(err) => {
                    warn!(
                        device_id = %device.id,
                        error = %err,
                        "skipping device during edge reconciliation"
                    );
                }
            }
        }

        let desired_ref = desired.as_slice();

        let target_futures = targets.iter().map(|target| async move {
            let now = Utc::now().to_rfc3339();

            match self
                .edge_dispatcher
                .reconcile_target(target, desired_ref)
                .await
            {
                Ok(report) => target_ok_status(target, now, report.active_users, report.detail),
                Err(err) => {
                    warn!(
                        node_id = %target.node_id,
                        protocol = %target.protocol,
                        error = %err,
                        "node edge reconciliation failed"
                    );
                    target_error_status(target, now, err.to_string())
                }
            }
        });

        let statuses = join_all(target_futures).await;
        *self.edge_statuses.write().await = statuses.clone();

        statuses
    }
}

fn etag_matches(header_value: &str, current_etag: &str) -> bool {
    let target = current_etag
        .trim()
        .strip_prefix("W/")
        .unwrap_or(current_etag);

    header_value.split(',').any(|candidate| {
        let trimmed = candidate.trim();
        trimmed == "*" || trimmed.strip_prefix("W/").unwrap_or(trimmed) == target
    })
}

fn target_status_identity(target: &EdgeTarget) -> (String, String, Option<String>) {
    if target.node_id.is_empty() {
        (
            target.protocol.as_ref().to_owned(),
            target.node_label.clone(),
            None,
        )
    } else {
        (
            format!("{}:{}", target.node_id, target.protocol),
            format!("{} · {}", target.node_label, target.protocol.label()),
            Some(target.node_id.clone()),
        )
    }
}

fn target_initial_status(target: &EdgeTarget) -> EdgeSyncStatus {
    let (id, label, node_id) = target_status_identity(target);

    EdgeSyncStatus::builder()
        .id(id)
        .label(label)
        .maybe_node_id(node_id)
        .protocol(target.protocol)
        .build()
}

fn target_ok_status(
    target: &EdgeTarget,
    now: String,
    active_users: usize,
    detail: Option<String>,
) -> EdgeSyncStatus {
    let (id, label, node_id) = target_status_identity(target);

    EdgeSyncStatus::builder()
        .id(id)
        .label(label)
        .maybe_node_id(node_id)
        .protocol(target.protocol)
        .healthy(true)
        .last_sync_at(now)
        .active_users(active_users)
        .maybe_detail(detail)
        .build()
}

fn target_error_status(target: &EdgeTarget, now: String, error: String) -> EdgeSyncStatus {
    let (id, label, node_id) = target_status_identity(target);

    EdgeSyncStatus::builder()
        .id(id)
        .label(label)
        .maybe_node_id(node_id)
        .protocol(target.protocol)
        .last_sync_at(now)
        .last_error(error)
        .build()
}
