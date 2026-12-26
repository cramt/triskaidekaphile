# Pipelined derivations in the Nix language: a package declares its stages
# once, and one backend, chosen for the whole package set, builds them
# (docs/research/pipelined-derivations.md, "The API" and "The contract").
#
#   native  one input-addressed derivation with an output per stage, which
#           submits each output (`nix store submit-output`) as its stage
#           ends. It needs builder-rpc-v0 and our input-addressed extension
#           of it, so no stock daemon takes it.
#   shim    one derivation per stage, each taking the last one's carry. Early
#           on any Nix, at the cost of copying the carry, or, with none,
#           redoing what earlier stages did.
#
# The backend is an argument, never detected: evaluation can't see the daemon
# that will build, and the two give different .drv hashes, so detecting it
# would make one expression evaluate differently per machine and miss caches
# between them.
{
  pkgs,
  backend,
  # native only: a Nix whose daemon takes input-addressed outputs through
  # submit-output (our patched Determinate), for the builder's closure
  nix ? null,
  publish ?
    if nix == null then
      throw "pipeline: the native backend needs `nix`, one whose daemon takes input-addressed outputs through `nix store submit-output`"
    else
      pkgs.callPackage ./publish.nix { inherit nix; },
  # Tests only: build the native backend without builder-rpc-v0, with a
  # `publish` that checks what the daemon would (tests.nix), since no stock
  # daemon offers the feature.
  requireBuilderRpc ? true,
}:
let
  inherit (pkgs) lib stdenv;

  backends = [
    "native"
    "shim"
  ];

  # An output name is also a shell variable in the builder and an attribute
  # of the result, so it must be both, and not one the derivation already
  # has. `meta` is the one that bites: stdenv's `meta` attribute shadows an
  # output of that name, so `foo.meta` would never be the output.
  reservedOutputs = [
    "all"
    "args"
    "builder"
    "carry"
    "drvAttrs"
    "drvPath"
    "meta"
    "name"
    "outPath"
    "outputName"
    "outputs"
    "override"
    "overrideAttrs"
    "overrideDerivation"
    "passthru"
    "pname"
    "src"
    "system"
    "type"
    "version"
  ];

  # The phases the stages replace, and what fixupPhase would do after its
  # per-output hooks (propagation, setup hooks) that this doesn't. Taken, they
  # would be silently ignored or run on outputs already published.
  forbiddenArgs = [
    "name"
    "outputs"
    "phases"
    "buildCommand"
    "buildPhase"
    "installPhase"
    "fixupPhase"
    "dontBuild"
    "dontInstall"
    "dontFixup"
    "propagatedBuildInputs"
    "propagatedNativeBuildInputs"
    "setupHook"
    "__structuredAttrs"
    # input-addressed only: that is what the daemon extension registers in
    # place
    "__contentAddressed"
    "__impure"
    "outputHash"
    "outputHashAlgo"
    "outputHashMode"
  ];

  fail = msg: throw "pipeline.mkDerivation: ${msg}";

  # What a lean derivation takes besides the stage declarations. The rest must
  # be environment (UPPER_CASE): a phase, hook or input list meant for stdenv
  # would be silently ignored without it.
  leanArgs = [
    "pname"
    "version"
    "src"
    "configurePhase"
    "meta"
    "passthru"
    "lean"
  ];
  notLeanArg = a: !(builtins.elem a leanArgs) && builtins.match "[A-Z][A-Z0-9_]*" a == null;

  validate =
    args:
    let
      stages = args.stages or (fail "`stages` is required");
      names = map (s: s.output) stages;
      carry = args.carry or [ ];
      lean = args.lean or null;
      badLean = builtins.filter notLeanArg (
        builtins.attrNames (
          removeAttrs args [
            "stages"
            "carry"
            "onePass"
          ]
        )
      );
      badArgs = builtins.filter (a: args ? ${a}) forbiddenArgs;
      badStage = lib.findFirst (
        s: !(builtins.isAttrs s) || builtins.attrNames s != [ "build" "output" ]
      ) null stages;
      badName = lib.findFirst (
        n: builtins.match "[a-z][a-zA-Z0-9_]*" n == null || builtins.elem n reservedOutputs || args ? ${n}
      ) null names;
      badCarry = lib.findFirst (
        p: p == "" || lib.hasPrefix "/" p || builtins.elem ".." (lib.splitString "/" p)
      ) null carry;
    in
    if !(builtins.isList stages) || stages == [ ] then
      fail "`stages` must be a non-empty list"
    else if badStage != null then
      fail "each stage is exactly { output; build; }, got ${builtins.toJSON (builtins.attrNames badStage)}"
    else if !(args ? pname && args ? version) then
      fail "give `pname` and `version` (not `name`): the shim names each stage after them"
    else if badArgs != [ ] then
      fail "${lib.concatStringsSep ", " badArgs} can't be set: the stages are the build"
    else if badName != null then
      fail "output `${badName}` must be a lowercase identifier, not reserved (${lib.concatStringsSep " " reservedOutputs}) and not an argument's name"
    else if lib.unique names != names then
      fail "outputs must be distinct, got ${lib.concatStringsSep " " names}"
    else if lib.last names != "out" || builtins.elem "out" (lib.init names) then
      # stdenv needs an `out`, and it is the derivation's default output, so
      # `${foo}` is the whole result in both backends
      fail "the last stage, and only it, must be `out`, got ${lib.concatStringsSep " " names}"
    else if !(builtins.isList carry) || badCarry != null then
      fail "carry is a list of relative paths inside the build directory, got ${builtins.toJSON badCarry}"
    else if (args.onePass or null) != null && !(builtins.isString args.onePass) then
      fail "onePass is a script or null"
    else if lean != null && !(builtins.isAttrs lean && builtins.attrNames lean == [ "path" ]) then
      fail "lean is { path = [ packages ]; } or null"
    else if lean != null && !(args ? src) then
      fail "a lean derivation needs `src`: its builder always unpacks"
    else if lean != null && badLean != [ ] then
      fail "${lib.concatStringsSep ", " badLean} would be ignored by a lean derivation, which has no stdenv; it takes ${lib.concatStringsSep ", " leanArgs} and UPPER_CASE environment"
    else
      {
        inherit stages names carry;
        onePass = args.onePass or null;
        mk = if lean == null then stdenv.mkDerivation else leanDerivation lean.path;
        rest = removeAttrs args [
          "stages"
          "carry"
          "onePass"
          "lean"
        ];
      };

  # stdenv.mkDerivation's stand-in for `lean`: a plain derivation whose
  # builder is lean-builder.sh, with PATH from `path` alone. It takes the
  # attributes the backends hand stdenv.mkDerivation; the stdenv-only ones
  # among them are what lean-builder.sh does anyway (no install or fixup).
  leanDerivation =
    path: attrs:
    let
      drv = derivation (
        removeAttrs attrs [
          "nativeBuildInputs"
          "dontInstall"
          "dontFixup"
          "meta"
          "passthru"
        ]
        // {
          name = "${attrs.pname}-${attrs.version}";
          inherit (stdenv.buildPlatform) system;
          builder = stdenv.shell;
          args = [
            "-e"
            ./lean-builder.sh
          ];
          # the native backend's pipeline-publish comes as a native input
          PATH = lib.makeBinPath (path ++ attrs.nativeBuildInputs or [ ]);
        }
      );
    in
    drv
    // (attrs.passthru or { })
    // {
      meta = attrs.meta or { };
    };

  # Shell for both backends. pipelinePublish OUTPUT: stdenv's per-output
  # fixups (strip, patchelf, patchShebangs) on OUTPUT, which can't run at the
  # end as usual once a patched daemon has taken it, then the publish itself.
  # Once per output and only a declared one, as the daemon will insist.
  runtime =
    { names, publishCmd }:
    ''
      declare -A pipelinePublished=()
      pipelineOutputs=(${lib.escapeShellArgs names})
      pipelinePublish() {
        local output=$1 o known=
        for o in "''${pipelineOutputs[@]}"; do [ "$o" = "$output" ] && known=1; done
        if [ -z "$known" ]; then
          echo "pipelinePublish: '$output' is not one of this build's outputs (''${pipelineOutputs[*]})" >&2
          return 1
        fi
        if [ -n "''${pipelinePublished[$output]:-}" ]; then
          echo "pipelinePublish: '$output' was published already" >&2
          return 1
        fi
        if [ ! -e "''${!output}" ]; then
          echo "pipelinePublish: the stage for '$output' wrote nothing to ''${!output}" >&2
          return 1
        fi
        chmod -R u+w,u-s,g-s "''${!output}"
        prefix="''${!output}" runHook fixupOutput
        # Publishing early is only an optimisation: a daemon that refuses it
        # (or a client missing a feature) leaves the output where it is, and
        # it is registered when the build ends, as any output is. Fixups
        # have run, so it counts as handled either way.
        if ! ${publishCmd}; then
          echo "pipelinePublish: '$output' not published early; it is registered when the build ends" >&2
        fi
        pipelinePublished[$output]=1
      }
    '';

  native =
    {
      stages,
      names,
      onePass,
      mk,
      rest,
      ...
    }:
    let
      single = builtins.length stages == 1;
      # The last output is registered when the builder exits a moment later;
      # publishing it would only let a stray end-of-build hook trip over it.
      finish = ''
        for o in "''${pipelineOutputs[@]}"; do
          [ -n "''${pipelinePublished[$o]:-}" ] && continue
          if [ "$o" = out ]; then
            chmod -R u+w,u-s,g-s "$out"
            prefix="$out" runHook fixupOutput
          else
            pipelinePublish "$o"
          fi
        done
      '';
      stagesInOrder = lib.concatMapStringsSep "\n" (
        s:
        ''
          # stage ${s.output}
          ${s.build}
        ''
        + lib.optionalString (s.output != "out") ''
          pipelinePublish ${s.output}
        ''
      ) stages;
    in
    mk (
      rest
      // {
        # out first: it is the default output, the whole result
        outputs = [ "out" ] ++ lib.init names;
        nativeBuildInputs = (rest.nativeBuildInputs or [ ]) ++ lib.optional (!single) publish;
        # what gives the builder the daemon socket; one stage publishes
        # nothing and builds anywhere
        requiredSystemFeatures =
          (rest.requiredSystemFeatures or [ ])
          ++ lib.optional (!single && requireBuilderRpc) "builder-rpc-v0";
        buildPhase = ''
          runHook preBuild
          ${runtime {
            inherit names;
            publishCmd = if single then ":" else ''pipeline-publish "$output"'';
          }}
          ${if onePass != null then onePass else stagesInOrder}
          ${finish}
          runHook postBuild
        '';
        dontInstall = true;
        dontFixup = true;
      }
    );

  shim =
    {
      stages,
      names,
      carry,
      mk,
      rest,
      ...
    }:
    let
      n = builtins.length stages;
      stageDrv =
        i:
        let
          s = builtins.elemAt stages i;
          last = i == n - 1;
          earlier = lib.take i built;
          hasCarryOut = !last && carry != [ ];
          hasCarryIn = i > 0 && carry != [ ];
        in
        mk (
          rest
          // {
            # its own pname, so history keyed on pname (src/store/path.rs)
            # tells the stages apart
            pname = if last then rest.pname else "${rest.pname}-${s.output}";
            outputs = [ "out" ] ++ lib.optional hasCarryOut "carry";
            buildPhase = ''
              runHook preBuild
              ${runtime {
                names = [ s.output ];
                publishCmd = ":";
              }}
              ${lib.optionalString hasCarryIn ''
                # path by path: copying the carry's root would put the store's
                # read-only mode on the build directory itself
                (cd "$pipelineCarryIn" && cp -a --no-preserve=ownership --parents -t "$OLDPWD" -- ${lib.escapeShellArgs carry})
                chmod -R u+w ${lib.escapeShellArgs (lib.unique (map (p: lib.head (lib.splitString "/" p)) carry))}
              ''}
              # stage ${s.output}
              ${s.build}
              pipelinePublish ${s.output}
              ${lib.optionalString hasCarryOut ''
                mkdir -p "$carry"
                for p in ${lib.escapeShellArgs carry}; do
                  if [ ! -e "$p" ]; then
                    echo "pipeline: stage ${s.output} left no $p, which the carry names" >&2
                    exit 1
                  fi
                  cp -a --parents "$p" "$carry/"
                done
              ''}
              runHook postBuild
            '';
            dontInstall = true;
            dontFixup = true;
          }
          # Each stage writes to $<its output> as in the native build. Earlier
          # stages' names are their store paths, to refer to (a stage must
          # not read them: in the native build they are gone once published).
          // lib.optionalAttrs (s.output != "out") { ${s.output} = placeholder "out"; }
          // lib.listToAttrs (
            lib.zipListsWith (name: drv: lib.nameValuePair name "${drv}") (lib.take i names) earlier
          )
          // lib.optionalAttrs hasCarryIn { pipelineCarryIn = (lib.last earlier).carry; }
        );
      built = lib.genList stageDrv n;
    in
    lib.last built // lib.listToAttrs (lib.zipListsWith lib.nameValuePair (lib.init names) built);
