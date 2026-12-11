use std::sync::Arc;

use anyhow::Context;
use clap::Parser;
use server::config::{AppConfig, Cli, listen_addr_from_env};
use server::{ServerRuntime, public_router, redacted_trace_layer, spawn_background_tasks};
use tracing::info;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let config = AppConfig::load(&cli).context("load buh-api configuration")?;

    let _telemetry_guard = telemetry::init_telemetry(
        &config.telemetry,
        "buh-api",
        &tokio::runtime::Handle::current(),
    )
    .context("initialize telemetry")?;

    let runtime = Arc::new(
        ServerRuntime::from_config(&config)
            .await
            .context("initialize buh-api runtime")?,
    );

    spawn_background_tasks::<fn()>(
        &tokio::runtime::Handle::current(),
        Arc::clone(&runtime),
        &config,
        None,
    );

    let bind = listen_addr_from_env();
    let listener = tokio::net::TcpListener::bind(&bind)
        .await
        .with_context(|| format!("bind public listener on {bind}"))?;

    info!(bind = %bind, "buh-api listening");

    let app =
        public_router(runtime, config.hysteria.auth_on_main_listener).layer(redacted_trace_layer());

    axum::serve(listener, app)
        .await
        .context("run buh-api HTTP server")
}
