set working-directory := '..'
set positional-arguments

# Format `.buh` routing rule files (pass --check to verify without modifying).
[arg("check", long="check", value="true")]
format check="false" *paths:
    #!/usr/bin/env bash
    set -euo pipefail
    shift || true
    targets=("$@")
    if [ "${#targets[@]}" -eq 0 ]; then
        targets=("dev/terraform/rules")
    fi
    if [ "{{ check }}" = "true" ]; then
        cargo run --locked -q -p dsl-cli --bin buh-dsl -- fmt --check "${targets[@]}"
    else
        cargo run --locked -q -p dsl-cli --bin buh-dsl -- fmt "${targets[@]}"
    fi

alias fmt := format

# Check `.buh` routing rule files for syntax and semantic diagnostics.
check *paths:
    #!/usr/bin/env bash
    set -euo pipefail
    targets=("$@")
    if [ "${#targets[@]}" -eq 0 ]; then
        cargo run --locked -q -p dsl-cli --bin buh-dsl -- check --rule-sets geosite-ads dev/terraform/rules
    else
        cargo run --locked -q -p dsl-cli --bin buh-dsl -- check "${targets[@]}"
    fi

# Run the standalone buh-dsl Language Server over stdio.
lsp *args:
    cargo run --locked -q -p dsl-cli --bin buh-dsl -- lsp "$@"
