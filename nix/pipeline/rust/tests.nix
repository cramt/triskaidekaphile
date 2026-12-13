# Flake checks for the pipelined buildRustCrate on a four-crate workspace
# (test/): `a` with a build script (OUT_DIR, a cfg, a rustc-env) and a
# generic function, the proc-macro `m`, `b` compiling against both, and the
# binary `c`. Built by the shim, and by the native backend with the fake
# daemon checking each publish (no daemon here offers builder-rpc-v0).
{ pkgs }:
let
  inherit (pkgs) lib;
  mkPipeline = args: import ../. ({ inherit pkgs; } // args);

  workspace =
    pipeline:
    let
      build = pipeline.buildRustCrate;
      crate =
        name: extra:
        build (
          {
            crateName = name;
            version = "0.1.0";
            edition = "2021";
            src = ./test/${name};
          }
          // extra
        );
    in
    rec {
      a = crate "a" { };
      m = crate "m" { procMacro = true; };
      b = crate "b" {
        dependencies = [
          a
          m
        ];
      };
      c = crate "c" {
        dependencies = [ b ];
        crateBin = [
          {
            name = "c";
            path = "src/main.rs";
          }
        ];
      };
    };

  shim = workspace (mkPipeline { backend = "shim"; });
  native = workspace (mkPipeline {
    backend = "native";
    publish = pkgs.callPackage ../fake-daemon.nix { };
    requireBuilderRpc = false;
  });

  # A daemon that refuses every publish: the crate's build must fail, not
  # finish as an ordinary build with nothing published early (rustc_json
  # calls the publish inside `if !`, where errexit is off)
  refused = workspace (mkPipeline {
    backend = "native";
    publish = pkgs.writeShellScriptBin "pipeline-publish" ''
      echo "error: refused by the test" >&2
      exit 1
    '';
    requireBuilderRpc = false;
  });
  refusedFails =
    let
      failure = pkgs.testers.testBuildFailure refused.a;
    in
    pkgs.runCommand "pipeline-rust-refused-publish-fails" { } ''
      grep -q 'refused by the test' ${failure}/testBuildFailure.log
      touch $out
    '';

  drvs = ws: lib.unique (lib.concatMap (n: map (o: ws.${n}.${o}.drvPath) (ws.${n}.outputs or [ "out" ])) [ "a" "m" "b" "c" ]);
  shimDrvs = lib.unique (
    lib.concatMap (n: [
      shim.${n}.drvPath
      (shim.${n}.rmeta or shim.${n}).drvPath
    ]) [ "a" "m" "b" "c" ]
  );

  check =
    name: ws:
    pkgs.runCommand "pipeline-rust-${name}" { } ''
      set -x
      [ "$(${ws.c}/bin/c)" = "42 hello from a's build script" ]
      # a library's metadata and its code are apart: the .rmeta (and the
      # build script's OUT_DIR) early, the .rlib late
      ls ${ws.a.rmeta}/lib/liba-*.rmeta ${ws.a.rmeta}/lib/a.out/gen.rs
      ! ls ${ws.a.rmeta}/lib/*.rlib
      ls ${ws.a.out}/lib/liba-*.rlib
      ! ls ${ws.a.out}/lib/*.rmeta
      # the proc-macro and the binary are one stage
      ls ${ws.m}/lib/libm-*.so
      touch $out
    '';
in
# a and b split in two, m and c not: six derivations in the shim
assert builtins.length shimDrvs == 6;
assert builtins.length (drvs native) == 4;
{
  pipeline-rust-shim = check "shim" shim;
  pipeline-rust-native = check "native" native;
  pipeline-rust-refused-publish-fails = refusedFails;
}
