set working-directory := '..'
set positional-arguments

[private]
ensure-deps:
    @if [ ! -d web/node_modules ]; then \
        echo "web/node_modules is missing; run 'just web deps' first." >&2; \
        exit 1; \
    fi

# Install locked web workspace dependencies from web/bun.lock.
deps *args:
    cd web && bun install --frozen-lockfile "$@"

# Install web workspace dependencies and refresh web/bun.lock.
deps-update *args:
    cd web && bun install "$@"

# Type-check all web TypeScript workspaces with tsrs.
check: ensure-deps
    cd web && ./node_modules/.bin/tsrs --noEmit -p tsconfig.json && bun run --filter '*' check

# Lint web TypeScript sources with oxlint.
lint *args: ensure-deps
    cd web && ./node_modules/.bin/oxlint . "$@"

# Format web TypeScript and config files with oxfmt (pass --check to verify without modifying).
[arg("check", long="check", value="true")]
format check="false" *args: ensure-deps
    #!/usr/bin/env bash
    set -euo pipefail
    shift || true
    cd web
    if [ "{{ check }}" = "true" ]; then
        ./node_modules/.bin/oxfmt --check . "$@"
    else
        ./node_modules/.bin/oxfmt . "$@"
    fi

alias fmt := format

# Run web unit tests with Vitest.
test *args: ensure-deps
    cd web && node node_modules/vitest/vitest.mjs run "$@"

# Run all web static checks (type-check, lint, and format check).
verify: check lint (format "true")

# Rebuild Tailwind CSS v4 assets.
css *args:
    mkdir -p crates/app/assets
    tailwindcss -i crates/app/tailwind.css -o crates/app/assets/tailwind.css "$@"

# Rebuild the Floating UI browser bundle via Vite.
floating: ensure-deps
    cd web && bun run --filter @buh/floating build
    mkdir -p crates/ui-kit/assets
    cp web/floating/dist/floating.bundle.js crates/ui-kit/assets/floating.bundle.js

# Rebuild the CodeMirror 6 and DSL Web Worker JS bundles via Vite.
editor: ensure-deps
    cd web && bun run --filter @buh/editor build
    mkdir -p crates/ui-kit/assets
    cp web/editor/dist/cm6.bundle.js crates/ui-kit/assets/cm6.bundle.js
    @if [ -d crates/ui-kit/assets/dsl-worker ]; then \
        cp web/editor/dist/worker.js crates/ui-kit/assets/dsl-worker/worker.js; \
    fi

# Rebuild the off-main-thread DSL IDE Web Worker WASM and bundled worker.js asset.
worker: editor
    cargo build --locked --release --target wasm32-unknown-unknown -p dsl-wasm-worker
    rm -rf crates/ui-kit/assets/dsl-worker
    mkdir -p crates/ui-kit/assets/dsl-worker
    wasm-bindgen --target web --no-typescript --out-dir crates/ui-kit/assets/dsl-worker target/wasm32-unknown-unknown/release/dsl_wasm_worker.wasm
    cp web/editor/dist/worker.js crates/ui-kit/assets/dsl-worker/worker.js

# Build the Dioxus web app (server + WASM assets).
build *args: css floating worker
    dx build --package buh --web "$@"

# Bundle the release Dioxus web app (matches Dockerfile).
bundle *args: css floating worker
    dx bundle --package buh --web --release "$@"

# Run Playwright browser E2E tests against a built buh web app.
e2e *args: build
    cd web/e2e && node node_modules/@playwright/test/cli.js test --config playwright.config.ts "$@"

# Run the Dioxus dev server (standalone BFF if --api-url is set, or unified with optional Terraform seeding).
[arg("port", long="port", short="p")]
[arg("api_url", long="api-url")]
[arg("seed", long="no-seed", value="false")]
dev port="8080" api_url="" seed="true" *args: css floating worker
    #!/usr/bin/env bash
    set -euo pipefail
    shift 3 || true

    if [ -n "{{ api_url }}" ]; then
        BUH_BACKEND=memory \
        BUH_API_URL="{{ api_url }}" \
        BUH_API_TOKEN="${BUH_API_TOKEN:-dev-api-token}" \
        BUH_COOKIE_SECURE=false \
        BUH_PUBLIC_BASE_URL="http://127.0.0.1:{{ port }}" \
        dx serve --package buh --platform web --port "{{ port }}" "$@"
        exit 0
    fi

    should_seed="{{ seed }}"
    if [ "${BUH_DEV_SEED:-}" = "false" ] || [ "${BUH_DEV_SEED:-}" = "0" ]; then
        should_seed="false"
    fi

    SEED_PID=""
    cleanup() {
        if [ -n "${SEED_PID}" ]; then
            kill "${SEED_PID}" 2>/dev/null || true
            wait "${SEED_PID}" 2>/dev/null || true
        fi
    }
    trap cleanup EXIT INT TERM

    if [ "${should_seed}" = "true" ]; then
        just tf build
        rm -f .dev/terraform.tfstate .dev/terraform.tfstate.backup
        (
            for _ in $(seq 1 600); do
                if curl -sf "http://127.0.0.1:{{ port }}/ready" >/dev/null 2>&1; then
                    echo "[dev] server ready — seeding via dev/terraform..."
                    just tf seed --port "{{ port }}"
                    exit 0
                fi
                sleep 0.2
            done
            echo "[dev] timed out waiting for /ready; skipping Terraform seed" >&2
        ) &
        SEED_PID=$!
    fi

    BUH_BACKEND=memory \
    BUH_NODES__API_ENABLED=true \
    BUH_COOKIE_SECURE=false \
    BUH_PUBLIC_BASE_URL="http://127.0.0.1:{{ port }}" \
    dx serve --package buh --platform web --port "{{ port }}" "$@"
