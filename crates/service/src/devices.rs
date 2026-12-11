use chrono::Utc;
use domain::validate::validate_node_id;
use domain::{
    DEFAULT_CLIENT_FORMAT, DevicePreview, DeviceSpec, DeviceSummary, DeviceView, DomainError,
};
use edge_core::EdgeDispatcher;
use garde::Validate;
use nodes_core::NodeSourceCatalog;
use secrecy::ExposeSecret;
use secrets_core::EnvelopeCipher;
use store_core::{DeviceCredentials, Store, StoredDevice};
use tracing::{instrument, warn};
use uuid::Uuid;

use crate::{BuhService, ServiceError, credentials_token_hash, random_urlsafe_token};

impl<S, C, N, D> BuhService<S, C, N, D>
where
    S: Store,
    C: EnvelopeCipher,
    N: NodeSourceCatalog,
{
    #[instrument(skip(self), err)]
    pub async fn list_devices(&self) -> Result<Vec<DeviceView>, ServiceError> {
        let stored = self.store.list_devices().await?;
        let mut views = Vec::with_capacity(stored.len());

        for device in &stored {
            match self.device_view(device).await {
                Ok(view) => views.push(view),
                Err(err) => {
                    warn!(device_id = %device.id, error = %err, "skipping unreadable device record");
                }
            }
        }

        Ok(views)
    }

    #[instrument(skip(self), err)]
    pub async fn list_device_summaries(&self) -> Result<Vec<DeviceSummary>, ServiceError> {
        let stored = self.store.list_devices().await?;
        let summaries = stored
            .into_iter()
            .map(|device| {
                let seen = self.last_seen.get(&device.id);

                DeviceSummary::from_spec_parts(
                    device.id,
                    &device.spec,
                    device.created_at,
                    device.updated_at,
                    seen.as_ref().map(|s| s.at.clone()),
                    seen.map(|s| s.user_agent),
                )
            })
            .collect();

        Ok(summaries)
    }

    #[instrument(skip(self), fields(device_id = %device_id), err)]
    pub async fn get_device(&self, device_id: &str) -> Result<DeviceView, ServiceError> {
        let stored = self
            .store
            .get_device(device_id)
            .await?
            .ok_or_else(|| ServiceError::NotFound(format!("device `{device_id}`")))?;

        self.device_view(&stored.value).await
    }

    #[instrument(skip(self), fields(device_id = %device_id), err)]
    pub async fn rotate_device_subscription(
        &self,
        device_id: &str,
    ) -> Result<DeviceView, ServiceError> {
        let versioned = self
            .store
            .get_device(device_id)
            .await?
            .ok_or_else(|| ServiceError::NotFound(format!("device `{device_id}`")))?;

        let mut device = versioned.value;
        let mut creds = self
            .decrypt_credentials(&device.encrypted_credentials)
            .await?;
        creds.subscription_token = random_urlsafe_token(32);

        device.token_sha256 = credentials_token_hash(&creds);
        device.encrypted_credentials = self.encrypt_credentials(&creds).await?;
        device.updated_at = Utc::now().to_rfc3339();

        self.store
            .save_device(&device, Some(versioned.revision))
            .await?;

        self.build_view(&device, &creds)
    }

    #[instrument(skip(self), fields(device_id = %device_id), err)]
    pub async fn preview_device_config(
        &self,
        device_id: &str,
        format_override: Option<&str>,
    ) -> Result<DevicePreview, ServiceError> {
        let versioned = self
            .store
            .get_device(device_id)
            .await?
            .ok_or_else(|| ServiceError::NotFound(format!("device `{device_id}`")))?;

        let device = versioned.value;
        let creds = self
            .decrypt_credentials(&device.encrypted_credentials)
            .await?;
        let rendered = self
            .render_device_profile(&device, &creds, format_override)
            .await?;

        Ok(rendered.into_device_preview())
    }

    async fn normalize_and_validate_spec(
        &self,
        mut spec: DeviceSpec,
    ) -> Result<DeviceSpec, ServiceError> {
        spec.name = spec.name.trim().to_owned();
        spec.note = spec.note.trim().to_owned();
        spec.client_format = spec.client_format.trim().to_owned();

        if spec.client_format.is_empty() {
            spec.client_format = DEFAULT_CLIENT_FORMAT.to_owned();
        }

        spec.validate()?;

        if !self.clients.has_format(&spec.client_format) {
            return Err(DomainError::UnknownClientFormat(spec.client_format).into());
        }

        let mut deduped_nodes = Vec::with_capacity(spec.node_ids.len());

        for raw in spec.node_ids {
            let id = raw.trim().to_owned();

            if id.is_empty() {
                continue;
            }

            validate_node_id(&id)?;

            if !deduped_nodes.contains(&id) {
                deduped_nodes.push(id);
            }
        }

        spec.node_ids = deduped_nodes;

        Ok(spec)
    }

    async fn device_view(&self, stored: &StoredDevice) -> Result<DeviceView, ServiceError> {
        let creds = self
            .decrypt_credentials(&stored.encrypted_credentials)
            .await?;

        self.build_view(stored, &creds)
    }

    fn build_view(
        &self,
        stored: &StoredDevice,
        creds: &DeviceCredentials,
    ) -> Result<DeviceView, ServiceError> {
        let subscription_url = self.subscription_url(creds.subscription_token.expose_secret());
        let install_uri = self.install_uri(
            &stored.spec.client_format,
            &subscription_url,
            &stored.spec.name,
        );
        let install_action_label = self.install_action_label(&stored.spec.client_format);
        let seen = self.last_seen.get(&stored.id);

        Ok(DeviceView {
            id: stored.id.clone(),
            spec: stored.spec.clone(),
            created_at: stored.created_at.clone(),
            updated_at: stored.updated_at.clone(),
            subscription_url,
            install_uri,
            install_action_label,
            last_seen_at: seen.as_ref().map(|s| s.at.clone()),
            last_seen_ua: seen.map(|s| s.user_agent),
        })
    }
}

