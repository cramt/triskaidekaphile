# buildRustCrate, pipelined: a fork of nixpkgs' buildRustCrate
# (pkgs/build-support/rust/build-rust-crate at nixpkgs c5553051) on
# pipeline.mkDerivation, called the same way, so crate2nix's generated
# Cargo.nix takes it as `buildRustCrateForPkgs`.
#
# A plain library crate has two outputs: `rmeta`, its .rmeta and what its
# build script leaves for dependents (DEP_* variables, link flags, OUT_DIR),
# and `out`, its .rlib. A library compiling against it needs only `rmeta`,
# which rustc writes before codegen; whatever links (binaries, proc-macros,
# build scripts) needs `out`. That is cargo's pipelining, with each half a
# store path. The output is `rmeta`, not the research doc's `meta`: stdenv's
# `meta` attribute shadows an output of that name.
#
# A proc-macro, or a crate with binaries or a non-rlib crate type, links, so
# it is one stage: it needs its dependencies' `out` anyway, and nothing gains
# from its metadata early (this repo's own crate is one).
#
# Left out from upstream, none of it used by this repo's graph: tests
# (buildTests), clippy, `[lints]` tables, plugins, stdlib crates, workspace
# member search, Darwin.
{
  lib,
  stdenv,
  pipeline,
  rustc,
  jq,
  buildPackages,
  defaultCrateOverrides,
  pkgsBuildBuild,
  # upstream's default: one unit, the fastest code
  defaultCodegenUnits ? 1,
}:
crate_:
let
  crate = crate_ // (defaultCrateOverrides.${crate_.crateName} or (_: { })) crate_;
  fail = msg: throw "pipelined buildRustCrate (${crate_.crateName}): ${msg}";

  normalize = lib.replaceStrings [ "-" ] [ "_" ];
  inherit (crate) crateName version;
  libName = crate.libName or crateName;
  extern = normalize libName;
  release = crate.release or true;
  procMacro = crate.procMacro or false;
  crateType = if procMacro then [ "proc-macro" ] else crate.type or [ "lib" ];
  # crate2nix's list holds the features enabled; drop the ones naming a
  # dependency's feature or an optional dependency, as upstream does
  crateFeatures = builtins.filter (f: !(lib.hasInfix "/" f || lib.hasPrefix "dep:" f)) (
    crate.features or [ ]
  );
  # crate2nix's old placeholder for "no binaries" (upstream's comment)
  crateBin = builtins.filter (b: !(b ? name && b.name == ",")) (crate.crateBin or [ ]);
  bins = builtins.filter (b: lib.all (f: builtins.elem f crateFeatures) (b.requiredFeatures or [ ])) crateBin;

  libOnly = !procMacro && bins == [ ] && lib.all (t: t == "lib" || t == "rlib") crateType;
  kind =
    if procMacro then
      "procMacro"
    # `pipelined = false`: nothing compiles against this library's metadata
    # (everything that uses it links: binaries, proc-macros, build scripts),
    # so an rmeta stage would only delay the rlib, by a second analysis on
    # the shim. It's one stage then, but still compiles against its own
    # dependencies' metadata (see `view`).
    else if (crate.pipelined or true) && libOnly then
      "pipelined"
    else
      "linked";

  # Built without stdenv (pipeline.mkDerivation's `lean`) when nothing here
  # needs it. A library with no build script never runs the C compiler or a
  # linker (rustc writes the .rmeta and .rlib itself), so it needs no cc
  # wrapper, setup hooks or native inputs, and stdenv's setup would be most
  # of a small crate's derivation (about 0.3 s and 14k bash statements, where
  # rustc takes 0.06 s). Only the caller can know there's no build.rs
  # (upstream looks for one when building), so it says so: `lean = true`.
  # Overrides that bring inputs or stdenv hooks (anything not UPPER_CASE
  # environment) keep stdenv.
  extraAttrs = removeAttrs crate processedAttrs;
  lean =
    (crate.lean or false)
    && libOnly
    && !(crate ? build)
    && (crate.nativeBuildInputs or [ ]) == [ ]
    && (crate.buildInputs or [ ]) == [ ]
    && lib.all (a: builtins.match "[A-Z][A-Z0-9_]*" a != null) (builtins.attrNames extraAttrs);

  # `libFrom = <the crate's library unit>`: this is the crate's bins unit.
  # It compiles no library and runs no build script; the library unit's
  # build-script results (lib.sh's use_lib_build) and its rlib (it is in
  # `dependencies` too) are what the binaries build against, as in a build of
  # both at once. So the library leaves the end of the build: dependents of
  # its metadata, and the binaries' link, are all that wait for it.
  libFrom = crate.libFrom or null;

  info = d: d.rustCrate or (fail "dependency ${d.name or "?"} wasn't built by the pipelined buildRustCrate");
  dependencies = crate.dependencies or [ ];
  buildDependencies = crate.buildDependencies or [ ];
  completeDeps = lib.unique (dependencies ++ lib.concatMap (d: (info d).completeDeps) dependencies);
  completeBuildDeps = lib.unique (
    buildDependencies
    ++ lib.concatMap (d: (info d).completeBuildDeps ++ (info d).completeDeps) buildDependencies
  );
  completePropagatedBuildInputs = lib.unique (
    (crate.propagatedBuildInputs or [ ])
    ++ lib.concatMap (d: (info d).completePropagatedBuildInputs) dependencies
  );

  mkRustcFeatureArgs = lib.concatMapStringsSep " " (f: ''--cfg feature=\"${f}\"'');

  # upstream's symbol-hash seed, so -C metadata is what upstream would pick,
  # plus the compile options when a crate sets them. Two builds of one crate
  # with the same features but different options (cargo builds a proc-macro's
  # dependencies at opt-level 0 and the same crate for the target at 3) must
  # not share a file name: one would shadow the other in target/deps, and
  # rustc rejects the wrong one on its hash. Cargo hashes the profile in too.
  metadata = lib.substring 0 10 (
    builtins.hashString "sha256" (
      crateName
      + "-"
      + version
      + "___"
      + mkRustcFeatureArgs crateFeatures
      + "___"
      + lib.concatMapStrings (d: (info d).metadata) (dependencies ++ buildDependencies)
      + "___"
      + stdenv.hostPlatform.rust.rustcTarget
      + lib.optionalString (crate ? extraRustcOpts || crate ? codegenUnits) (
        "___" + builtins.toJSON [ release codegenUnits (crate.extraRustcOpts or [ ]) ]
      )
    )
  );

  crateRenames = crate.crateRenames or { };
  externName =
    i:
    let
      own = normalize i.libName;
      choices = crateRenames.${i.crateName};
    in
    if crateRenames ? ${i.crateName} then
      normalize (
        if builtins.isList choices then
          (lib.findFirst (c: !(c ? version) || c.version == i.version) { rename = own; } choices).rename
        else
          choices
      )
    else
      own;
  externArgs =
    view: deps: lib.concatMapStringsSep " " (d: "--extern ${externName (info d)}=${(info d).${view}}") deps;

  # What this crate's own library compiles against: the dependencies'
  # metadata when it only compiles, their libraries when it links.
  view = if libOnly then "compileFile" else "linkFile";

  edition = crate.edition or null;
  codegenUnits = crate.codegenUnits or defaultCodegenUnits;
  capLints = "allow";
  extraRustcOpts = (crate.extraRustcOpts or [ ]) ++ lib.optional (edition != null) "--edition ${edition}";

  baseRustcOpts = [
    (if release then "-C opt-level=3" else "-C debuginfo=2")
    "-C codegen-units=${toString codegenUnits}"
    "--remap-path-prefix=$NIX_BUILD_TOP=/"
    "--remap-path-prefix=$NIX_BUILD_TOP/$sourceRoot=/${crateName}-${version}"
    "--remap-path-prefix=${rustc}=/rustc"
    (externArgs view dependencies)
    (mkRustcFeatureArgs crateFeatures)
  ]
  ++ extraRustcOpts
  ++ lib.optional procMacro "--extern proc_macro"
  ++ lib.optional stdenv.hasCC "-C linker=${stdenv.cc}/bin/${stdenv.cc.targetPrefix}cc";
  libRustcOpts = lib.concatStringsSep " " (
    baseRustcOpts
    ++ [ "-C metadata=${metadata} -C extra-filename=-${metadata}" ]
    ++ map (t: "--crate-type ${t}") crateType
  );
  binRustcOpts = lib.concatStringsSep " " baseRustcOpts;
  buildRsOpts = lib.concatStringsSep " " (
    [
      (if release then "-C opt-level=3" else "-C debuginfo=2")
      "-C codegen-units=${toString codegenUnits}"
    ]
    ++ lib.optional (edition != null) "--edition ${edition}"
  );

  versionParts = lib.splitString "-" version;
  versionPre = lib.optionalString (lib.tail versionParts != [ ]) (lib.elemAt versionParts 1);
  semver = lib.splitVersion (lib.head versionParts);
  envFeatures = lib.concatMapStringsSep " " (
    f: "CARGO_FEATURE_${lib.replaceStrings [ "-" ] [ "_" ] (lib.toUpper f)}=1"
  ) crateFeatures;
  workspaceMember = crate.workspace_member or ".";

  q = lib.escapeShellArg;

  libFromError =
    if libFrom == null then
      null
    else if bins == [ ] then
      "libFrom is for a crate's bins unit, and this one builds no binaries"
    else if (info libFrom).crateName != crateName then
      "libFrom is ${(info libFrom).crateName}, not this crate's library"
    else if !(lib.any (d: d.drvPath == libFrom.drvPath) dependencies) then
      "libFrom must be in dependencies too, which give the binaries its rlib"
    else
      null;

  # In every derivation of the crate (each shim stage runs it again): the
  # cargo environment, and the dependencies this crate's library sees.
  configurePhase = ''
    runHook preConfigure
    source ${./lib.sh}
    RUSTC_DRIVER=rustc
    ${lib.optionalString (workspaceMember != ".") "cd ${q workspaceMember}"}

    mkdir -p target/{deps,lib,build,buildDeps}
    echo ${q (lib.concatStringsSep " " (crate.extraLinkFlags or [ ]))} >target/link
    cp target/link target/link.final
    for f in ${lib.concatMapStringsSep " " (d: (info d).${view}) completeDeps}; do
      ln -sf "$f" target/deps/
    done
    for i in ${lib.concatMapStringsSep " " (d: (info d).infoDir) completeDeps}; do
      use_dep_info "$i" target/link target/link.final
    done
    sort -uo target/link target/link
    tr '\n' ' ' <target/link >target/link_
    sort -uo target/link.final target/link.final

    export CARGO_PKG_NAME=${q crateName}
    export CARGO_PKG_VERSION=${q version}
    export CARGO_PKG_AUTHORS=${q (lib.concatStringsSep ":" (crate.authors or [ ]))}
    export CARGO_PKG_DESCRIPTION=${q (crate.description or "")}
    export CARGO_CFG_TARGET_ARCH=${stdenv.hostPlatform.rust.platform.arch}
    export CARGO_CFG_TARGET_OS=${stdenv.hostPlatform.rust.platform.os}
    export CARGO_CFG_TARGET_FAMILY="unix"
    export CARGO_CFG_UNIX=1
    # nixpkgs before mid-2026 has no rust.platform.env, and its buildRustCrate
    # hardcoded gnu there
    export CARGO_CFG_TARGET_ENV=${stdenv.hostPlatform.rust.platform.env or "gnu"}
    export CARGO_CFG_TARGET_ENDIAN=${
      if stdenv.hostPlatform.parsed.cpu.significantByte.name == "littleEndian" then "little" else "big"
    }
    export CARGO_CFG_TARGET_POINTER_WIDTH=${
      toString (if stdenv.hostPlatform.isILP32 then 32 else stdenv.hostPlatform.parsed.cpu.bits)
    }
    export CARGO_CFG_TARGET_VENDOR=${stdenv.hostPlatform.parsed.vendor.name}
    export CARGO_MANIFEST_DIR=$(pwd)
    export CARGO_MANIFEST_LINKS=${q (crate.links or "")}
    export DEBUG=${q (toString (!release))}
    export OPT_LEVEL=${if release then "3" else "0"}
    export TARGET=${stdenv.hostPlatform.rust.rustcTargetSpec}
    export HOST=${stdenv.buildPlatform.rust.rustcTargetSpec}
    export PROFILE=${if release then "release" else "debug"}
    export OUT_DIR=$(pwd)/target/build/${crateName}.out
    export CARGO_PKG_VERSION_MAJOR=${lib.elemAt semver 0}
    export CARGO_PKG_VERSION_MINOR=${lib.elemAt semver 1}
    export CARGO_PKG_VERSION_PATCH=${lib.elemAt semver 2}
    export CARGO_PKG_VERSION_PRE=${q versionPre}
    export CARGO_PKG_HOMEPAGE=${q (crate.homepage or "")}
    export CARGO_PKG_LICENSE=${q (crate.license or "")}
    export CARGO_PKG_LICENSE_FILE=${q (crate.license-file or "")}
    export CARGO_PKG_README=${q (crate.readme or "")}
    export CARGO_PKG_REPOSITORY=${q (crate.repository or "")}
    export CARGO_PKG_RUST_VERSION=${q (crate.rust-version or "")}
    export NUM_JOBS=$NIX_BUILD_CORES
    export RUSTC="rustc"
    export RUSTDOC="rustdoc"

    LIB_RUSTC_OPTS="${libRustcOpts}"
    BIN_RUSTC_OPTS="${binRustcOpts}"
    LIB_PATH=${q (crate.libPath or "")}
    LIB_NAME=${q libName}
    CAP_LINTS=${capLints}
    CRATE_NAME=${q extern}
    ${lib.optionalString (builtins.elem "cdylib" crateType) "CRATE_TYPE_IS_CDYLIB=1"}
    runHook postConfigure
  '';

  # The build script, compiled against the build dependencies' libraries
  # and run; its results go to target/build (OUT_DIR among them) and
  # target/build-vars.sh, both carried to the shim's next stage, and its
  # DEP_* variables for dependents to target/env.
  buildScript = if lean then leanBuildScript else fullBuildScript;
  leanBuildScript = ''
    if [[ -e build.rs ]]; then
      echo "${crateName} has a build.rs, but was built with lean = true, which has no C toolchain for it; build it without lean" >&2
      exit 1
    fi
    save_build_vars ""
  '';
  fullBuildScript = ''
    for f in ${lib.concatMapStringsSep " " (d: (info d).linkFile) completeBuildDeps}; do
      ln -sf "$f" target/buildDeps/
    done
    for i in ${lib.concatMapStringsSep " " (d: (info d).infoDir) completeBuildDeps}; do
      use_dep_info "$i" target/link.build
    done
    if [[ -e target/link.build ]]; then sort -uo target/link.build target/link.build; fi

    BUILD=${q (crate.build or "")}
    if [[ -z $BUILD && -e build.rs ]]; then BUILD=build.rs; fi
    if [[ -n $BUILD ]]; then
      mkdir -p target/build/${crateName} "$OUT_DIR"
      EXTRA_BUILD_FLAGS=
      if [[ -e target/link.build ]]; then EXTRA_BUILD_FLAGS=$(tr '\n' ' ' <target/link.build); fi
      noisily rustc --crate-name build_script_build "$BUILD" --crate-type bin ${buildRsOpts} \
        ${mkRustcFeatureArgs crateFeatures} --out-dir target/build/${crateName} --emit=dep-info,link \
        -L dependency=target/buildDeps ${externArgs "linkFile" buildDependencies} --cap-lints ${capLints} \
        $EXTRA_BUILD_FLAGS --color never
      (
        export RUST_BACKTRACE=1
        env ${envFeatures} target/build/${crateName}/build_script_build | tee target/build/${crateName}.opt
      )
      save_build_vars target/build/${crateName}.opt

      # DEP_<links>_* for crates that depend on this one, as upstream writes them
      set +e
      CRATENAME=$(echo ${crateName} | sed -e "s/\(.*\)-sys$/\U\1/" -e "s/-/_/g")
      CRATEVERSION=$(echo ${version} | sed -e "s/[\.\+-]/_/g")
      grep -P "^cargo:(?!:?(rustc-|warning=|rerun-if-changed=|rerun-if-env-changed))" target/build/${crateName}.opt \
        | awk -F= "/^cargo::metadata=/ {  gsub(/-/, \"_\", \$2); print \"export \" toupper(\"DEP_$(echo $CRATENAME)_\" \$2) \"=\" \"\\\"\"\$3\"\\\"\"; next }
                   /^cargo:/ { sub(/^cargo::?/, \"\", \$1); gsub(/-/, \"_\", \$1); print \"export \" toupper(\"DEP_$(echo $CRATENAME)_\" \$1) \"=\" \"\\\"\"\$2\"\\\"\"; print \"export \" toupper(\"DEP_$(echo $CRATENAME)_$(echo $CRATEVERSION)_\" \$1) \"=\" \"\\\"\"\$2\"\\\"\"; next }" > target/env
      set -e
    else
      save_build_vars ""
    fi
  '';

  useBuildVars = infoOut: ''
    source target/build-vars.sh
    setup_link_paths "${infoOut}"
  '';

  libFile = ext: "lib${extern}-${metadata}${ext}";
  installRlib = ''
    mkdir -p "$out/lib"
    cp target/lib/${libFile ".rlib"} "$out/lib/"
  '';

  pipelinedStages = {
    stages = [
      {
        output = "rmeta";
        build = ''
          ${buildScript}
          ${useBuildVars "$rmeta"}
          install_info "$rmeta"
          on_rmeta() { cp "$1" "$rmeta/lib/"; }
          compile_lib stop metadata,link
        '';
      }
      {
        output = "out";
        build = ''
          ${useBuildVars "$rmeta"}
          compile_lib plain metadata,link
          ${installRlib}
        '';
      }
    ];
    carry = [
      "target/build"
      "target/build-vars.sh"
    ];
    onePass = ''
      ${buildScript}
      ${useBuildVars "$rmeta"}
      install_info "$rmeta"
      on_rmeta() {
        cp "$1" "$rmeta/lib/"
        pipelinePublish rmeta
      }
      compile_lib publish metadata,link
      ${installRlib}
    '';
  };

  linkedStages = {
    stages = [
      {
        output = "out";
        build = ''
          ${
            if libFrom != null then
              "use_lib_build ${q crateName} ${(info libFrom).infoDir}"
            else
              buildScript
          }
          ${useBuildVars "$out"}
          install_info "$out"
          EXTRA_LIB=
          ${lib.optionalString (libFrom == null) ''
            if [[ -n "$(lib_source)" ]]; then
              compile_lib plain link
              EXTRA_LIB="--extern $CRATE_NAME=target/lib/${libFile ".rlib"}"
            fi
          ''}
          ${lib.concatMapStrings (b: ''
            mkdir -p target/bin
            build_bin ${q (b.name or crateName)} "${
              if b ? path then q b.path else "$(search_for_bin_path ${q (b.name or crateName)})"
            }"
          '') bins}
          cp -r target/lib/. "$out/lib/"
          if [[ -d target/bin ]]; then
            mkdir -p "$out/bin"
            cp -rP target/bin/. "$out/bin/"
          fi
        '';
      }
    ];
  };

  processedAttrs = [
    "src"
    "nativeBuildInputs"
    "buildInputs"
    "propagatedBuildInputs"
    "crateBin"
    "libName"
    "libPath"
    "dependencies"
    "buildDependencies"
    "devDependencies"
    "features"
    "crateRenames"
    "crateName"
    "version"
    "build"
    "authors"
    "description"
    "homepage"
    "license"
    "license-file"
    "readme"
    "repository"
    "rust-version"
    "links"
    "edition"
    "codegenUnits"
    "extraRustcOpts"
    "extraLinkFlags"
    "release"
    "procMacro"
    "type"
    "workspace_member"
    "sha256"
    "pipelined"
    "lean"
    "libFrom"
  ];
  unsupported = builtins.filter (a: crate ? ${a} && crate.${a} != false && crate.${a} != [ ] && crate.${a} != { }) [
    "buildTests"
    "useClippy"
    "lints"
    "plugin"
    "devDependencies"
  ];

  src = crate.src or (fail "no src (crate2nix gives one; fetchCrate isn't wired)");
  self = pipeline.mkDerivation (
    if lean then
      {
        pname = "rust_${crateName}";
        inherit version configurePhase src;
        lean.path = [
          rustc
          jq
        ]
        ++ (with buildPackages; [
          coreutils
          gnutar
          gzip
        ]);
        meta.mainProgram = crateName;
      }
      // (if kind == "pipelined" then pipelinedStages else linkedStages)
      // extraAttrs
    else
      {
        pname = "rust_${crateName}";
        inherit version configurePhase src;
        depsBuildBuild = [ pkgsBuildBuild.stdenv.cc ];
        nativeBuildInputs = [
          rustc
          jq
        ]
        ++ lib.optional stdenv.hasCC stdenv.cc
        ++ (crate.nativeBuildInputs or [ ]);
        buildInputs = (crate.buildInputs or [ ]) ++ completePropagatedBuildInputs;
        dontStrip = !release;
        # rlibs keep the metadata dependents need (nixpkgs #218712)
        stripExclude = [ "*.rlib" ];
        meta.mainProgram = crateName;
      }
      // (if kind == "pipelined" then pipelinedStages else linkedStages)
      // extraAttrs
  );

  rustCrate = {
    inherit
      kind
      crateName
      version
      libName
      metadata
      completeDeps
      completeBuildDeps
      completePropagatedBuildInputs
      ;
    # what a library compiling against this one reads
    compileFile =
      if kind == "pipelined" then
        "${self.rmeta}/lib/${libFile ".rmeta"}"
      else if procMacro then
        "${self.out}/lib/${libFile stdenv.hostPlatform.extensions.library}"
      else
        "${self.out}/lib/${libFile ".rlib"}";
    # what a binary, proc-macro or build script linking it reads
    linkFile =
      if procMacro then
        "${self.out}/lib/${libFile stdenv.hostPlatform.extensions.library}"
      else
        "${self.out}/lib/${libFile ".rlib"}";
    # env and lib/link: in the early output, so compiling against this crate
    # doesn't wait for its codegen
    infoDir = if kind == "pipelined" then "${self.rmeta}" else "${self.out}";
  };
in
if unsupported != [ ] then
  fail "unsupported: ${lib.concatStringsSep ", " unsupported}"
else if libFromError != null then
  fail libFromError
else if workspaceMember == null then
  fail "workspace_member = null (searching for the member) isn't supported"
else
  self // { inherit rustCrate; }
