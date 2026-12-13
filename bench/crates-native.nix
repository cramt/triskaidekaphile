# bench/crates.nix, the pipeline-native variant: `bench/pool.sh ROUNDS bench/crates-native.nix`
# Needs TRISKAIDEKAPHILE_PIPELINE_NIX (the patched Nix's store path) and a
# machine whose daemon offers builder-rpc-v0.
{ ... }@args: import ./crates.nix ({ variant = "pipeline-native"; } // args)
