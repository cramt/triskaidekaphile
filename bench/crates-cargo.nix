# bench/crates.nix, the cargo variant: `bench/pool.sh ROUNDS bench/crates-cargo.nix`
{ ... }@args: import ./crates.nix ({ variant = "cargo"; } // args)
