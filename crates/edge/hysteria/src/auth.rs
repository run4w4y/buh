use serde::{Deserialize, Serialize};

/// Payload posted by Hysteria 2's `auth.type: http` callback.
#[derive(Debug, Deserialize)]
pub struct HysteriaAuthRequest {
    #[serde(default)]
    pub addr: String,
    #[serde(default)]
    pub auth: String,
    #[serde(default)]
    pub tx: u64,
}

/// Response returned to Hysteria 2's `auth.type: http` callback.
#[derive(Debug, Serialize)]
pub struct HysteriaAuthResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}
