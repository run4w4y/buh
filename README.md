# buh

Self-hosted proxy control plane and multi-client subscription hub for Xray, Hysteria 2, Mihomo, sing-box, Happ, and raw share URIs.

## Features

- **Device & credential lifecycle** — create, toggle, rotate, and revoke per-device proxy credentials and subscription URLs.
- **Live data-plane sync** — reconciles VLESS-REALITY users against Xray's gRPC `HandlerService`, serves an internal HTTP auth callback for Hysteria 2, and revokes active Hysteria 2 sessions via its Traffic Stats API.
- **Multi-client profile rendering** — generates typed Mihomo/Clash YAML, sing-box JSON, Happ routing+URI, and Base64 share-URI subscriptions from unified global rule sets and routing bundles, with strict UA allowlisting, static BDD/trie rule optimization, and QR/deep-link sharing.
- **Secrets & storage** — Consul KV state + Vault Transit encryption and Vault Userpass admin auth in production, or an in-memory backend for local development.
- **Fullstack Rust UI** — Dioxus 0.7 web console (`/console`) styled with Tailwind CSS v4, plus structured logging and optional OTLP trace/log export.

## Workspace layout

- `crates/app` (`buh`) — Dioxus fullstack console UI + BFF (runs unified in-process with `crates/server`, or standalone against a remote `buh-api` via `BUH_API_URL`)
- `crates/server` (`buh-api`) — Dioxus-free control-plane server runtime, config layering, background reconciler, subscription routes, internal Hysteria 2 listener, and standalone headless API binary
- `crates/domain` — canonical models, rule IR, catalog types, and validation
- `crates/dsl/{lexer,parser,ast,cst,lower,fmt,ide,cli}` — modal lossless Logos lexer, shared Chumsky grammar (`Strict` / `Recovering`), flat AST backend, lossless `cstree` CST backend, pure AST lowering, canonical `tiny_pretty` formatter, embeddable WASM language intelligence (`dsl-ide`), and standalone `buh-dsl` CLI/LSP server (`tower-lsp-server`)
- `crates/rules-opt` — pure-Rust, WASM-compatible rule resolution, Stage 1 leaf compaction (`radix_trie`, `ipnet`, `iprange`, `range-set-blaze`), Stage 2 symbolic BDD static analysis (`biodivine-lib-bdd`), and composable opt-in target lowering middlewares (`regexsolver`, CIDR/port/domain algebras, bucket routing)
- `crates/catalog` — upstream community catalog discovery (MetaCubeX, Loyalsoldier, blackmatrix7) and synced rule-set feed fetching
- `crates/clients/{core,contract,mihomo,singbox,happ,uri}` — statically dispatched `ClientBackend` / `RuleDialect` backends and contract suite for Mihomo, sing-box, Happ, and Base64 URI clients
- `crates/service` — core control-plane service (`BuhService`)
- `crates/api` — versioned Axum + Aide `/api/v1` REST API and OpenAPI 3.1 exporter (published as the `openapi-buh-v1` CI artifact)
- `crates/edge/core`, `crates/edge/xray`, `crates/edge/hysteria` — edge control boundary, `protox`-compiled Xray `HandlerService` gRPC client, and Hysteria 2 Traffic Stats / auth client
- `crates/nodes/core`, `crates/nodes/api`, `crates/nodes/nomad` — pluggable `NodeSource` / `NodeSourceCatalog` discovery & management boundaries, store-backed API node source, and Nomad client node discovery
- `crates/store/core`, `crates/store/memory`, `crates/store/consul`, `crates/store/contract` — persistence backends & contract tests
- `crates/secrets/core`, `crates/secrets/vault` — Vault Transit/KV/Userpass integration
- `crates/telemetry` — `tracing` + OpenTelemetry OTLP setup
- `crates/ui-kit` — shared Dioxus UI primitives
- `web/` — Bun workspace (`editor`: CodeMirror 6 + DSL Web Worker TypeScript bundles built with Vite 8 and tested with Vitest; `e2e`: Playwright browser suite), type-checked with `tsrs`, linted with `oxlint`, and formatted with `oxfmt`
- `terraform-provider-buh` — Go `terraform-plugin-framework` provider with `oapi-codegen` client generated from `crates/api`

## Local development

The repository ships a Nix flake (`flake.nix`) pinned via `rust-toolchain.toml` with Rust, `wasm32-unknown-unknown`, `just`, `cargo-nextest`, `dioxus-cli` (`dx`), `wasm-bindgen-cli`, `tailwindcss_4`, `bun`, `nodejs_24`, `binaryen`, `go`, `oapi-codegen`, and `terraform`.

```bash
# Enter the dev shell (or run `direnv allow`)
nix develop

# List available recipes (including `api`, `web`, and `tf` namespaces)
just

# Unified dev server (in-memory backend + API node source + auto-seeded via dev/terraform)
just dev

# Start unified dev server with an empty in-memory store (skip Terraform seeding)
just dev --no-seed

# Or run the standalone headless API and standalone console webapp separately:
just api dev --port 8081
just web dev --port 8080 --api-url http://127.0.0.1:8081
```

