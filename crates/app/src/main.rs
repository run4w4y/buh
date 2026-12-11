#[cfg(feature = "server")]
mod context;
#[cfg(feature = "server")]
mod session;
// Dioxus `rsx!` macro expansions emit qualified paths on event handler closures.
#[allow(unused_qualifications)]
mod ui;

fn main() {
    #[cfg(feature = "server")]
    run_server();

    #[cfg(not(target_arch = "wasm32"))]
    #[cfg(not(feature = "server"))]
    dioxus::launch(ui::App);

    #[cfg(target_arch = "wasm32")]
    dioxus::launch(ui::App);
}

#[cfg(feature = "server")]
fn run_server() {
    use std::sync::Arc;
    use std::time::Duration;

    use clap::Parser;
    use dioxus::server::axum::{Extension, Router, routing::get};
    use server::{
        AppConfig, Cli, ServerRuntime, http, public_router, redacted_trace_layer,
        spawn_background_tasks,
    };
    use tokio::runtime::Handle;
    use tracing::info;

    use crate::context::AppContext;

    let cli = Cli::parse();
    let config = AppConfig::load(&cli).expect("load buh configuration");

    enum ServerMode {
        Remote {
            ctx: Arc<AppContext>,
        },
        Unified {
            runtime: Arc<ServerRuntime>,
            ctx: Arc<AppContext>,
            expose_hy2_auth: bool,
        },
    }

    async fn init_mode(config: &AppConfig, handle: &Handle) -> ServerMode {
        if let Some(api_url) = config.api.url.clone() {
            info!(api_url = %api_url, "starting buh console in standalone web mode");

            let ctx = Arc::new(
                AppContext::from_remote_api(config, &api_url)
                    .await
                    .expect("initialize remote buh console context"),
            );

            let cleanup_ctx = Arc::clone(&ctx);
            handle.spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    cleanup_ctx.login_limiter.retain_recent();
                }
            });

            ServerMode::Remote { ctx }
        } else {
            let runtime = Arc::new(
                ServerRuntime::from_config(config)
                    .await
                    .expect("initialize buh backend"),
            );
            let ctx = Arc::new(AppContext::from_local_runtime(config, Arc::clone(&runtime)));

            let cleanup_ctx = Arc::clone(&ctx);
            spawn_background_tasks(
                handle,
                Arc::clone(&runtime),
                config,
                Some(move || {
                    cleanup_ctx.login_limiter.retain_recent();
                }),
            );

            ServerMode::Unified {
                runtime,
                ctx,
                expose_hy2_auth: config.hysteria.auth_on_main_listener,
            }
        }
    }

    fn build_router(mode: &ServerMode) -> Router {
        match mode {
            ServerMode::Remote { ctx } => Router::new()
                .route("/", get(http::plain_not_found))
                .route("/health", get(http::health))
                .route("/ready", get(http::health))
                .merge(dioxus::server::router(ui::App))
                .layer(Extension(Arc::clone(ctx)))
                .layer(redacted_trace_layer()),
            ServerMode::Unified {
                runtime,
                ctx,
                expose_hy2_auth,
            } => public_router(Arc::clone(runtime), *expose_hy2_auth)
                .merge(dioxus::server::router(ui::App))
                .layer(Extension(Arc::clone(ctx)))
                .layer(redacted_trace_layer()),
        }
    }

    // In release builds, run everything on one Tokio runtime directly via `axum::serve`.
    #[cfg(not(debug_assertions))]
    {
        use server::config::listen_addr_from_env;

        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("build tokio runtime");

        rt.block_on(async move {
            let handle = Handle::current();
            let _telemetry_guard = telemetry::init_telemetry(&config.telemetry, "buh", &handle)
                .expect("initialize telemetry");
            let mode = init_mode(&config, &handle).await;
            let router = build_router(&mode);

            let bind = listen_addr_from_env();
            let listener = tokio::net::TcpListener::bind(&bind)
                .await
                .unwrap_or_else(|err| panic!("bind public listener on {bind}: {err}"));

            info!(bind = %bind, "buh listening");

            dioxus::server::axum::serve(listener, router)
                .await
                .expect("run buh HTTP server");
        });
    }

    // In debug builds, keep `dioxus::serve` so `dx serve` hot-reload continues to work,
    // using a single worker thread for the pre-serve telemetry/background runtime.
    #[cfg(debug_assertions)]
    {
        let bg_runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("build background tokio runtime");

        let _telemetry_guard =
            telemetry::init_telemetry(&config.telemetry, "buh", bg_runtime.handle())
                .expect("initialize telemetry");
        let mode = Arc::new(bg_runtime.block_on(init_mode(&config, bg_runtime.handle())));

        dioxus::serve(move || {
            let mode = Arc::clone(&mode);
            async move { Ok(build_router(&mode)) }
        });
    }
}
