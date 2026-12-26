# Shell half of the pipelined buildRustCrate (default.nix), adapted from
# nixpkgs' pkgs/build-support/rust/build-rust-crate/{lib.sh,configure-crate.nix}.

noisily() {
  printf 'Running'
  printf ' %q' "$@"
  echo
  "$@"
}

# use_dep_info DIR LINKFILES...: a dependency's build-script results: its
# DEP_* variables (for this crate's build script) and the link flags it
# hands on.
use_dep_info() {
  local dir=$1 f
  shift
  if [ -e "$dir/env" ]; then
    # shellcheck disable=SC1091
    source "$dir/env"
  fi
  if [ -e "$dir/lib/link" ]; then
    for f in "$@"; do cat "$dir/lib/link" >>"$f"; done
  fi
}

# rustc_json MODE ARGS...: rustc with JSON diagnostics, which is how it says
# its .rmeta is on disk (`--json=artifacts`, the signal cargo pipelines on).
# The JSON is rendered back to text for the log.
#   plain    run it
#   publish  call on_rmeta PATH when the .rmeta is written, and go on
#   stop     call on_rmeta PATH and stop rustc there: the shim's metadata
#            stage, which runs the same command as the full build so the
#            crate hash agrees (an --emit=metadata-only run has no MIR for
#            dependents, and a different --emit gives a different hash)
rustc_json() {
  local mode=$1
  shift
  local fifo=$NIX_BUILD_TOP/.rustc-json
  rm -f "$fifo"
  mkfifo "$fifo"
  printf 'Running rustc'
  printf ' %q' "$@"
  echo
  "$RUSTC_DRIVER" "$@" --error-format=json --json=artifacts 2>"$fifo" &
  local pid=$! line emit artifact rmeta_seen=
  while IFS= read -r line; do
    case $line in
    '{"$message_type":"artifact"'*)
      emit=$(jq -r .emit <<<"$line")
      artifact=$(jq -r .artifact <<<"$line")
      echo "rustc wrote $artifact ($emit)"
      if [ "$emit" = metadata ] && [ "$mode" != plain ]; then
        rmeta_seen=1
        if ! on_rmeta "$artifact"; then
          kill "$pid" 2>/dev/null || true
          wait "$pid" || true
          return 1
        fi
        if [ "$mode" = stop ]; then
          kill "$pid" 2>/dev/null || true
          break
        fi
      fi
      ;;
    '{'*)
      jq -r '.rendered // empty' <<<"$line" >&2
      ;;
    *)
      printf '%s\n' "$line" >&2
      ;;
    esac
  done <"$fifo"
  local status=0
  wait "$pid" || status=$?
  rm -f "$fifo"
  if [ "$mode" = stop ] && [ -n "$rmeta_seen" ]; then
    return 0
  fi
  if [ "$status" != 0 ]; then
    return "$status"
  fi
  if [ "$mode" != plain ] && [ -z "$rmeta_seen" ]; then
    echo "rustc exited without reporting a .rmeta" >&2
    return 1
  fi
}