impl<S, C, N, D> BuhService<S, C, N, D>
where
    S: Store,
    C: EnvelopeCipher,
    N: NodeSourceCatalog,
    D: EdgeDispatcher,
{
    #[instrument(skip(self, input), fields(device_name = %input.name), err)]
    pub async fn create_device(&self, input: DeviceSpec) -> Result<DeviceView, ServiceError> {
        let spec = self.normalize_and_validate_spec(input).await?;

        let existing = self.store.list_devices().await?;

        if existing
            .iter()
            .any(|device| device.spec.name.eq_ignore_ascii_case(&spec.name))
        {
            return Err(DomainError::DuplicateDeviceName(spec.name).into());
        }

        let creds = Self::generate_credentials();
        let encrypted_credentials = self.encrypt_credentials(&creds).await?;
        let token_sha256 = credentials_token_hash(&creds);
        let now = Utc::now().to_rfc3339();

        let stored = StoredDevice {
            id: Uuid::new_v4().to_string(),
            spec,
            token_sha256,
            encrypted_credentials,
            created_at: now.clone(),
            updated_at: now,
        };

        self.store.save_device(&stored, Some(0)).await?;
        self.reconcile_edges().await;

        self.build_view(&stored, &creds)
    }

    #[instrument(skip(self, input), fields(device_id = %device_id), err)]
    pub async fn update_device(
        &self,
        device_id: &str,
        input: DeviceSpec,
    ) -> Result<DeviceView, ServiceError> {
        let spec = self.normalize_and_validate_spec(input).await?;

        let versioned = self
            .store
            .get_device(device_id)
            .await?
            .ok_or_else(|| ServiceError::NotFound(format!("device `{device_id}`")))?;

        let all_devices = self.store.list_devices().await?;

        if all_devices
            .iter()
            .any(|d| d.id != device_id && d.spec.name.eq_ignore_ascii_case(&spec.name))
        {
            return Err(DomainError::DuplicateDeviceName(spec.name).into());
        }

        let previous_name = versioned.value.spec.name.clone();
        let renamed_or_disabled = previous_name != spec.name || !spec.enabled;

        let mut updated = versioned.value;
        updated.spec = spec;
        updated.updated_at = Utc::now().to_rfc3339();

        self.store
            .save_device(&updated, Some(versioned.revision))
            .await?;

        if renamed_or_disabled {
            self.revoke_edges(&[&previous_name]).await;
        }

        self.reconcile_edges().await;

        self.device_view(&updated).await
    }

    #[instrument(skip(self), fields(device_id = %device_id, enabled), err)]
    pub async fn toggle_device(
        &self,
        device_id: &str,
        enabled: bool,
    ) -> Result<DeviceView, ServiceError> {
        let versioned = self
            .store
            .get_device(device_id)
            .await?
            .ok_or_else(|| ServiceError::NotFound(format!("device `{device_id}`")))?;

        let mut device = versioned.value;
        device.spec.enabled = enabled;
        device.updated_at = Utc::now().to_rfc3339();

        self.store
            .save_device(&device, Some(versioned.revision))
            .await?;

        if !enabled {
            self.revoke_edges(&[&device.spec.name]).await;
        }

        self.reconcile_edges().await;

        self.device_view(&device).await
    }

    #[instrument(skip(self), fields(device_id = %device_id), err)]
    pub async fn rotate_device_credentials(
        &self,
        device_id: &str,
    ) -> Result<DeviceView, ServiceError> {
        let versioned = self
            .store
            .get_device(device_id)
            .await?
            .ok_or_else(|| ServiceError::NotFound(format!("device `{device_id}`")))?;

        let mut device = versioned.value;
        let mut creds = self
            .decrypt_credentials(&device.encrypted_credentials)
            .await?;
        creds.xray_uuid = Uuid::new_v4().to_string();
        creds.hysteria_password = random_urlsafe_token(24);

        device.encrypted_credentials = self.encrypt_credentials(&creds).await?;
        device.updated_at = Utc::now().to_rfc3339();

        self.store
            .save_device(&device, Some(versioned.revision))
            .await?;
        self.revoke_edges(&[&device.spec.name]).await;
        self.reconcile_edges().await;

        self.build_view(&device, &creds)
    }

    #[instrument(skip(self), fields(device_id = %device_id), err)]
    pub async fn delete_device(&self, device_id: &str) -> Result<(), ServiceError> {
        let existing_name = self
            .store
            .get_device(device_id)
            .await?
            .map(|v| v.value.spec.name);

        self.store.delete_device(device_id).await?;

        if let Some(name) = existing_name {
            self.revoke_edges(&[&name]).await;
        }

        self.reconcile_edges().await;

        Ok(())
    }
}