in
if !(builtins.elem backend backends) then
  throw "pipeline: backend is one of ${lib.concatStringsSep ", " backends}, got ${builtins.toJSON backend}"
else
  rec {
    inherit backend publish;

    # pipeline.mkDerivation { pname; version; stages; carry ? []; onePass ? null; ... }
    #
    # stages: [ { output; build; } ... ], the last `out`. Each build is shell
    #   run in the build phase, after unpack, patch and configure, which every
    #   shim stage runs again; it writes $<output> and nothing later. A stage
    #   may refer to an earlier stage's output path but not read it.
    # carry: paths, relative to the directory the build phase starts in, that
    #   one stage leaves for the next. Native: there already. Shim: copied
    #   through the store.
    # onePass: native only. One script for every stage that calls
    #   `pipelinePublish OUTPUT` as each output is done; the rest are
    #   published when it returns. The shim runs the stages.
    # lean: { path = [ packages ]; } builds without stdenv (lean-builder.sh):
    #   unpack `src` as stdenv would, `configurePhase`, the stages, with only
    #   `path` on PATH and no hooks or fixups. For a build that needs nothing
    #   stdenv sets up; its other arguments can only be UPPER_CASE environment.
    #
    # The result has an attribute per output in both backends, so dependents
    # write `foo.rmeta` or `foo.out` and never know which built it.
    mkDerivation =
      args:
      let
        v = validate args;
      in
      if backend == "native" then native v else shim v;

    # nixpkgs' buildRustCrate, with a library's metadata as an early output
    buildRustCrate = pkgs.callPackage ./rust { pipeline = { inherit backend mkDerivation; }; };
  }
