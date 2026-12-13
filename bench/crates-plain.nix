# bench/crates.nix, the buildRustCrate variant: `bench/pool.sh ROUNDS bench/crates-plain.nix`
{ ... }@args: import ./crates.nix ({ variant = "buildRustCrate"; } // args)
