#!/usr/bin/env bash
# Builds N fresh derivations that each print LINES lines, at once, on a
# grpc:// executor, and counts the GOAWAYs its nix-grpc-daemon logged
# meanwhile. A build log is one small DATA frame a line; h2 0.4.16 on ends
# a connection whose small frames outweigh its budget with GOAWAY
# ENHANCE_YOUR_CALM (`too_many_data_frames`). Loopback does not show it:
# off the tailnet a few hundred frames come in one read.
#
#   bench/grpc-chatty.sh TK HOST [LINES] [N]
#
# TK is the triskaidekaphile binary; HOST is reached over ssh for the
# daemon's journal. Before the fix, 4 x 300000 lost every build three
# times on Callisto (3-4 GOAWAYs a run); after, none.
set -euo pipefail
tk=$1 host=$2 lines=${3:-300000} n=${4:-4}
mk() {
  nix-instantiate --expr "derivation { name = \"tk-chatty-$(date +%s%N)\"; \
    system = \"x86_64-linux\"; builder = \"/bin/sh\"; args = [ \"-c\" \
    \"i=0; while [ \$i -lt $lines ]; do echo line \$i; i=\$((i+1)); done; echo > \$out\" ]; }" 2>/dev/null
}
drvs=()
for _ in $(seq "$n"); do drvs+=("$(mk)"); done
since=$(date '+%Y-%m-%d %H:%M:%S')
timeout 300 "$tk" build --store "grpc://$host:50051?insecure=1" "${drvs[@]}" 2>&1 |
  grep -E 'jobs in|placed again' || true
echo "goaways: $(ssh "$host" "journalctl -u nix-grpc-daemon --since '$since' --no-pager | grep -c too_many_data_frames" || true)"