Open `http://127.0.0.1:8080/console` and sign in with `admin` / `dev-password` (API bearer token in memory mode: `dev-api-token`).

## Checks & tests

```bash
just web deps         # install locked web workspace dependencies (`web/bun.lock`)
just format           # format Rust, DSL, web TypeScript, Go, and Terraform (`--check` to verify without writing)
just lint             # Clippy (workspace, server, WASM), DSL check, web `tsrs` + `oxlint`, and Go `go vet`
just check            # shorthand for `just format --check` + `just lint`
just test             # unit tests (Rust nextest + web Vitest + Go provider); pass `--integration` / `-i`, `--all` / `-a`, or `-- <nextest args>`
just ci               # `just check` + `just test` + `just tf gen-check`
just web verify       # web static checks (`tsrs`, `oxlint`, `oxfmt --check`)
just web build        # build the Dioxus server + WASM bundle
just web e2e          # run Playwright browser E2E tests against the built web app
just api openapi      # export OpenAPI 3.1 JSON to `dist/openapi/buh-v1.json`
just tf gen           # regenerate `terraform-provider-buh/internal/client/client.gen.go`
```

## Configuration

Configuration merges in order: defaults < TOML/JSON file (`--config` / `BUH_CONFIG`) < environment (`BUH_*` plus standard `VAULT_*` / `CONSUL_*` / `NOMAD_*` / `OTEL_*`) < CLI flags.

| Variable | Default | Description |
| --- | --- | --- |
| `IP` / `PORT` | `127.0.0.1` / `8080` | Public HTTP listener (`0.0.0.0:8080` in Docker) |
| `BUH_INTERNAL_BIND` | `0.0.0.0:28086` | Internal Hysteria 2 HTTP auth callback listener |
| `BUH_BACKEND` | `vault-consul` | `vault-consul` or `memory` |
| `BUH_API_URL` | *(unset — unified in-process mode)* | Point `buh` console at a standalone `buh-api` instance (standalone web BFF mode) |
| `BUH_API_TOKEN` / `BUH_API__TOKEN` | *(Vault KV `api_token`, or `dev-api-token` in memory)* | Bearer token for `/api/v1` |
| `BUH_SESSION_SECRET` | *(Vault KV `session_signing_key`, or dev default in memory)* | Optional session cookie signing key override for the console BFF |
| `BUH_NODES__API_ENABLED` | `false` | Enable store-backed API/UI edge node management (`POST/PUT/DELETE /api/v1/nodes` and console node creation) |
| `BUH_PUBLIC_BASE_URL` | `http://127.0.0.1:8080` | Public base URL embedded in subscription links |
| `BUH_COOKIE_SECURE` | `true` | Set `Secure` attribute on session cookies |
| `BUH_VAULT__KV_PATH` | `buh/config` | Vault KV v2 config path |
| `BUH_VAULT__TRANSIT_KEY` | `buh-devices` | Vault Transit key encrypting device secrets |
| `BUH_VAULT__USERPASS_MOUNT` | `buh-userpass` | Vault Userpass auth mount for console logins |
| `BUH_CONSUL__PREFIX` | `buh` | Consul KV key prefix |
| `BUH_NOMAD__ENABLED` | `false` | Enable dynamic VPN node discovery via the Nomad HTTP API |
| `NOMAD_ADDR` | `https://nomad-servers.service.consul:4646` | Nomad HTTP API address |
| `BUH_NOMAD__TOKEN_FILE` | `/secrets/nomad_token` | Nomad workload identity token path |
| `BUH_NOMAD__XRAY_JOB` / `BUH_NOMAD__HYSTERIA_JOB` | `xray` / `hysteria` | Nomad job IDs scanned for running VPN allocations |
| `BUH_XRAY__API_ADDR` | *(unset)* | Optional static fallback Xray gRPC `HandlerService` endpoint |
| `BUH_HYSTERIA__API_ADDR` | *(unset)* | Optional static fallback Hysteria 2 Traffic Stats API endpoint |
| `BUH_HYSTERIA__AUTH_ON_MAIN_LISTENER` | `false` | Mount `POST /internal/hy2/auth/{secret}` on the main listener instead of `BUH_INTERNAL_BIND` (for single-sidecar Consul Connect L7 deployments) |

## Container image & deployment

On pushes to `main`, `.github/workflows/ci.yml` runs the full Rust, web, DSL, and Go provider verification suite, publishes `ghcr.io/run4w4y/buh` (`:<sha>` and `:latest`) via `.github/workflows/docker.yml`, and dispatches `deploy-buh.yml` in `run4w4y/infrastructure` (requires the `INFRA_DISPATCH_TOKEN` secret with `Actions: write` on `run4w4y/infrastructure`). `v*` tags also publish tagged images via `docker.yml`.

The Nix flake also exports `packages.<system>.terraform-provider-buh` and `packages.<system>.buh-dsl` for local Terraform `filesystem_mirror` consumption and `.buh` DSL linting.
