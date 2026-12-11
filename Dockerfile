FROM oven/bun:1-slim AS bun

FROM node:24-slim AS web
COPY --from=bun /usr/local/bin/bun /usr/local/bin/bun
WORKDIR /src/web
COPY web/package.json web/bun.lock ./
COPY web/editor/package.json ./editor/package.json
COPY web/floating/package.json ./floating/package.json
COPY web/e2e/package.json ./e2e/package.json
RUN bun install --frozen-lockfile
COPY web/tsconfig.base.json web/tsconfig.node.json web/tsconfig.json ./
COPY web/editor/tsconfig.json web/editor/tsconfig.worker.json web/editor/tsconfig.build.json web/editor/vite.config.ts ./editor/
COPY web/editor/src ./editor/src
COPY web/floating/tsconfig.json web/floating/tsconfig.build.json web/floating/vite.config.ts ./floating/
COPY web/floating/src ./floating/src
RUN bun run --filter @buh/editor build && bun run --filter @buh/floating build

FROM rust:1.99.0-trixie AS build
WORKDIR /app

ARG DX_VERSION=0.7.10
ARG WASM_BINDGEN_VERSION=0.2.130
ARG TAILWIND_VERSION=4.3.5

RUN apt-get update \
    && apt-get install -y --no-install-recommends binaryen ca-certificates curl pkg-config \
    && rm -rf /var/lib/apt/lists/* \
    && rustup target add wasm32-unknown-unknown \
    && curl -fsSL "https://github.com/tailwindlabs/tailwindcss/releases/download/v${TAILWIND_VERSION}/tailwindcss-linux-x64" -o /usr/local/bin/tailwindcss \
    && chmod +x /usr/local/bin/tailwindcss \
    && curl -fsSL "https://github.com/DioxusLabs/dioxus/releases/download/v${DX_VERSION}/dx-x86_64-unknown-linux-gnu.tar.gz" -o /tmp/dx.tar.gz \
    && tar -xzf /tmp/dx.tar.gz -C /usr/local/bin \
    && rm -f /tmp/dx.tar.gz \
    && chmod +x /usr/local/bin/dx \
    && curl -fsSL "https://github.com/wasm-bindgen/wasm-bindgen/releases/download/${WASM_BINDGEN_VERSION}/wasm-bindgen-${WASM_BINDGEN_VERSION}-x86_64-unknown-linux-musl.tar.gz" -o /tmp/wbg.tar.gz \
    && tar -xzf /tmp/wbg.tar.gz --strip-components=1 -C /usr/local/bin "wasm-bindgen-${WASM_BINDGEN_VERSION}-x86_64-unknown-linux-musl/wasm-bindgen" \
    && rm -f /tmp/wbg.tar.gz \
    && chmod +x /usr/local/bin/wasm-bindgen

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY --from=web /src/web/editor/dist/cm6.bundle.js ./crates/ui-kit/assets/cm6.bundle.js
COPY --from=web /src/web/floating/dist/floating.bundle.js ./crates/ui-kit/assets/floating.bundle.js
COPY --from=web /src/web/editor/dist/worker.js /tmp/dsl-worker.js

RUN mkdir -p crates/app/assets \
    && tailwindcss -i crates/app/tailwind.css -o crates/app/assets/tailwind.css --minify \
    && cargo build --locked --release --target wasm32-unknown-unknown -p dsl-wasm-worker \
    && mkdir -p crates/ui-kit/assets/dsl-worker \
    && wasm-bindgen --target web --no-typescript --out-dir crates/ui-kit/assets/dsl-worker target/wasm32-unknown-unknown/release/dsl_wasm_worker.wasm \
    && mv /tmp/dsl-worker.js crates/ui-kit/assets/dsl-worker/worker.js \
    && dx bundle --package buh --web --release \
    && mkdir -p /out \
    && cp -r target/dx/buh/release/web/public /out/public \
    && if [ -f target/dx/buh/release/web/buh ]; then \
         cp target/dx/buh/release/web/buh /out/buh; \
       else \
         cp target/dx/buh/release/web/server /out/buh; \
       fi \
    && strip /out/buh \
    && chmod 0755 /out/buh

FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY --from=build /out/ ./

ENV IP=0.0.0.0 \
    PORT=8080 \
    BUH_INTERNAL_BIND=0.0.0.0:28086 \
    RUST_LOG=buh=info,service=info,tower_http=warn

USER 65534:65534
EXPOSE 8080 28086
ENTRYPOINT ["/app/buh"]
