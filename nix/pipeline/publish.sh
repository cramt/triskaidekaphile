# pipeline-publish OUTPUT: hand the daemon this build's output OUTPUT, done
# (docs/research/pipelined-derivations.md, "The contract"). The output is
# input-addressed, so it is already at its path, $OUTPUT; the daemon registers
# it in place and this returns once it is valid. After that the builder must
# not touch it.
#
# Only in a derivation with builder-rpc-v0 in requiredSystemFeatures: that is
# what gives the builder the daemon socket. Anywhere else nix fails, and so
# does this, rather than pretend it published.
#
# When upstream settles a pipe with no client in the closure
# (https://github.com/NixOS/nix/issues/15810), only this script changes.

if [ "$#" -ne 1 ]; then
  echo "usage: pipeline-publish OUTPUT" >&2
  exit 2
fi
name=$1
# also the name of the shell variable holding the output's path
if ! [[ $name =~ ^[A-Za-z_][A-Za-z0-9_]*$ ]]; then
  echo "pipeline-publish: '$name' is not an output name" >&2
  exit 2
fi
path=${!name:-}
if [ -z "$path" ]; then
  echo "pipeline-publish: \$$name is unset: this build has no output '$name'" >&2
  exit 2
fi

# upstream gates submit-output on dynamic-derivations in the client itself
# (and nix-command for `nix store`), whatever the daemon allows
exec nix --extra-experimental-features 'nix-command dynamic-derivations' store submit-output "$path" "$name"
