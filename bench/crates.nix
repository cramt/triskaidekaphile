# This repo's own crate graph (308 crates in Cargo.lock, 204 built: tonic,
# prost, tokio, ring, a build.rs running protoc), rebuilt four ways, for
# pipelined derivations (docs/research/pipelined-derivations.md):
#
#   cargo            buildRustPackage: one derivation, cargo pipelining
#                    crates inside it
#   buildRustCrate   one derivation per crate, each dependent waiting for the
#                    whole of every dependency (crate2nix, nixpkgs'
#                    buildRustCrate)
#   pipeline-shim    one derivation per crate and one more per library for
#                    its metadata, so a dependent waits only for that (the
#                    frontend runs twice)
#   pipeline-native  one derivation per crate that submits its metadata
#                    mid-build (builder-rpc-v0, our daemon patch)
#
# One set file per variant (crates-*.nix), so each gets its own pool.sh run
# and results directory: `bench/pool.sh 3 bench/crates-shim.nix`.
#
# `salt` goes into every derivation the variant builds (each crate's, or the
# cargo build's), while the crates' sources and the toolchain come from the
# caches. nixpkgs is pinned by hash (the flake's, and bench/wide.nix's); this
# repo's own sources are the working tree's.
#
# Untimed shape (bench/drv-depth.py): derivations built and critical-path
# depth in stages, a stage being a whole build or a pipelined output.
{
  variant,
  salt ? "triskaidekaphile-crates-1",
  # pipeline-native only: the patched Nix whose `nix store submit-output`
  # takes input-addressed outputs, for the builders' closure. A store path
  # in TRISKAIDEKAPHILE_PIPELINE_NIX, or --arg nix.
  nix ?
    let
      p = builtins.getEnv "TRISKAIDEKAPHILE_PIPELINE_NIX";
    in
    if p == "" then null else builtins.storePath p,
}:
let
  nixpkgs = builtins.fetchTarball {
    url = "https://github.com/NixOS/nixpkgs/archive/c555305170f8bdcc9d420912c04cdf3d6d61d08c.tar.gz";
    sha256 = "sha256-P2MPChVGraSc3Lt8RCUpTwu07reSinLxqmVV/rzq2io=";
  };
  pkgs = import nixpkgs {
    system = "x86_64-linux";
    config = { };
    overlays = [ ];
  };
  inherit (pkgs) lib;

  # flake.nix's package, without its tests: the per-crate builds run none
  cargo = pkgs.rustPlatform.buildRustPackage {
    pname = "triskaidekaphile";
    version = "0.0.0";
    src = lib.fileset.toSource {
      root = ../.;
      fileset = lib.fileset.unions [
        ../Cargo.toml
        ../Cargo.lock
        ../build.rs
        ../src
        ../proto
      ];
    };
    cargoLock.lockFile = ../Cargo.lock;
    nativeBuildInputs = [
      pkgs.protobuf
      pkgs.pkg-config
    ];
    buildInputs = [ pkgs.zstd ];
    doCheck = false;
    TRISKAIDEKAPHILE_SALT = salt;
  };
in
if variant == "cargo" then
  cargo
else
  import ../nix/crates {
    inherit
      pkgs
      variant
      salt
      nix
      ;
  }
