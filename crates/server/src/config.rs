use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Parser, ValueEnum};
use figment::providers::{Format, Json, Serialized, Toml};
use figment::value::{Dict, Map, Value};
use figment::{Figment, Metadata, Profile, Provider};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use telemetry::TelemetryConfig;

const ENV_PREFIX: &str = "BUH_";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BackendMode {
    #[default]
    VaultConsul,
    Memory,
}

#[derive(Parser, Debug, Default)]
#[command(name = "buh", about = "VPN control plane and subscription hub")]
pub struct Cli {
    /// Optional TOML or JSON config file (`BUH_CONFIG`).
    #[arg(long, env = "BUH_CONFIG")]
    pub config: Option<PathBuf>,

    /// Persistence & secrets backend (`vault-consul` or `memory`).
    #[arg(long, value_enum)]
    pub backend: Option<BackendMode>,

    /// Public base URL embedded in generated subscription links.
    #[arg(long)]
    pub public_base_url: Option<String>,

    /// Internal Hysteria 2 HTTP auth callback bind address (`host:port`).
    #[arg(long)]
    pub internal_bind: Option<String>,

    /// Optional remote `buh-api` base URL for standalone webapp BFF mode (`BUH_API_URL`).
    #[arg(long)]
    pub api_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VaultSettings {
    pub addr: String,
    pub kv_mount: String,
    pub kv_path: String,
    pub transit_mount: String,
    pub transit_key: String,
    pub userpass_mount: String,
    pub token_file: Option<PathBuf>,
    pub token: Option<SecretString>,
}

impl Default for VaultSettings {
    fn default() -> Self {
        Self {
            addr: "https://vault.service.consul:8200".to_owned(),
            kv_mount: "secret".to_owned(),
            kv_path: "buh/config".to_owned(),
            transit_mount: "transit".to_owned(),
            transit_key: "buh-devices".to_owned(),
            userpass_mount: "buh-userpass".to_owned(),
            token_file: Some(PathBuf::from("/secrets/vault_token")),
            token: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ConsulSettings {
    pub addr: String,
    pub prefix: String,
    pub auth_method: String,
    pub jwt_file: Option<PathBuf>,
    pub token: Option<SecretString>,
}

impl Default for ConsulSettings {
    fn default() -> Self {
        Self {
            addr: "https://consul.service.consul:8501".to_owned(),
            prefix: "buh".to_owned(),
            auth_method: "nomad-workloads".to_owned(),
            jwt_file: None,
            token: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct XraySettings {
    pub api_addr: Option<String>,
    pub inbound_tag: String,
    pub reconcile_secs: u64,
}

impl Default for XraySettings {
    fn default() -> Self {
        Self {
            api_addr: None,
            inbound_tag: "vless-reality".to_owned(),
            reconcile_secs: 20,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HysteriaSettings {
    pub api_addr: Option<String>,
    pub auth_on_main_listener: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NomadSettings {
    pub enabled: bool,
    pub addr: String,
    pub namespace: String,
    pub token_file: Option<PathBuf>,
    pub token: Option<SecretString>,
    pub xray_job: String,
    pub hysteria_job: String,
    pub refresh_secs: u64,
    pub default_xray_sni: Option<String>,
    pub default_hysteria_sni: Option<String>,
    pub default_xray_fingerprint: String,
}

impl Default for NomadSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            addr: "https://nomad-servers.service.consul:4646".to_owned(),
            namespace: "default".to_owned(),
            token_file: Some(PathBuf::from("/secrets/nomad_token")),
            token: None,
            xray_job: "xray".to_owned(),
            hysteria_job: "hysteria".to_owned(),
            refresh_secs: 20,
            default_xray_sni: None,
            default_hysteria_sni: None,
            default_xray_fingerprint: "chrome".to_owned(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ApiSettings {
    /// Optional remote `buh-api` base URL for standalone webapp BFF mode (`BUH_API_URL` / `BUH_API__URL`).
    pub url: Option<String>,
    /// Optional bearer token override for `/api/v1` (`BUH_API_TOKEN` / `BUH_API__TOKEN`).
    pub token: Option<SecretString>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NodesSettings {
    /// Enable the store-backed API/UI node source (`BUH_NODES__API_ENABLED`).
    pub api_enabled: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppConfig {
    pub backend: BackendMode,
    pub public_base_url: String,
    pub internal_bind: String,
    pub cookie_secure: bool,
    pub session_secret: Option<SecretString>,
    pub cluster_ca_file: Option<PathBuf>,
    pub github_token: Option<SecretString>,
    pub api: ApiSettings,
    pub vault: VaultSettings,
    pub consul: ConsulSettings,
    pub nodes: NodesSettings,
    pub nomad: NomadSettings,
    pub xray: XraySettings,
    pub hysteria: HysteriaSettings,
    pub telemetry: TelemetryConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            backend: BackendMode::VaultConsul,
            public_base_url: "http://127.0.0.1:8080".to_owned(),
            internal_bind: "0.0.0.0:28086".to_owned(),
            cookie_secure: true,
            session_secret: None,
            cluster_ca_file: None,
            github_token: None,
            api: ApiSettings::default(),
            vault: VaultSettings::default(),
            consul: ConsulSettings::default(),
            nodes: NodesSettings::default(),
            nomad: NomadSettings::default(),
            xray: XraySettings::default(),
            hysteria: HysteriaSettings::default(),
            telemetry: TelemetryConfig::default(),
        }
    }
}

/// Resolves the public HTTP listener address from standard `IP` and `PORT` environment variables.
pub fn listen_addr_from_env() -> String {
    let ip = env::var("IP")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "127.0.0.1".to_owned());
    let port = env::var("PORT")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "8080".to_owned());

    format!("{ip}:{port}")
}

struct DictProvider {
    name: &'static str,
    dict: Dict,
}

impl Provider for DictProvider {
    fn metadata(&self) -> Metadata {
        Metadata::named(self.name)
    }

    fn data(&self) -> Result<Map<Profile, Dict>, figment::Error> {
        Ok(Map::from([(Profile::Default, self.dict.clone())]))
    }
}

impl AppConfig {
    /// Loads configuration with precedence:
    /// defaults < config file (TOML/JSON) < environment (`BUH_*` & Nomad standard vars) < CLI flags.
    pub fn load(cli: &Cli) -> Result<Self> {
        Self::load_with_env(cli, env::vars())
    }

    pub fn load_with_env(
        cli: &Cli,
        env_vars: impl IntoIterator<Item = (String, String)>,
    ) -> Result<Self> {
        let mut figment = Figment::new();

        if let Some(path) = &cli.config {
            figment = figment.merge(load_file_figment(path)?);
        }

        let env_dict = parse_env(env_vars);
        figment = figment.merge(DictProvider {
            name: "buh environment",
            dict: env_dict,
        });

        if let Some(backend) = cli.backend {
            figment = figment.merge(Serialized::default("backend", backend));
        }

        if let Some(url) = &cli.public_base_url {
            figment = figment.merge(Serialized::default("public_base_url", url));
        }

        if let Some(bind) = &cli.internal_bind {
            figment = figment.merge(Serialized::default("internal_bind", bind));
        }

        if let Some(api_url) = &cli.api_url {
            figment = figment.merge(Serialized::default("api.url", api_url));
        }

        let mut config: Self = figment
            .extract()
            .context("invalid buh application configuration")?;

        config.public_base_url = config.public_base_url.trim_end_matches('/').to_owned();

        if config.public_base_url.is_empty() {
            bail!("public_base_url cannot be empty");
        }

        config.api.url = config
            .api
            .url
            .map(|url| url.trim().trim_end_matches('/').to_owned())
            .filter(|url| !url.is_empty());

        Ok(config)
    }
}

fn load_file_figment(path: &Path) -> Result<Figment> {
    let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;

    match path.extension().and_then(|ext| ext.to_str()) {
        Some("toml") => Ok(Figment::from(Toml::string(&text))),
        Some("json") => Ok(Figment::from(Json::string(&text))),
        _ => bail!(
            "config file {} must have a .toml or .json extension",
            path.display()
        ),
    }
}

fn parse_env(env_vars: impl IntoIterator<Item = (String, String)>) -> Dict {
    let vars: BTreeMap<String, String> = env_vars.into_iter().collect();
    let mut dict = Dict::new();

    // Standard HashiCorp / Nomad workload environment variables.
    let aliases: &[(&str, &[&str])] = &[
        ("CLUSTER_CA_FILE", &["cluster_ca_file"]),
        ("GITHUB_TOKEN", &["github_token"]),
        ("VAULT_ADDR", &["vault", "addr"]),
        ("VAULT_TOKEN", &["vault", "token"]),
        ("VAULT_TOKEN_FILE", &["vault", "token_file"]),
        ("CONSUL_HTTPS_ADDR", &["consul", "addr"]),
        ("CONSUL_HTTP_ADDR", &["consul", "addr"]),
        ("CONSUL_HTTP_TOKEN", &["consul", "token"]),
        ("CONSUL_AUTH_METHOD", &["consul", "auth_method"]),
        ("CONSUL_JWT_FILE", &["consul", "jwt_file"]),
        ("NOMAD_ADDR", &["nomad", "addr"]),
        ("NOMAD_TOKEN", &["nomad", "token"]),
        ("NOMAD_NAMESPACE", &["nomad", "namespace"]),
    ];

    for (env_key, path) in aliases {
        if let Some(val) = vars.get(*env_key)
            && !val.trim().is_empty()
        {
            insert_nested(&mut dict, path, Value::from(val.clone()));
        }
    }

    // BUH_* overrides (supports both nested `BUH_VAULT__TRANSIT_KEY` and flat Nomad vars).
    for (key, value) in vars {
        if !key.starts_with(ENV_PREFIX) || key == "BUH_CONFIG" || value.trim().is_empty() {
            continue;
        }

        let mapped: Option<&[&str]> = match key.as_str() {
            "BUH_API_URL" => Some(&["api", "url"]),
            "BUH_API_TOKEN" => Some(&["api", "token"]),
            "BUH_VAULT_MOUNT" => Some(&["vault", "kv_mount"]),
            "BUH_VAULT_PATH" => Some(&["vault", "kv_path"]),
            "BUH_CONSUL_PREFIX" => Some(&["consul", "prefix"]),
            "BUH_XRAY_API_ADDR" => Some(&["xray", "api_addr"]),
            "BUH_XRAY_INBOUND_TAG" => Some(&["xray", "inbound_tag"]),
            "BUH_XRAY_RECONCILE_SECS" => Some(&["xray", "reconcile_secs"]),
            "BUH_HYSTERIA_API_ADDR" => Some(&["hysteria", "api_addr"]),
            _ => None,
        };

        let owned_segments: Vec<String>;
        let segments: Vec<&str> = if let Some(path) = mapped {
            path.to_vec()
        } else {
            owned_segments = key[ENV_PREFIX.len()..]
                .split("__")
                .filter(|part| !part.is_empty())
                .map(str::to_ascii_lowercase)
                .collect();
            owned_segments.iter().map(String::as_str).collect()
        };

        if segments.is_empty() {
            continue;
        }

        let figment_value = parse_typed_env_value(&segments, value);
        insert_nested(&mut dict, &segments, figment_value);
    }

    dict
}

fn parse_typed_env_value(segments: &[&str], raw: String) -> Value {
    match segments {
        ["cookie_secure"]
        | ["nodes", "api_enabled"]
        | ["nomad", "enabled"]
        | ["hysteria", "auth_on_main_listener"] => raw
            .parse::<bool>()
            .map(Value::from)
            .unwrap_or_else(|_| Value::from(raw)),
        ["nomad", "refresh_secs"] | ["xray", "reconcile_secs"] => raw
            .parse::<u64>()
            .map(Value::from)
            .unwrap_or_else(|_| Value::from(raw)),
        _ => Value::from(raw),
    }
}

fn insert_nested(root: &mut Dict, segments: &[&str], value: Value) {
    let Some((&first, rest)) = segments.split_first() else {
        return;
    };

    if rest.is_empty() {
        root.insert(first.to_owned(), value);
        return;
    }

    let entry = root
        .entry(first.to_owned())
        .or_insert_with(|| Value::from(Dict::new()));

    if !matches!(entry, Value::Dict(..)) {
        *entry = Value::from(Dict::new());
    }

    if let Value::Dict(_, dict) = entry {
        insert_nested(dict, rest, value);
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn merges_toml_env_and_cli_layers_and_redacts_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("buh.toml");

        fs::write(
            &file,
            r#"
public_base_url = "https://file.example.com/"
cookie_secure = false

[vault]
transit_key = "file-key"

[xray]
reconcile_secs = 45
"#,
        )
        .unwrap();

        let env = [
            ("VAULT_TOKEN".into(), "super-secret-vault-token".into()),
            ("GITHUB_TOKEN".into(), "ghp_super_secret_token".into()),
            ("BUH_API_TOKEN".into(), "api-secret-token".into()),
            ("BUH_API_URL".into(), "http://127.0.0.1:8081/".into()),
            ("BUH_VAULT__TRANSIT_KEY".into(), "buh-devices".into()),
            ("BUH_COOKIE_SECURE".into(), "true".into()),
            ("BUH_XRAY_RECONCILE_SECS".into(), "15".into()),
            (
                "BUH_HYSTERIA__API_ADDR".into(),
                "http://172.26.64.1:28087".into(),
            ),
        ];

        let cli = Cli {
            config: Some(file),
            public_base_url: Some("https://cli.example.com/".into()),
            ..Cli::default()
        };

        let cfg = AppConfig::load_with_env(&cli, env).unwrap();

        assert_eq!(cfg.public_base_url, "https://cli.example.com");
        assert_eq!(cfg.api.url.as_deref(), Some("http://127.0.0.1:8081"));
        assert!(cfg.cookie_secure);
        assert_eq!(cfg.vault.transit_key, "buh-devices");
        assert_eq!(cfg.xray.reconcile_secs, 15);
        assert_eq!(
            cfg.hysteria.api_addr.as_deref(),
            Some("http://172.26.64.1:28087")
        );
        assert!(cfg.github_token.is_some());

        let debug = format!("{cfg:?}");
        assert!(!debug.contains("super-secret-vault-token"), "{debug}");
        assert!(!debug.contains("ghp_super_secret_token"), "{debug}");
        assert!(!debug.contains("api-secret-token"), "{debug}");
    }
}
