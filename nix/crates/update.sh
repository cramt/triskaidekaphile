#!/usr/bin/env bash
# Regenerate nix/crates/Cargo.nix from Cargo.toml and Cargo.lock, after
# either changes. crate2nix runs `cargo metadata`, which reads every
# dependency's manifest, so it needs the network (or a warm ~/.cargo).
#
#   nix/crates/update.sh
set -euo pipefail
root=$(git rev-parse --show-toplevel)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# crate2nix wants the workspace as its cwd; a copy keeps target/ and the
# generated file out of the tree until it is done
cp -r "$root"/{Cargo.toml,Cargo.lock,build.rs,src,proto} "$tmp/"
(cd "$tmp" && nix shell --inputs-from "$root" nixpkgs#crate2nix nixpkgs#cargo nixpkgs#rustc -c crate2nix generate)
cp "$tmp/Cargo.nix" "$root/nix/crates/Cargo.nix"
