# A stand-in for `pipeline-publish` in tests, since no daemon here offers
# builder-rpc-v0: it refuses what the contract says the daemon refuses
# (undeclared, twice, unwritten, a reference to a sibling output not yet
# submitted), logs the submits to $NIX_BUILD_TOP/.pipeline-submitted, and
# makes a submitted output read-only, so a stage that writes to it afterwards
# fails as it would once the daemon has taken it.
{ writeShellApplication }:
writeShellApplication {
  name = "pipeline-publish";
  text = ''
    name=$1
    log=$NIX_BUILD_TOP/.pipeline-submitted
    touch "$log"
    refuse() { echo "error: $*" >&2; exit 1; }
    # shellcheck disable=SC2154 # $outputs is the derivation's
    read -ra declared <<<"$outputs"
    [[ " ''${declared[*]} " == *" $name "* ]] || refuse "'$name' is not an output of this derivation"
    ! grep -qx "$name" "$log" || refuse "'$name' was submitted already"
    path=''${!name}
    [ -e "$path" ] || refuse "'$name' was not written ($path)"
    for o in "''${declared[@]}"; do
      [ "$o" = "$name" ] && continue
      grep -qx "$o" "$log" && continue
      hash=$(basename "''${!o}"); hash=''${hash%%-*}
      ! grep -rqaF "$hash" "$path" || refuse "'$name' refers to '$o', which is not submitted yet"
    done
    chmod -R a-w "$path"
    echo "$name" >>"$log"
  '';
}
