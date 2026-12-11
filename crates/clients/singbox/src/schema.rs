use serde::Serialize;
use serde_json::Value;

#[derive(Serialize)]
pub(crate) struct SingBoxProfile {
    pub log: SingBoxLog,
    pub dns: SingBoxDns,
    pub inbounds: Vec<Value>,
    pub outbounds: Vec<Value>,
    pub route: SingBoxRoute,
}

#[derive(Serialize)]
pub(crate) struct SingBoxLog {
    pub level: &'static str,
    pub timestamp: bool,
}

#[derive(Serialize)]
pub(crate) struct SingBoxDns {
    pub servers: Vec<Value>,
    #[serde(rename = "final")]
    pub final_server: &'static str,
}

#[derive(Serialize)]
pub(crate) struct SingBoxRoute {
    pub auto_detect_interface: bool,
    #[serde(rename = "final")]
    pub final_outbound: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rule_set: Vec<SingBoxRemoteRuleSet>,
    pub rules: Vec<Value>,
}

#[derive(Serialize)]
pub(crate) struct SingBoxRemoteRuleSet {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub tag: String,
    pub format: &'static str,
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update_interval: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_detour: Option<&'static str>,
}

#[derive(Serialize)]
pub(crate) struct SingBoxSourceRuleSet {
    pub version: u8,
    pub rules: Vec<Value>,
}
