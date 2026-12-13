# bench/crates.nix, the pipeline-shim variant: `bench/pool.sh ROUNDS bench/crates-shim.nix`
{ ... }@args: import ./crates.nix ({ variant = "pipeline-shim"; } // args)
