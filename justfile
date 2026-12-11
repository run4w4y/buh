set positional-arguments

# Additional component namespaces (`just api ...`, `just dsl ...`, `just web ...`, `just tf ...`).
mod api '.just/api.just'
mod dsl '.just/dsl.just'
mod web '.just/web.just'
mod tf 'terraform-provider-buh'

[private]
default:
    @just --list --list-submodules

[private]
ensure-assets:
    @if [ ! -f crates/app/assets/tailwind.css ]; then \
        mkdir -p crates/app/assets && \
        tailwindcss -i crates/app/tailwind.css -o crates/app/assets/tailwind.css; \
    fi
    @if [ ! -f crates/ui-kit/assets/floating.bundle.js ]; then \
        just web floating; \
    fi
    @if [ ! -f crates/ui-kit/assets/cm6.bundle.js ]; then \
        just web editor; \
    fi
    @if [ ! -f crates/ui-kit/assets/dsl-worker/worker.js ]; then \
        just web worker; \
    fi

# Build workspace crates, standalone buh-api, and buh server (or pass explicit Cargo args).
build *args: ensure-assets
    @if [ "$#" -gt 0 ]; then \
        cargo build --locked "$@"; \
    else \
        cargo build --locked --workspace --exclude buh && \
        cargo build --locked -p buh --features server; \
    fi

# Format Rust, DSL, web TypeScript, Go, and Terraform files (pass --check to verify without modifying).
[arg("check", long="check", value="true")]
format check="false":
    #!/usr/bin/env bash
    set -euo pipefail
    if [ "{{ check }}" = "true" ]; then
        cargo fmt --all -- --check
        just dsl format --check
        just web format --check
        just tf format --check
    else
        cargo fmt --all
        just dsl format
        just web format
        just tf format
    fi

alias fmt := format

# Lint Rust (workspace, buh server, buh WASM) with Clippy, DSL files, web TypeScript with tsrs + oxlint, and Go provider with go vet.
lint *args: ensure-assets
    @if [ "$#" -gt 0 ]; then \
        cargo clippy --locked "$@"; \
    else \
        cargo clippy --locked --workspace --exclude buh --all-targets -- -D warnings && \
        cargo clippy --locked -p buh --features server --all-targets -- -D warnings && \
        cargo clippy --locked -p buh --features web --target wasm32-unknown-unknown -- -D warnings && \
        just dsl check && \
        just web check && \
        just web lint && \
        just tf lint; \
    fi

# Run fast static checks (formatting check + linters).
check: (format "true") lint

# Run tests (unit + web + Go by default; pass --integration/-i or --all/-a; use `-- <nextest args>` to filter).
[arg("integration", long="integration", short="i", value="true")]
[arg("all", long="all", short="a", value="true")]
test integration="false" all="false" *args: ensure-assets
    #!/usr/bin/env bash
    set -euo pipefail
    shift 2 || true
    if [ "$#" -gt 0 ]; then
        if [ "{{ integration }}" = "true" ]; then
            cargo nextest run --locked --profile integration "$@"
        else
            cargo nextest run --locked "$@"
        fi
        exit 0
    fi

    if [ "{{ all }}" = "true" ]; then
        cargo nextest run --locked --profile unit --workspace --exclude buh
        cargo nextest run --locked --profile unit -p buh --features server
        just web test
        just tf test
        cargo nextest run --locked --profile integration --workspace --exclude buh
        cargo nextest run --locked --profile integration -p buh --features server
    elif [ "{{ integration }}" = "true" ]; then
        cargo nextest run --locked --profile integration --workspace --exclude buh
        cargo nextest run --locked --profile integration -p buh --features server
    else
        cargo nextest run --locked --profile unit --workspace --exclude buh
        cargo nextest run --locked --profile unit -p buh --features server
        just web test
        just tf test
    fi

# Run the full local CI suite (format check, lint, unit + web + Go tests, and Go OpenAPI client drift check).
ci: check test
    just tf gen-check

# Run unified local dev server (`dx serve`, in-memory) and auto-seed via Terraform unless --no-seed is passed.
[arg("port", long="port", short="p")]
[arg("seed", long="no-seed", value="false")]
dev port="8080" seed="true" *args:
    #!/usr/bin/env bash
    set -euo pipefail
    shift 2 || true
    if [ "{{ seed }}" = "false" ]; then
        just web dev --port "{{ port }}" --no-seed "$@"
    else
        just web dev --port "{{ port }}" "$@"
    fi

# Clean ephemeral local dev state and exported build artifacts.
clean:
    rm -rf .dev/bin .dev/dev.tfrc .dev/terraform.tfstate .dev/terraform.tfstate.backup dist
