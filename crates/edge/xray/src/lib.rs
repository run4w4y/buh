mod proto;

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

use bon::Builder;
use edge_core::{ActiveDevice, EdgeControl, EdgeError, EdgeSyncReport};
use prost::Message;
use tonic::transport::{Channel, Endpoint};
use tonic::{Code, Status};
use tracing::instrument;

use crate::proto::{
    AlterInboundRequest, GetInboundUserRequest, HandlerServiceClient, ProtocolUser, TypedMessage,
    VlessAccount, build_add_user_operation, build_remove_user_operation,
};

/// Live gRPC client for Xray-core's `xray.app.proxyman.command.HandlerService`.
#[derive(Debug, Clone, Builder)]
pub struct XrayClient {
    #[builder(into)]
    api_addr: String,
    #[builder(into, default = "vless-reality".to_owned())]
    inbound_tag: String,
    #[builder(skip)]
    channel: OnceLock<Channel>,
}

impl XrayClient {
    fn channel(&self) -> Result<Channel, EdgeError> {
        if let Some(existing) = self.channel.get() {
            return Ok(existing.clone());
        }

        let endpoint = Endpoint::from_shared(self.api_addr.clone())
            .map_err(|_| EdgeError::InvalidEndpoint(self.api_addr.clone()))?
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(8));

        let lazy = endpoint.connect_lazy();

        Ok(self.channel.get_or_init(|| lazy).clone())
    }

    async fn list_users(&self, channel: Channel) -> Result<Vec<ProtocolUser>, Status> {
        let mut client = HandlerServiceClient::new(channel);
        let req = GetInboundUserRequest {
            tag: self.inbound_tag.clone(),
            email: String::new(),
        };

        let resp = client.get_inbound_users(req).await?;

        Ok(resp.into_inner().users)
    }

    async fn alter_inbound(&self, channel: Channel, operation: TypedMessage) -> Result<(), Status> {
        let mut client = HandlerServiceClient::new(channel);
        let req = AlterInboundRequest {
            tag: self.inbound_tag.clone(),
            operation: Some(operation),
        };

        client.alter_inbound(req).await?;

        Ok(())
    }
}

impl EdgeControl for XrayClient {
    fn id(&self) -> &'static str {
        "xray"
    }

    fn label(&self) -> &'static str {
        "Xray VLESS-REALITY"
    }

    #[instrument(skip(self, desired), fields(desired_users = desired.len(), inbound = %self.inbound_tag), err)]
    async fn reconcile(&self, desired: &[ActiveDevice]) -> Result<EdgeSyncReport, EdgeError> {
        let channel = self.channel()?;

        let current = self
            .list_users(channel.clone())
            .await
            .map_err(|status| EdgeError::Api(status.to_string()))?;

        let desired_by_email: HashMap<&str, &str> = desired
            .iter()
            .map(|device| (device.name.as_str(), device.xray_uuid.as_str()))
            .collect();

        let mut current_by_email: HashMap<String, Option<String>> = HashMap::new();

        for user in current {
            let uuid = user
                .account
                .as_ref()
                .and_then(|acct| VlessAccount::decode(acct.value.as_slice()).ok())
                .map(|acct| acct.id);
            current_by_email.insert(user.email, uuid);
        }

        for (email, current_uuid) in &current_by_email {
            let should_remove = match desired_by_email.get(email.as_str()) {
                None => true,
                Some(wanted_uuid) => current_uuid.as_deref() != Some(*wanted_uuid),
            };

            if should_remove {
                self.alter_inbound(channel.clone(), build_remove_user_operation(email))
                    .await
                    .map_err(|status| EdgeError::Api(status.to_string()))?;
            }
        }

        for device in desired {
            let already_synced = current_by_email
                .get(&device.name)
                .and_then(|u| u.as_deref())
                == Some(device.xray_uuid.as_str());

            if !already_synced {
                self.alter_inbound(
                    channel.clone(),
                    build_add_user_operation(&device.name, &device.xray_uuid),
                )
                .await
                .map_err(|status| EdgeError::Api(status.to_string()))?;
            }
        }

        Ok(EdgeSyncReport {
            active_users: desired.len(),
            detail: Some(format!("{} synced", desired.len())),
        })
    }

    #[instrument(skip(self), fields(inbound = %self.inbound_tag), err)]
    async fn revoke(&self, device_names: &[&str]) -> Result<(), EdgeError> {
        if device_names.is_empty() {
            return Ok(());
        }

        let channel = self.channel()?;

        for email in device_names {
            if let Err(status) = self
                .alter_inbound(channel.clone(), build_remove_user_operation(email))
                .await
            {
                if is_user_not_found(&status) {
                    continue;
                }

                return Err(EdgeError::Api(status.to_string()));
            }
        }

        Ok(())
    }
}

fn is_user_not_found(status: &Status) -> bool {
    status.code() == Code::NotFound || status.message().to_ascii_lowercase().contains("not found")
}
