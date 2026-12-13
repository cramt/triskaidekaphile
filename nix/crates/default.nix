# This repo's own crate graph (308 crates in Cargo.lock: tonic, prost,
# tokio, ring, a build.rs that runs protoc), one derivation per crate from
# crate2nix's Cargo.nix (regenerate with ./update.sh after Cargo.lock
# changes), built by one of:
#
#   buildRustCrate   nixpkgs' buildRustCrate, as crate2nix uses it
#   pipeline-shim    the pipelined fork (nix/pipeline/rust), each library
#                    crate as an rmeta derivation and an out derivation
#   pipeline-native  the pipelined fork, one derivation per crate that
#                    publishes its rmeta mid-build: needs builder-rpc-v0 and
#                    `nix` (a Nix whose daemon takes input-addressed outputs)
#
# The result is the triskaidekaphile crate, with bin/triskaidekaphile.
# `salt` goes into every crate's derivation, so none of them is in a cache.
{
  pkgs,
  variant,
  salt ? null,
  nix ? null,
}:
let
  inherit (pkgs) lib;

  builders = {
    buildRustCrate = pkgs;
    pipeline-shim = pkgs.extend (
      final: _: {
        pipeline = import ../pipeline {
          pkgs = final;
          backend = "shim";
        };
      }
    );
    pipeline-native = pkgs.extend (
      final: _: {
        pipeline = import ../pipeline {
          pkgs = final;
          backend = "native";
          inherit nix;
        };
      }
    );
  };
  pkgs' =
    builders.${variant}
      or (throw "nix/crates: variant is one of ${lib.concatStringsSep ", " (builtins.attrNames builders)}, got ${builtins.toJSON variant}");

  builderOf = p: if variant == "buildRustCrate" then p.buildRustCrate else p.pipeline.buildRustCrate;

  crateOverrides =
    p:
    p.defaultCrateOverrides
    // {
      triskaidekaphile = _: {
        src = lib.fileset.toSource {
          root = ../..;
          fileset = lib.fileset.unions [
            ../../Cargo.toml
            ../../Cargo.lock
            ../../build.rs
            ../../src
            ../../proto
          ];
        };
        # build.rs compiles proto/ with protoc
        nativeBuildInputs = [ p.buildPackages.protobuf ];
      };
    };

  cargoNix = import ./Cargo.nix {
    pkgs = pkgs';
    # Overrides and the salt go in here rather than through Cargo.nix's
    # defaultCrateOverrides, which it applies with `.override` on what this
    # returns
    buildRustCrateForPkgs =
      p: crate:
      ((builderOf p).override { defaultCrateOverrides = crateOverrides p; }) (
        crate // lib.optionalAttrs (salt != null) { TRISKAIDEKAPHILE_SALT = salt; }
      );
  };
in
cargoNix.rootCrate.build