# The build script's results for this crate, from target/build/$crateName.opt
# into target/build-vars.sh, which every later step and the shim's next stage
# (it is carried) source.
save_build_vars() {
  local opt=$1
  local EXTRA_BUILD= EXTRA_FEATURES= EXTRA_LINK_ARGS= EXTRA_LINK_ARGS_BINS= \
    EXTRA_LINK_ARGS_LIB= EXTRA_LINK_LIBS= EXTRA_LINK_SEARCH= EXTRA_CDYLIB_LINK_ARGS=
  local BUILD_OUT_DIR=
  if [ -n "$opt" ]; then
    BUILD_OUT_DIR="-L $OUT_DIR"
    # cargo's one- and two-colon forms
    # https://doc.rust-lang.org/cargo/reference/build-scripts.html#outputs-of-the-build-script
    EXTRA_BUILD=$(sed -n "s/^cargo::\{0,1\}rustc-flags=\(.*\)/\1/p" "$opt" | tr '\n' ' ' | sort -u)
    EXTRA_FEATURES=$(sed -n "s/^cargo::\{0,1\}rustc-cfg=\(.*\)/--cfg \1/p" "$opt" | tr '\n' ' ')
    EXTRA_LINK_ARGS=$(sed -n "s/^cargo::\{0,1\}rustc-link-arg=\(.*\)/-C link-arg=\1/p" "$opt" | tr '\n' ' ')
    EXTRA_LINK_ARGS_BINS=$(sed -n "s/^cargo::\{0,1\}rustc-link-arg-bins=\(.*\)/-C link-arg=\1/p" "$opt" | tr '\n' ' ')
    EXTRA_LINK_ARGS_LIB=$(sed -n "s/^cargo::\{0,1\}rustc-link-arg-lib=\(.*\)/-C link-arg=\1/p" "$opt" | tr '\n' ' ')
    EXTRA_LINK_LIBS=$(sed -n "s/^cargo::\{0,1\}rustc-link-lib=\(.*\)/\1/p" "$opt" | tr '\n' ' ')
    EXTRA_LINK_SEARCH=$(sed -n "s/^cargo::\{0,1\}rustc-link-search=\(.*\)/\1/p" "$opt" | tr '\n' ' ' | sort -u)
    EXTRA_CDYLIB_LINK_ARGS=$(sed -n "s/^cargo::\{0,1\}rustc-cdylib-link-arg=\(.*\)/-C link-arg=\1/p" "$opt" | tr '\n' ' ')
  fi
  {
    local v
    for v in EXTRA_BUILD EXTRA_FEATURES EXTRA_LINK_ARGS EXTRA_LINK_ARGS_BINS EXTRA_LINK_ARGS_LIB \
      EXTRA_LINK_LIBS EXTRA_LINK_SEARCH EXTRA_CDYLIB_LINK_ARGS BUILD_OUT_DIR; do
      printf '%s=%q\n' "$v" "${!v}"
    done
    if [ -n "$opt" ]; then
      # one per line, as values can have spaces (nixpkgs #199298)
      local env
      while IFS= read -r env; do
        printf 'export %q\n' "$env"
      done < <(sed -n "s/^cargo::\{0,1\}rustc-env=\(.*\)/\1/p" "$opt")
    fi
  } >target/build-vars.sh
}

# setup_link_paths INFO_OUT: the build script's link search paths and libs
# for this crate's own rustc ($LINK), and in target/link.final the paths, now
# under INFO_OUT, for crates that depend on it.
setup_link_paths() {
  local info_out=$1 i library
  if [[ -e target/link_ ]]; then
    EXTRA_BUILD="$(cat target/link_) $EXTRA_BUILD"
  fi
  for i in $EXTRA_LINK_SEARCH; do
    echo "-L $i" >>target/link
    echo "-L ${i//"$(pwd)/target/build"/$info_out/lib}" >>target/link.final
  done
  for library in $EXTRA_LINK_LIBS; do
    echo "-l $library" >>target/link
  done
  LINK=
  if [[ -e target/link ]]; then
    tr '\n' ' ' <target/link >target/link_
    LINK=$(cat target/link_)
  fi
  if [[ -n ${CRATE_TYPE_IS_CDYLIB:-} ]]; then
    EXTRA_BUILD+=" $EXTRA_CDYLIB_LINK_ARGS"
  fi
}

