#[cfg(test)]
mod test;

use std::collections::HashMap;
use std::env;
use std::io::stderr;
use std::thread;

use anyhow::{Context, Result, bail};
use opentelemetry::KeyValue;
use opentelemetry::trace::TracerProvider as _;
use opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge;
use opentelemetry_otlp::{LogExporter, Protocol, SpanExporter, WithExportConfig};
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::logs::SdkLoggerProvider;
use opentelemetry_sdk::trace::SdkTracerProvider;
use serde::Deserialize;
use strum::EnumString;
use tokio::runtime::Handle;
use tracing::Subscriber;
use tracing_subscriber::filter::{EnvFilter, LevelFilter, filter_fn};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{Layer, Registry};

const OTEL_SUPPRESSED_TARGETS: &[&str] = &[
    "opentelemetry",
    "opentelemetry_sdk",
    "opentelemetry_otlp",
    "opentelemetry_http",
    "tonic",
    "hyper",
    "hyper_util",
    "h2",
    "reqwest",
    "tower",
    "rustls",
];

/// Stderr log rendering format.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum LogFormat {
    #[default]
    Text,
    Json,
}

/// Wire transport used for OTLP trace and log export.
#[derive(Clone, Copy, Debug, Default, Deserialize, EnumString, Eq, PartialEq)]
#[strum(ascii_case_insensitive)]
pub enum OtlpProtocol {
    #[default]
    #[serde(rename = "grpc")]
    #[strum(serialize = "grpc")]
    Grpc,
    #[serde(rename = "http/protobuf")]
    #[strum(serialize = "http/protobuf")]
    HttpProtobuf,
}

/// Optional `[telemetry]` configuration section.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct TelemetryConfig {
    pub log_format: LogFormat,
    pub service_name: Option<String>,
    pub otlp_endpoint: Option<String>,
    pub otlp_protocol: OtlpProtocol,
}

/// Owns optional OpenTelemetry providers and flushes them on [`Self::shutdown`] or drop.
pub struct TelemetryGuard {
    tracer_provider: Option<SdkTracerProvider>,
    logger_provider: Option<SdkLoggerProvider>,
}

impl TelemetryGuard {
    pub fn shutdown(mut self) {
        self.shutdown_inner();
    }

    fn shutdown_inner(&mut self) {
        let tracer = self.tracer_provider.take();
        let logger = self.logger_provider.take();

        if tracer.is_none() && logger.is_none() {
            return;
        }

        outside_tokio(move || {
            if let Some(provider) = tracer
                && let Err(error) = provider.shutdown()
            {
                eprintln!("warning: failed to shut down OpenTelemetry tracer provider: {error}");
            }

            if let Some(provider) = logger
                && let Err(error) = provider.shutdown()
            {
                eprintln!("warning: failed to shut down OpenTelemetry logger provider: {error}");
            }
        });
    }
}

