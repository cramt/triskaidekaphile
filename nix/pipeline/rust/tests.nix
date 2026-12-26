# Flake checks for the pipelined buildRustCrate on a four-crate workspace
# (test/): `a` with a build script (OUT_DIR, a cfg, a rustc-env) and a
# generic function, the proc-macro `m`, `b` compiling against both, and the
# binary `c`. Built by the shim, and by the native backend with the fake
# daemon checking each publish (no daemon here offers builder-rpc-v0).
{ pkgs }:
let
  inherit (pkgs) lib;
  mkPipeline = args: import ../. ({ inherit pkgs; } // args);

  workspace = workspaceWith { };
  # leanable: what a caller that has listed each source passes, `lean = true`
  # on every crate without a build.rs (all but a and d; a lean crate with one
  # fails, as d did here before it was listed)
  workspaceWith =
    { leanable ? false }:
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
          // lib.optionalAttrs (leanable && !builtins.elem name [ "a" "d" ]) { lean = true; }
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
      # d (a library, a binary and a build script) built at once, and split
      # into its library unit and a bins unit that takes the library's
      # build-script results instead of running the script, which panics there
      dBin = [
        {
          name = "d";
          path = "src/main.rs";
        }
      ];
      dBoth = crate "d" { crateBin = dBin; };
      dLib = crate "d" { pipelined = false; };
      dBins = crate "d" {
        # another name, so another build directory: the library's build
        # output names paths under its own, which the bins unit rewrites
        src = builtins.path {
          path = ./test/d;
          name = "d-bins";
        };
        libFrom = dLib;
        dependencies = [ dLib ];
        crateBin = dBin;
        D_BUILD_SCRIPT_MUST_NOT_RUN = "1";
      };
    };

  shimPipeline = mkPipeline { backend = "shim"; };
  nativePipeline = mkPipeline {
    backend = "native";
    publish = pkgs.callPackage ../fake-daemon.nix { };
    requireBuilderRpc = false;
  };
  shim = workspace shimPipeline;
  native = workspace nativePipeline;
  shimLean = workspaceWith { leanable = true; } shimPipeline;
  nativeLean = workspaceWith { leanable = true; } nativePipeline;

  # a bins unit's libFrom must be among its dependencies, which give it the rlib
  libFromRefused =
    !(builtins.tryEval
      (shimPipeline.buildRustCrate {
        crateName = "d";
        version = "0.1.0";
        src = ./test/d;
        libFrom = shim.dLib;
        crateBin = shim.dBin;
      }).drvPath
    ).success;

  isLean = d: d.drvAttrs.builder == pkgs.stdenv.shell && !(d.drvAttrs ? stdenv);
  # a library built in one stage is lean too: it compiles and doesn't link
  oneStageWith =
    lean:
    shimPipeline.buildRustCrate {
      crateName = "b";
      version = "0.1.0";
      src = ./test/b;
      inherit lean;
      pipelined = false;
      dependencies = [ shimLean.a shimLean.m ];
    };
  oneStage = oneStageWith true;
  # an override with a stdenv hook keeps stdenv, lean or not
  hooked = shimPipeline.buildRustCrate {
    crateName = "b";
    version = "0.1.0";
    src = ./test/b;
    lean = true;
    postPatch = "true";
    dependencies = [ shimLean.a shimLean.m ];
  };

  # Without stdenv, b's library is the same bytes: nothing stdenv sets up
  # reaches rustc
  sameAsStdenv =
    name: ws:
    pkgs.runCommand "pipeline-rust-lean-same-${name}" { } ''
      set -x
      cmp ${shim.b.rmeta}/lib/libb-*.rmeta ${ws.b.rmeta}/lib/libb-*.rmeta
      cmp ${shim.b.out}/lib/libb-*.rlib ${ws.b.out}/lib/libb-*.rlib
      cmp ${oneStageWith false}/lib/libb-*.rlib ${oneStage}/lib/libb-*.rlib
      touch $out
    '';

  # A daemon that refuses every publish: publishing early is only an
  # optimisation, so the workspace still builds, every output registered at
  # the end
  refused = workspace (mkPipeline {
    backend = "native";
    publish = pkgs.writeShellScriptBin "pipeline-publish" ''
      echo "error: refused by the test" >&2
      exit 1
    '';
    requireBuilderRpc = false;
  });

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
      # split or not, d's binary sees the same build-script results
      [ "$(${ws.dBoth}/bin/d)" = "from rustc-env from rustc-env cfg from OUT_DIR" ]
      [ "$(${ws.dBins}/bin/d)" = "from rustc-env from rustc-env cfg from OUT_DIR" ]
      grep -q 'rustc-link-search=native=/build/d-bins/target/build/d.out$' ${ws.dBins}/lib/d.opt
      touch $out
    '';
in
# a and b split in two, m and c not: six derivations in the shim
assert builtins.length shimDrvs == 6;
assert builtins.length (drvs native) == 4;
assert libFromRefused;
# b's two stages are lean; a (a build script), m (a proc-macro), c
# (binaries) and the hooked override are not
assert isLean shimLean.b.rmeta && isLean shimLean.b.out && isLean nativeLean.b && isLean oneStage;
assert !(isLean shimLean.a.rmeta || isLean shimLean.m || isLean shimLean.c || isLean hooked);
{
  pipeline-rust-shim = check "shim" shim;
  pipeline-rust-native = check "native" native;
  pipeline-rust-refused-publish-builds = check "refused" refused;
  pipeline-rust-shim-lean = check "shim-lean" shimLean;
  pipeline-rust-native-lean = check "native-lean" nativeLean;
  pipeline-rust-shim-lean-same = sameAsStdenv "shim" shimLean;
  pipeline-rust-native-lean-same = sameAsStdenv "native" nativeLean;
}
