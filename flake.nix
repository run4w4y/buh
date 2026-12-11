{
  description = "buh Rust & Dioxus development environment";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { nixpkgs, rust-overlay, ... }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
      perSystem = f: nixpkgs.lib.genAttrs systems (system:
        let
          pkgs = import nixpkgs {
            inherit system;
            config.allowUnfree = true;
            overlays = [ rust-overlay.overlays.default ];
          };
          rust = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
        in f { inherit pkgs rust; });
    in {
      packages = perSystem ({ pkgs, rust }:
        let
          rustPlatform = pkgs.makeRustPlatform {
            cargo = rust;
            rustc = rust;
          };

          dslSrc = pkgs.lib.fileset.toSource {
            root = ./.;
            fileset = pkgs.lib.fileset.unions [
              ./Cargo.toml
              ./Cargo.lock
              ./crates
            ];
          };
        in {
          terraform-provider-buh = pkgs.buildGoModule rec {
            pname = "terraform-provider-buh";
            version = "0.1.0";

            src = pkgs.lib.fileset.toSource {
              root = ./terraform-provider-buh;
              fileset = pkgs.lib.fileset.unions [
                ./terraform-provider-buh/go.mod
                ./terraform-provider-buh/go.sum
                ./terraform-provider-buh/main.go
                ./terraform-provider-buh/internal
              ];
            };

            vendorHash = "sha256-G24PzlrlPVKcO9y/6EkVZMkGm6p695lgf3R4owP8QC4=";
            subPackages = [ "." ];

            env.CGO_ENABLED = 0;

            ldflags = [
              "-s"
              "-w"
              "-X main.version=${version}"
            ];

            passthru = {
              providerAddress = "registry.terraform.io/run4w4y/buh";
              providerNamespace = "run4w4y";
              providerName = "buh";
            };

            meta = {
              description = "Terraform provider for the buh proxy control plane";
              mainProgram = "terraform-provider-buh";
            };
          };

          buh-dsl = rustPlatform.buildRustPackage {
            pname = "buh-dsl";
            version = "0.1.0";
            src = dslSrc;

            cargoLock.lockFile = ./Cargo.lock;
            cargoBuildFlags = [ "-p" "dsl-cli" "--bin" "buh-dsl" ];
            cargoTestFlags = [ "-p" "dsl-cli" "--bin" "buh-dsl" ];

            meta = {
              description = "Formatter, checker, and LSP server for buh routing rule DSL";
              mainProgram = "buh-dsl";
            };
          };
        });

      devShells = perSystem ({ pkgs, rust }: {
        default = pkgs.mkShell {
          packages = [
            rust
            pkgs.rust-analyzer
            pkgs.just
            pkgs.cargo-nextest
            pkgs.dioxus-cli
            pkgs.wasm-bindgen-cli
            pkgs.tailwindcss_4
            pkgs.bun
            pkgs.nodejs_24
            pkgs.binaryen
            pkgs.pkg-config
            pkgs.lld
            pkgs.go
            pkgs.oapi-codegen
            pkgs.terraform
          ] ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [ pkgs.binutils ];

          env.RUST_SRC_PATH = "${rust}/lib/rustlib/src/rust/library";
        };
      });
    };
}
