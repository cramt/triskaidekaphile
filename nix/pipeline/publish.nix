# `nix` must be one whose daemon side takes input-addressed outputs through
# submit-output: our patched Determinate (docs/research/pipelined-derivations.md,
# "The contract"). Upstream 2.36 has the command but refuses them.
{ writeShellApplication, nix }:
writeShellApplication {
  name = "pipeline-publish";
  runtimeInputs = [ nix ];
  text = builtins.readFile ./publish.sh;
}
