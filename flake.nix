{
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAll = f: nixpkgs.lib.genAttrs systems (s: f nixpkgs.legacyPackages.${s});
    in
    {
      nixosModules.default = import ./nix/module.nix self;

      overlays.default = final: _prev: {
        triskaidekaphile = self.packages.${final.stdenv.hostPlatform.system}.default;
      };

      # Pipelined derivations (nix/pipeline, docs/research/pipelined-derivations.md):
      # `pipeline.mkDerivation` and a pipelined `pipeline.buildRustCrate`, with
      # the backend chosen once for the package set. The native backend needs
      # `nix`, one whose daemon takes input-addressed outputs through
      # `nix store submit-output`; the shim builds on any Nix.
      lib.pipeline = args: import ./nix/pipeline args;
      lib.pipelineOverlay =
        {
          backend,
          nix ? null,
        }:
        final: _prev: {
          pipeline = import ./nix/pipeline {
            pkgs = final;
            inherit backend nix;
          };
        };
      overlays.pipeline-shim = self.lib.pipelineOverlay { backend = "shim"; };

      checks = forAll (
        pkgs: import ./nix/pipeline/tests.nix { inherit pkgs; } // import ./nix/pipeline/rust/tests.nix { inherit pkgs; }
      );

      packages = forAll (pkgs: {
        default = pkgs.rustPlatform.buildRustPackage {
          pname = "triskaidekaphile";
          version = "0.0.0";
          src = self;
          cargoLock.lockFile = ./Cargo.lock;
          # build.rs generates the grpc client from proto/ with protoc; the
          # grpc framing's zstd-sys links the system libzstd, found with
          # pkg-config (the Nix build environment asks it to)
          nativeBuildInputs = [ pkgs.protobuf pkgs.pkg-config ];
          buildInputs = [ pkgs.zstd ];
          # the tests that speak to a daemon skip themselves without one, and
          # the sandbox has none
          doCheck = true;
          meta = {
            description = "A Nix build scheduler: places each derivation on the machine that will finish it first";
            homepage = "https://github.com/solemn-simulacrum/triskaidekaphile";
            mainProgram = "triskaidekaphile";
            platforms = pkgs.lib.platforms.linux;
          };
        };
        # this crate graph one derivation per crate (nix/crates), plain and
        # pipelined by the shim; the native one needs a patched Nix
        # (bench/crates.nix takes it)
        crates-buildRustCrate = import ./nix/crates {
          inherit pkgs;
          variant = "buildRustCrate";
        };
        crates-pipeline-shim = import ./nix/crates {
          inherit pkgs;
          variant = "pipeline-shim";
        };
      });

      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            cargo
            rustc
            clippy
            rustfmt
            hyperfine
            jq
            bc
            protobuf
          ];
          # no nix here: the bench compares against the system's Nix, and
          # triskaidekaphile spawns whichever nix-daemon is on PATH
          RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
        };
      });
    };
}
