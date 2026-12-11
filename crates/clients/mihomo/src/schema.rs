use std::collections::BTreeMap;

use domain::DevicePreset;
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) struct MihomoProfile {
    pub mixed_port: u16,
    pub allow_lan: bool,
    pub mode: &'static str,
    pub log_level: &'static str,
    pub ipv6: bool,
    pub unified_delay: bool,
    pub tcp_concurrent: bool,
    pub find_process_mode: &'static str,
    pub dns: MihomoDns,
    pub tun: MihomoTun,
    pub proxies: Vec<MihomoProxy>,
    pub proxy_groups: Vec<MihomoProxyGroup>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule_providers: Option<BTreeMap<String, MihomoRuleProvider>>,
    pub rules: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) struct MihomoDns {
    pub enable: bool,
    pub ipv6: bool,
    pub enhanced_mode: &'static str,
    pub fake_ip_range: &'static str,
    pub fake_ip_filter: Vec<&'static str>,
    pub default_nameserver: Vec<&'static str>,
    pub nameserver: Vec<&'static str>,
}

impl MihomoDns {
    pub(crate) fn for_preset(_preset: DevicePreset) -> Self {
        Self {
            enable: true,
            ipv6: false,
            enhanced_mode: "fake-ip",
            fake_ip_range: "198.18.0.1/16",
            fake_ip_filter: vec![
                "*.lan",
                "*.local",
                "*.home.arpa",
                "localhost.ptlogin2.qq.com",
                "+.msftconnecttest.com",
                "+.msftncsi.com",
            ],
            default_nameserver: vec!["1.1.1.1", "8.8.8.8"],
            nameserver: vec!["https://1.1.1.1/dns-query", "https://8.8.8.8/dns-query"],
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) struct MihomoTun {
    pub enable: bool,
    pub stack: &'static str,
    pub auto_route: bool,
    pub auto_detect_interface: bool,
    pub dns_hijack: Vec<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub route_exclude_address: Vec<&'static str>,
}

impl MihomoTun {
    pub(crate) fn for_preset(preset: DevicePreset) -> Self {
        let route_exclude_address = match preset {
            DevicePreset::Desktop => {
                vec!["192.168.0.0/16", "10.0.0.0/8", "172.16.0.0/12", "fc00::/7"]
            }
            DevicePreset::Mobile => vec![],
        };

        Self {
            enable: true,
            stack: match preset {
                DevicePreset::Mobile => "gvisor",
                DevicePreset::Desktop => "system",
            },
            auto_route: true,
            auto_detect_interface: true,
            dns_hijack: vec!["any:53", "tcp://any:53"],
            route_exclude_address,
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "type")]
pub(crate) enum MihomoProxy {
    #[serde(rename = "hysteria2", rename_all = "kebab-case")]
    Hysteria2 {
        name: String,
        server: String,
        port: u16,
        password: String,
        sni: String,
        obfs: &'static str,
        obfs_password: String,
        alpn: Vec<&'static str>,
        skip_cert_verify: bool,
    },
    #[serde(rename = "vless", rename_all = "kebab-case")]
    Vless {
        name: String,
        server: String,
        port: u16,
        uuid: String,
        network: &'static str,
        tls: bool,
        udp: bool,
        flow: &'static str,
        servername: String,
        client_fingerprint: String,
        reality_opts: RealityOpts,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) struct RealityOpts {
    pub public_key: String,
    pub short_id: String,
    pub support_x25519mlkem768: bool,
}

#[derive(Serialize)]
#[serde(tag = "type")]
pub(crate) enum MihomoProxyGroup {
    #[serde(rename = "select")]
    Select {
        name: &'static str,
        proxies: Vec<String>,
    },
    #[serde(rename = "url-test")]
    UrlTest {
        name: &'static str,
        proxies: Vec<String>,
        url: &'static str,
        interval: u64,
        tolerance: u64,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) struct MihomoRuleProvider {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub behavior: &'static str,
    pub format: &'static str,
    pub path: String,
    pub url: String,
    pub interval: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
}
