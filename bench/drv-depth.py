#!/usr/bin/env python3
"""Derivation count and critical-path depth of a bench set, untimed.

    bench/drv-depth.py DRV [DRV...]

Only the derivations a run builds count: the salted ones (TRISKAIDEKAPHILE_SALT
in their environment); everything else comes from a cache. Depth is the
longest chain of build stages, each counted as one, whatever it costs:

- a plain derivation is one stage, and its dependents start when it ends;
- a pipelined one (builder-rpc-v0, nix/pipeline's native backend) runs its
  outputs as stages in their declared order (`out` last), and a dependent
  that needs only an early output starts when that stage ends.

So the depth says how many builds stand in line, not how long they take: a
shim's rmeta stage is a frontend, a plain crate's stage a whole compile.
"""

import json
import subprocess
import sys
from functools import lru_cache


def show(drvs):
    out = subprocess.run(
        ["nix", "derivation", "show", "-r", *drvs],
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    data = json.loads(out)
    return data.get("derivations", data)


def stages(d):
    """The outputs in the order they are done."""
    env = d.get("env", {})
    outs = env.get("outputs", "out").split()
    if "builder-rpc-v0" in env.get("requiredSystemFeatures", "").split():
        # nix/pipeline declares `out` first (the default output) and runs it
        # last
        return outs[1:] + outs[:1]
    # every output at the end
    return [tuple(outs)]


def main():
    drvs = show(sys.argv[1:])
    salted = {p for p, d in drvs.items() if "TRISKAIDEKAPHILE_SALT" in d.get("env", {})}

    def inputs(p):
        return drvs[p].get("inputs", {}).get("drvs", drvs[p].get("inputDrvs", {}))

    @lru_cache(maxsize=None)
    def done(p, output):
        """(depth at which output of p is available, the chain to it)"""
        if p not in salted:
            return 0, ()
        start, chain = 0, ()
        for q, spec in inputs(p).items():
            for o in spec.get("outputs", []):
                dq, cq = done(q, o)
                if dq > start:
                    start, chain = dq, cq
        order = stages(drvs[p])
        for i, s in enumerate(order):
            names = s if isinstance(s, tuple) else (s,)
            if output in names:
                # the build passes its earlier stages on the way
                passed = tuple(
                    (drvs[p]["name"], "+".join(t if isinstance(t, tuple) else (t,))) for t in order[: i + 1]
                )
                return start + i + 1, chain + passed
        raise KeyError(f"{p} has no output {output}")

    best, best_chain = 0, ()
    for p in salted:
        for s in stages(drvs[p]):
            o = s[0] if isinstance(s, tuple) else s
            d, c = done(p, o)
            if d > best:
                best, best_chain = d, c

    pipelined = sum(
        1 for p in salted if "builder-rpc-v0" in drvs[p]["env"].get("requiredSystemFeatures", "").split()
    )
    print(f"derivations in the closure: {len(drvs)}")
    print(f"built (salted):             {len(salted)}")
    print(f"  of them pipelined:        {pipelined}")
    tally = {}
    for _, out in best_chain:
        tally[out] = tally.get(out, 0) + 1
    print(
        f"critical-path depth:        {best} stages ("
        + ", ".join(f"{n} {o}" for o, n in sorted(tally.items(), key=lambda t: -t[1]))
        + ")"
    )
    print("critical path:")
    for name, out in best_chain:
        print(f"  {name} ({out})")


if __name__ == "__main__":
    main()
