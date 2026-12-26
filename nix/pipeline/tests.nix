# Flake checks for nix/pipeline: a toy three-stage derivation in both
# backends, pipeline-publish's command line, and the declarations
# mkDerivation refuses.
#
# No daemon here offers builder-rpc-v0, so the native backend is built
# without it, with a `publish` that refuses what the contract says the daemon
# refuses (undeclared, twice, unwritten, a reference to a sibling output not
# yet submitted) and makes a submitted output read-only, so a stage that
# writes to it afterwards fails as it would when the daemon has taken it.
{ pkgs }:
let
  inherit (pkgs) lib;
  mkPipeline = args: import ./. ({ inherit pkgs; } // args);

  fakeDaemon = pkgs.callPackage ./fake-daemon.nix { };

  native = mkPipeline {
    backend = "native";
    publish = fakeDaemon;
    requireBuilderRpc = false;
  };
  shim = mkPipeline { backend = "shim"; };

  stages = [
    {
      output = "first";
      build = ''
        mkdir -p work "$first"
        echo one >work/state
        echo first >"$first/value"
      '';
    }
    {
      output = "second";
      build = ''
        echo two >>work/state
        mkdir "$second"
        echo "$first" >"$second/first-path"
      '';
    }
    {
      output = "out";
      build = ''
        echo three >>work/state
        mkdir "$out"
        cp work/state "$out/state"
        echo "$second" >"$out/second-path"
        if [ -e "$NIX_BUILD_TOP/.pipeline-submitted" ]; then
          cp "$NIX_BUILD_TOP/.pipeline-submitted" "$out/submitted"
        fi
      '';
    }
  ];

  toy =
    p: extra:
    p.mkDerivation (
      {
        pname = "pipeline-toy";
        version = "1";
        dontUnpack = true;
        inherit stages;
        carry = [ "work" ];
      }
      // extra
    );

  # the same outputs from one script that publishes `first` itself and
  # leaves `second` to be published when it returns
  onePass = toy native {
    onePass = ''
      mkdir -p "$first"
      echo first >"$first/value"
      pipelinePublish first
      mkdir "$second"
      echo "$first" >"$second/first-path"
      mkdir "$out"
      printf 'one\ntwo\nthree\n' >"$out/state"
      echo "$second" >"$out/second-path"
      cp "$NIX_BUILD_TOP/.pipeline-submitted" "$out/submitted"
    '';
  };

  checkToy =
    name: t:
    { submitted ? null }:
    pkgs.runCommand "pipeline-toy-check-${name}"
      {
        exportReferencesGraph = [
          "second-closure"
          t.second
        ];
      }
      ''
        set -x
        [ "$(cat ${t.out}/state)" = "$(printf 'one\ntwo\nthree')" ]
        [ "$(cat ${t.first}/value)" = first ]
        [ "$(cat ${t.second}/first-path)" = ${t.first} ]
        [ "$(cat ${t}/second-path)" = ${t.second} ]
        # the store scanned second's reference to first
        grep -qx ${t.first} second-closure
        ${lib.optionalString (submitted != null) ''
          [ "$(cat ${t}/submitted)" = "$(printf '${submitted}')" ]
        ''}
        touch $out
      '';

  nativeToy = toy native { };
  shimToy = toy shim { };

  # the same stages without stdenv: the source is unpacked as stdenv would
  # (to its name without the hash, writable), and nothing else is on PATH
  leanSrc = pkgs.writeTextDir "lean-src/greeting" "hi";
  leanToy =
    p:
    p.mkDerivation {
      pname = "pipeline-toy";
      version = "1";
      src = "${leanSrc}/lean-src";
      lean.path = [ pkgs.coreutils ];
      inherit stages;
      carry = [ "work" ];
      configurePhase = ''
        [ "$(basename "$PWD")" = lean-src ] && [ "$(cat greeting)" = hi ] && [ -w greeting ]
      '';
    };
  nativeLeanToy = leanToy native;
  shimLeanToy = leanToy shim;

  drvCount = t: builtins.length (lib.unique (map (o: t.${o}.drvPath) [ "first" "second" "out" ]));

  # the real native derivation asks for the feature that gives it the daemon
  # socket (it can't be built here)
  realNative =
    (mkPipeline {
      backend = "native";
      inherit (pkgs) nix;
    }).mkDerivation
      {
        pname = "x";
        version = "1";
        inherit stages;
      };

  # Declarations mkDerivation must refuse at evaluation, each with the stage
  # list changed in one way.
  refused =
    let
      s = output: {
        inherit output;
        build = "true";
      };
      base = {
        pname = "x";
        version = "1";
        stages = [
          (s "rmeta")
          (s "out")
        ];
      };
      cases = {
        meta-output = base // {
          stages = [
            (s "meta")
            (s "out")
          ];
        };
        out-not-last = base // {
          stages = [
            (s "out")
            (s "rmeta")
          ];
        };
        duplicate = base // {
          stages = [
            (s "rmeta")
            (s "rmeta")
            (s "out")
          ];
        };
        no-stages = base // {
          stages = [ ];
        };
        stage-extra-attr = base // {
          stages = [
            ((s "rmeta") // { inputs = [ ]; })
            (s "out")
          ];
        };
        name-not-pname = removeAttrs base [ "pname" ] // {
          name = "x-1";
        };
        output-shadows-arg = base // {
          rmeta = "x";
        };
        own-build-phase = base // {
          buildPhase = "true";
        };
        content-addressed = base // {
          __contentAddressed = true;
        };
        carry-escapes = base // {
          carry = [ "../x" ];
        };
        # a lean build has no stdenv to take inputs or hooks, and always unpacks
        lean-with-inputs = base // {
          src = ./.;
          lean.path = [ ];
          buildInputs = [ pkgs.hello ];
        };
        lean-with-hook = base // {
          src = ./.;
          lean.path = [ ];
          postUnpack = "true";
        };
        lean-without-src = base // {
          lean.path = [ ];
        };
        lean-not-a-path = base // {
          src = ./.;
          lean = [ ];
        };
      };
      accepted = lib.filterAttrs (
        _: args:
        (builtins.tryEval (builtins.deepSeq (shim.mkDerivation args).drvPath true)).success
      ) cases;
      backendsRefused =
        !(builtins.tryEval (mkPipeline { backend = "nativ"; }).backend).success
        && !(builtins.tryEval ((mkPipeline { backend = "native"; }).mkDerivation base).drvPath).success;
    in
    if accepted != { } then
      throw "pipeline.mkDerivation accepted: ${lib.concatStringsSep ", " (builtins.attrNames accepted)}"
    else if !backendsRefused then
      throw "pipeline accepted an unknown backend, or native without `nix`"
    else
      pkgs.runCommand "pipeline-refusals" { } "touch $out";

  # pipeline-publish runs submit-output on the output's own path, and refuses
  # what isn't an output before asking nix anything
  publishCommand =
    let
      fakeNix = pkgs.writeShellScriptBin "nix" ''
        echo "$@" >>"$NIX_LOG"
        [ -z "''${NIX_FAIL:-}" ] || { echo "error: refused" >&2; exit 1; }
      '';
      publish = pkgs.callPackage ./publish.nix { nix = fakeNix; };
    in
    pkgs.runCommand "pipeline-publish-check" { nativeBuildInputs = [ publish ]; } ''
      export NIX_LOG=$PWD/log
      rmeta=/nix/store/00000000000000000000000000000000-foo-rmeta pipeline-publish rmeta
      [ "$(cat log)" = "--extra-experimental-features nix-command dynamic-derivations store submit-output /nix/store/00000000000000000000000000000000-foo-rmeta rmeta" ]
      st=0; pipeline-publish nosuch 2>err || st=$?; [ $st = 2 ]; grep -q 'no output' err
      st=0; pipeline-publish 'a b' 2>err || st=$?; [ $st = 2 ]
      st=0; pipeline-publish 2>err || st=$?; [ $st = 2 ]
      st=0; rmeta=/x NIX_FAIL=1 pipeline-publish rmeta 2>err || st=$?; [ $st = 1 ]; grep -q refused err
      [ "$(wc -l <log)" = 2 ]
      touch $out
    '';

  # The fake's refusals, which the native toys' passing rests on. (Not by
  # building a toy whose first output refers to `out`: testBuildFailure
  # keeps the failed build's outputs and logs the first path into `out`, a
  # reference cycle the store rejects.)
  fakeRefuses = pkgs.runCommand "pipeline-fake-daemon-refuses" { nativeBuildInputs = [ fakeDaemon ]; } ''
    result=$out
    (
      export NIX_BUILD_TOP=$PWD outputs="out first second"
      export out=$PWD/00000000000000000000000000000000-x
      export first=$PWD/11111111111111111111111111111111-x-first
      export second=$PWD/22222222222222222222222222222222-x-second
      no() { if "$@" 2>err; then echo "accepted: $*"; exit 1; fi; cat err; }
      no pipeline-publish nosuch
      no pipeline-publish first
      mkdir "$first"; echo "$out" >"$first/ahead"
      no pipeline-publish first
      echo "$first" >"$first/self"; rm "$first/ahead"
      pipeline-publish first
      no pipeline-publish first
      if echo x >"$first/late" 2>/dev/null; then echo "a published output stayed writable"; exit 1; fi
      mkdir "$second"; echo "$first" >"$second/back"
      pipeline-publish second
      [ "$(cat .pipeline-submitted)" = "$(printf 'first\nsecond')" ]
    )
    touch "$result"
  '';
in
assert drvCount nativeToy == 1;
assert drvCount shimToy == 3;
assert drvCount nativeLeanToy == 1;
assert drvCount shimLeanToy == 3;
assert realNative.requiredSystemFeatures == [ "builder-rpc-v0" ];
assert realNative.outputs == [ "out" "first" "second" ];
{
  pipeline-toy-native = checkToy "native" nativeToy { submitted = "first\\nsecond"; };
  # the script copies the log before it returns, so only its own publish
  pipeline-toy-native-one-pass = checkToy "native-one-pass" onePass { submitted = "first"; };
  pipeline-toy-shim = checkToy "shim" shimToy { };
  pipeline-toy-native-lean = checkToy "native-lean" nativeLeanToy { submitted = "first\\nsecond"; };
  pipeline-toy-shim-lean = checkToy "shim-lean" shimLeanToy { };
  pipeline-refusals = refused;
  pipeline-publish = publishCommand;
  pipeline-fake-daemon = fakeRefuses;
}
