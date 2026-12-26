# The builder of a `lean` pipeline.mkDerivation (default.nix): the part of
# stdenv's genericBuild such a build uses, without sourcing setup.sh. That
# runs about 14k bash statements walking the inputs' setup hooks, 0.2-0.4 s
# a derivation, more than rustc takes on a small crate.
#
# The source lands where stdenv's unpackPhase puts it (a directory copied to
# its name without the hash, a tarball's one top directory), writable, since
# a build may write that path into its output (rustc's --remap-path-prefix).
set -eu
set -o pipefail
shopt -s inherit_errexit

# no hooks: a lean derivation has none to run
runHook() { :; }

cd "$NIX_BUILD_TOP"
if [ -d "$src" ]; then
  sourceRoot=$(basename -- "$src")
  if [[ $sourceRoot =~ ^[a-z0-9]{32}- ]]; then sourceRoot=${sourceRoot:33}; fi
  cp -r --preserve=timestamps --reflink=auto -- "$src" "$sourceRoot"
else
  tar xf "$src" --mode=+w --warning=no-timestamp
  sourceRoot=
  for i in *; do
    if [ -d "$i" ]; then
      if [ -n "$sourceRoot" ]; then
        echo "unpacker produced multiple directories" >&2
        exit 1
      fi
      sourceRoot=$i
    fi
  done
  if [ -z "$sourceRoot" ]; then
    echo "unpacker appears to have produced no directories" >&2
    exit 1
  fi
fi
chmod -R u+w -- "$sourceRoot"
cd "$sourceRoot"

eval "${configurePhase:-}"
eval "$buildPhase"
