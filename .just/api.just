set working-directory := '..'
set positional-arguments

# Run the standalone headless buh-api server (in-memory) with optional Terraform dev seeding.
[arg("port", long="port", short="p")]
[arg("seed", long="no-seed", value="false")]
dev port="8080" seed="true" *args:
    #!/usr/bin/env bash
    set -euo pipefail
    shift 2 || true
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
                    echo "[api dev] server ready — seeding via dev/terraform..."
                    just tf seed --port "{{ port }}"
                    exit 0
                fi
                sleep 0.2
            done
            echo "[api dev] timed out waiting for /ready; skipping Terraform seed" >&2
        ) &
        SEED_PID=$!
    fi

    IP="${IP:-127.0.0.1}" \
    PORT="{{ port }}" \
    BUH_BACKEND=memory \
    BUH_NODES__API_ENABLED=true \
    BUH_PUBLIC_BASE_URL="http://127.0.0.1:{{ port }}" \
    cargo run --locked -p server --bin buh-api -- "$@"

# Run the standalone buh-api binary with the current environment and CLI flags.
run *args:
    cargo run --locked -p server --bin buh-api -- "$@"

# Export the OpenAPI 3.1 specification from crates/api (gitignored output by default).
openapi out="dist/openapi/buh-v1.json":
    cargo run --locked -p api --bin export_openapi -- "{{ out }}"

# Lint crates/api and crates/server with Clippy.
lint *args:
    cargo clippy --locked -p api -p server --all-targets "$@" -- -D warnings

# Run unit tests for crates/api and crates/server.
test *args:
    cargo nextest run --locked --profile unit -p api -p server "$@"