impl Drop for TelemetryGuard {
    fn drop(&mut self) {
        self.shutdown_inner();
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct SignalExport {
    endpoint: String,
    protocol: OtlpProtocol,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ResolvedTelemetry {
    log_format: LogFormat,
    service_name: String,
    rust_log: Option<String>,
    traces: Option<SignalExport>,
    logs: Option<SignalExport>,
}

/// Initializes stderr structured logging and optional OpenTelemetry OTLP trace and log export.
pub fn init_telemetry(
    config: &TelemetryConfig,
    default_service_name: &str,
    runtime: &Handle,
) -> Result<TelemetryGuard> {
    let (subscriber, guard) = build_telemetry(config, default_service_name, runtime, env::vars())?;

    subscriber
        .try_init()
        .context("initialize tracing subscriber")?;

    Ok(guard)
}

pub(crate) fn build_telemetry(
    config: &TelemetryConfig,
    default_service_name: &str,
    runtime: &Handle,
    env_vars: impl IntoIterator<Item = (String, String)>,
) -> Result<(impl Subscriber + Send + Sync, TelemetryGuard)> {
    let resolved = resolve_telemetry(config, default_service_name, env_vars)?;
    let resource = (resolved.traces.is_some() || resolved.logs.is_some()).then(|| {
        Resource::builder()
            .with_service_name(resolved.service_name.clone())
            .with_attribute(KeyValue::new("service.version", env!("CARGO_PKG_VERSION")))
            .build()
    });

    let tracer_provider = match (&resolved.traces, &resource) {
        (Some(signal), Some(resource)) => Some(build_tracer_provider(signal, resource, runtime)?),
        _ => None,
    };
    let logger_provider = match (&resolved.logs, &resource) {
        (Some(signal), Some(resource)) => Some(build_logger_provider(signal, resource, runtime)?),
        _ => None,
    };

    let rust_log = resolved.rust_log.as_deref();
    let fmt_layer = match resolved.log_format {
        LogFormat::Text => tracing_subscriber::fmt::layer().with_writer(stderr).boxed(),
        LogFormat::Json => tracing_subscriber::fmt::layer()
            .with_writer(stderr)
            .json()
            .with_current_span(true)
            .with_span_list(true)
            .boxed(),
    }
    .with_filter(env_filter_from(rust_log));

    let trace_layer = tracer_provider.as_ref().map(|provider| {
        tracing_opentelemetry::layer()
            .with_tracer(provider.tracer(resolved.service_name.clone()))
            .with_filter(env_filter_from(rust_log))
            .with_filter(filter_fn(|meta| !is_otel_internal_target(meta.target())))
    });

    let log_layer = logger_provider.as_ref().map(|provider| {
        OpenTelemetryTracingBridge::new(provider)
            .with_filter(env_filter_from(rust_log))
            .with_filter(filter_fn(|meta| !is_otel_internal_target(meta.target())))
    });

    let subscriber = Registry::default()
        .with(fmt_layer)
        .with(trace_layer)
        .with(log_layer);

    Ok((
        subscriber,
        TelemetryGuard {
            tracer_provider,
            logger_provider,
        },
    ))
}

fn resolve_telemetry(
    config: &TelemetryConfig,
    default_service_name: &str,
    env_vars: impl IntoIterator<Item = (String, String)>,
) -> Result<ResolvedTelemetry> {
    let vars: HashMap<String, String> = env_vars
        .into_iter()
        .filter(|(key, _)| key == "RUST_LOG" || key.starts_with("OTEL_"))
        .collect();

    let rust_log = non_empty(&vars, "RUST_LOG").map(str::to_owned);
    let service_name = non_empty(&vars, "OTEL_SERVICE_NAME")
        .or_else(|| {
            config
                .service_name
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
        })
        .unwrap_or(default_service_name)
        .to_owned();

    let disabled = non_empty(&vars, "OTEL_SDK_DISABLED")
        .is_some_and(|value| value.eq_ignore_ascii_case("true"));

    if disabled {
        return Ok(ResolvedTelemetry {
            log_format: config.log_format,
            service_name,
            rust_log,
            traces: None,
            logs: None,
        });
    }

    let traces = resolve_signal(
        config,
        &vars,
        "OTEL_TRACES_EXPORTER",
        "OTEL_EXPORTER_OTLP_TRACES_ENDPOINT",
        "OTEL_EXPORTER_OTLP_TRACES_PROTOCOL",
        "v1/traces",
    )?;
    let logs = resolve_signal(
        config,
        &vars,
        "OTEL_LOGS_EXPORTER",
        "OTEL_EXPORTER_OTLP_LOGS_ENDPOINT",
        "OTEL_EXPORTER_OTLP_LOGS_PROTOCOL",
        "v1/logs",
    )?;

    Ok(ResolvedTelemetry {
        log_format: config.log_format,
        service_name,
        rust_log,
        traces,
        logs,
    })
}

fn resolve_signal(
    config: &TelemetryConfig,
    vars: &HashMap<String, String>,
    exporter_var: &str,
    signal_endpoint_var: &str,
    signal_protocol_var: &str,
    http_path: &str,
) -> Result<Option<SignalExport>> {
    if let Some(exporter) = non_empty(vars, exporter_var) {
        if exporter.eq_ignore_ascii_case("none") {
            return Ok(None);
        }

        if !exporter.eq_ignore_ascii_case("otlp") {
            bail!("unsupported {exporter_var} value {exporter:?}; expected \"otlp\" or \"none\"");
        }
    }

    let (base_endpoint, append_http_path) =
        if let Some(endpoint) = non_empty(vars, signal_endpoint_var) {
            (endpoint, false)
        } else if let Some(endpoint) = non_empty(vars, "OTEL_EXPORTER_OTLP_ENDPOINT") {
            (endpoint, true)
        } else if let Some(endpoint) = config
            .otlp_endpoint
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            (endpoint, true)
        } else {
            return Ok(None);
        };

    let protocol = if let Some(raw) = non_empty(vars, signal_protocol_var) {
        parse_protocol(signal_protocol_var, raw)?
    } else if let Some(raw) = non_empty(vars, "OTEL_EXPORTER_OTLP_PROTOCOL") {
        parse_protocol("OTEL_EXPORTER_OTLP_PROTOCOL", raw)?
    } else {
        config.otlp_protocol
    };

    let endpoint = match protocol {
        OtlpProtocol::Grpc => base_endpoint.to_owned(),
        OtlpProtocol::HttpProtobuf if append_http_path => {
            format!("{}/{http_path}", base_endpoint.trim_end_matches('/'))
        }
        OtlpProtocol::HttpProtobuf => base_endpoint.to_owned(),
    };

    Ok(Some(SignalExport { endpoint, protocol }))
}

fn parse_protocol(var: &str, raw: &str) -> Result<OtlpProtocol> {
    match raw.parse::<OtlpProtocol>() {
        Ok(protocol) => Ok(protocol),
        Err(_) => bail!("unsupported {var} value {raw:?}; expected \"grpc\" or \"http/protobuf\""),
    }
}

fn non_empty<'a>(vars: &'a HashMap<String, String>, key: &str) -> Option<&'a str> {
    vars.get(key)
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
}