# install_info DIR: what dependents need from this crate apart from the crate
# itself: DEP_* variables, link flags, and the build script's OUT_DIR (native
# libraries the final link wants).
install_info() {
  local dir=$1
  mkdir -p "$dir/lib"
  if [[ -s target/env ]]; then
    cp target/env "$dir/env"
  fi
  if [[ -s target/link.final ]]; then
    cp target/link.final "$dir/lib/link"
  fi
  if [[ -n "$(ls -A target/build)" ]]; then
    cp -r target/build/* "$dir/lib/"
    # where the build script ran: its output (the .opt) can name paths under
    # it, which a crate's bins unit (`libFrom`) rewrites to its own
    printf '%s\n' "$PWD" >"$dir/lib/.build-root"
  fi
}

# use_lib_build NAME INFO_DIR: in a crate's bins unit, the build-script
# results its library unit left in INFO_DIR (install_info), back where the
# script would have put them here, and target/build-vars.sh from its output:
# the cfgs, rustc-env, link arguments and OUT_DIR a build of both at once
# gives the binaries, without running the script again.
use_lib_build() {
  local name=$1 info=$2 f root
  for f in "$name" "$name.out" "$name.opt"; do
    if [[ -e $info/lib/$f ]]; then
      cp -r --no-preserve=mode "$info/lib/$f" target/build/
    fi
  done
  if [[ -e target/build/$name.opt ]]; then
    root=$(cat "$info/lib/.build-root")
    if [[ $root != "$PWD" ]]; then
      sed -i "s|$root/|$PWD/|g" "target/build/$name.opt"
    fi
    save_build_vars "target/build/$name.opt"
  else
    save_build_vars ""
  fi
}

lib_source() {
  if [[ -n $LIB_PATH && -e $LIB_PATH ]]; then
    echo "$LIB_PATH"
  elif [[ -e src/lib.rs ]]; then
    echo src/lib.rs
  fi
}

# compile_lib MODE EMIT: the crate's library, the same command in every mode
# and both backends, so its crate hash is the same wherever its .rmeta and
# .rlib come from.
compile_lib() {
  local mode=$1 emit=$2 src
  src=$(lib_source)
  # shellcheck disable=SC2086 # the flag strings are word lists
  rustc_json "$mode" \
    --crate-name "$CRATE_NAME" \
    "$src" \
    --out-dir target/lib \
    -L dependency=target/deps \
    --cap-lints "$CAP_LINTS" \
    $LINK \
    $EXTRA_LINK_ARGS \
    $EXTRA_LINK_ARGS_LIB \
    $LIB_RUSTC_OPTS \
    $BUILD_OUT_DIR \
    $EXTRA_BUILD \
    $EXTRA_FEATURES \
    --emit="$emit"
}

build_bin() {
  local crate_name=$1 main_file=$2
  local crate_name_=${crate_name//-/_}
  # shellcheck disable=SC2086
  rustc_json plain \
    --crate-name "$crate_name_" \
    "$main_file" \
    --crate-type bin \
    $BIN_RUSTC_OPTS \
    --out-dir target/bin \
    -L dependency=target/deps \
    $LINK \
    $EXTRA_LINK_ARGS \
    $EXTRA_LINK_ARGS_BINS \
    $EXTRA_LIB \
    --cap-lints "$CAP_LINTS" \
    $BUILD_OUT_DIR \
    $EXTRA_BUILD \
    $EXTRA_FEATURES
  if [ "$crate_name_" != "$crate_name" ]; then
    mv "target/bin/$crate_name_" "target/bin/$crate_name"
  fi
}

# cargo's guess at a binary's source when the manifest names none
# https://github.com/rust-lang/cargo/blob/90fc9f620190d5fa3c80b0c8c65a1e1361e6b8ae/src/cargo/util/toml/targets.rs#L308-L325
search_for_bin_path() {
  local name=$1 name_=${1//-/_} file
  local files=("src/bin/$name.rs" "src/bin/$name/main.rs" "src/bin/$name_.rs" "src/bin/$name_/main.rs" "src/bin/main.rs" "src/main.rs")
  if [[ -z "$(lib_source)" && ! -e "src/$LIB_NAME.rs" ]]; then
    files=("src/$name.rs" "src/$name_.rs" "${files[@]}")
  fi
  for file in "${files[@]}"; do
    if [[ -e $file ]]; then
      echo "$file"
      return
    fi
  done
  echo "no source file for binary target $name" >&2
  return 1
}