fn env_filter_from(rust_log: Option<&str>) -> EnvFilter {
    EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .parse_lossy(rust_log.unwrap_or(""))
}

fn is_otel_internal_target(target: &str) -> bool {
    OTEL_SUPPRESSED_TARGETS.iter().any(|prefix| {
        target == *prefix
            || target
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with("::"))
    })
}

fn build_tracer_provider(
    signal: &SignalExport,
    resource: &Resource,
    runtime: &Handle,
) -> Result<SdkTracerProvider> {
    let endpoint = signal.endpoint.clone();
    let exporter = match signal.protocol {
        OtlpProtocol::Grpc => {
            let _entered = runtime.enter();

            SpanExporter::builder()
                .with_tonic()
                .with_endpoint(endpoint)
                .build()
                .context("build OTLP gRPC span exporter")?
        }
        OtlpProtocol::HttpProtobuf => outside_tokio(move || {
            SpanExporter::builder()
                .with_http()
                .with_endpoint(endpoint)
                .with_protocol(Protocol::HttpBinary)
                .build()
        })
        .context("build OTLP HTTP span exporter")?,
    };

    Ok(SdkTracerProvider::builder()
        .with_resource(resource.clone())
        .with_batch_exporter(exporter)
        .build())
}

fn build_logger_provider(
    signal: &SignalExport,
    resource: &Resource,
    runtime: &Handle,
) -> Result<SdkLoggerProvider> {
    let endpoint = signal.endpoint.clone();
    let exporter = match signal.protocol {
        OtlpProtocol::Grpc => {
            let _entered = runtime.enter();

            LogExporter::builder()
                .with_tonic()
                .with_endpoint(endpoint)
                .build()
                .context("build OTLP gRPC log exporter")?
        }
        OtlpProtocol::HttpProtobuf => outside_tokio(move || {
            LogExporter::builder()
                .with_http()
                .with_endpoint(endpoint)
                .with_protocol(Protocol::HttpBinary)
                .build()
        })
        .context("build OTLP HTTP log exporter")?,
    };

    Ok(SdkLoggerProvider::builder()
        .with_resource(resource.clone())
        .with_batch_exporter(exporter)
        .build())
}

fn outside_tokio<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    if Handle::try_current().is_err() {
        return work();
    }

    thread::spawn(work)
        .join()
        .expect("telemetry helper thread panicked")
}
