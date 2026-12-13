# Pipelined derivations: starting dependents before a build ends

Research and design, 2026-12-11; API section 2026-12-13. Nothing here is built or measured yet.

## The gap

cargo starts a crate's dependents before the crate is finished. rustc
writes the crate's metadata (`.rmeta`) once analysis is done, before
codegen, and says so on stderr (`--json=artifacts`:
`{"artifact":".../libfoo.rmeta","emit":"metadata"}`). Compiling a
dependent needs only its dependencies' metadata; only linking needs their
`.rlib`s. So cargo starts the next rustc while the last one is still in
codegen ("pipelining").

Nix can't. A derivation is done when its builder exits, and the daemon
registers all its outputs together at the end. With one derivation per
crate (`buildRustCrate`, crate2nix), every dependent waits for the whole
of every dependency, codegen included, and the critical path is the sum
of full builds along the deepest chain. The same shape shows up outside
Rust: headers before libraries, a compiler's stage 1 before stage 2, a
package's `dev` output before its documentation.

## The shape: an ordered tuple of outputs

A pipeline derivation returns its outputs as an ordered tuple: the first
is the first stage, the second the second, and so on. Code that depends
only on the first stage can start as soon as that stage is ready.

In the Nix language this is a multi-output derivation with an order on
its outputs:

```nix
mkDerivation {
  pname = "foo";
  outputs = [ "meta" "out" ];   # meta first, then out
  __pipeline = true;
  ...
}
# a dependent that compiles against foo needs only foo.meta
```

It scales to any number of stages: `(D1, (D2, (D3, ...)))` is a cons
list, the same as `outputs = [ "s1" "s2" "s3" ]`. The order need not be a
line either. `docs` and `rlib` can both follow `meta` without depending on
each other. The least the store has to enforce is that an output refers
only to outputs already published, in whatever order the builder
publishes them. A declared order is then a hint to the evaluator and the
scheduler about which outputs come early. Start with the line, since one
builder process mostly runs in sequence, and allow a partial order later.

The rules that make it sound:

- **A published stage is final.** Once the builder says stage k is done,
  it is made read-only and registered. The builder doesn't touch it again.
- **A stage references only earlier stages.** `meta` may not refer to
  `out`, which doesn't exist yet. The tuple's order makes that checkable
  at publish time by scanning references, as the daemon does at the end
  of a build today.
- **A later failure leaves earlier stages valid.** A published `meta` is a
  correct output on its own. The derivation counts as failed, its later
  outputs never appear, and a retry rebuilds only what's missing. With
  content addressing a stage's hash is known when it's published, which
  makes this easier, not harder.
- **It degrades to plain Nix.** On a stock daemon `__pipeline` is just an
  unknown attribute and the derivation builds as an ordinary multi-output
  one: correct, only not early. Nothing breaks for users without
  triskaidekaphile; with it, dependents start sooner.

How a builder says a stage is done: a file descriptor or a socket in the
sandbox (say `$NIX_PIPELINE_FD`) that it writes an output name to. For
Rust, a wrapper reads rustc's `--json=artifacts` lines and writes `meta`
when the `.rmeta` is written.

## The API: one declaration, a native build and a shim

A package declares its stages once. Which build runs is a backend
choice, and a dependent can't tell them apart: it writes `foo.meta` or
`foo.out` either way.

```nix
pipeline.mkDerivation {
  pname = "foo";
  # Portable form: one script per stage, run in order. carry names the
  # working state a stage hands to the next (empty when each script
  # starts from its inputs, as rustc's --emit=link does).
  stages = [
    { output = "meta"; build = "rustc --emit=metadata ..."; }
    { output = "out";  build = "rustc --emit=link ...";     }
  ];
  carry = [ ];
  # Optional single-pass form for the native backend: one script that
  # publishes every declared output, in order, as it finishes it.
  onePass = "rustc-pipelined --emit=metadata,link ...";
}
```

- **native:** one derivation, `outputs = [ "meta" "out" ]`,
  `__pipeline = true`. The builder runs `onePass`, or the stage scripts
  one after another, and runs `pipeline-publish OUTPUT` as each output
  is done. That writes to `$NIX_PIPELINE_FD`, and does nothing when the
  daemon gave the build no such fd. On a stock daemon this is a plain
  multi-output derivation: correct, every output at the end.
- **shim:** one derivation per stage, `foo-meta`, then `foo` with
  `foo-meta` as an input. Each stage copies in the previous stage's
  carry and runs its own script. Stages arrive early on any Nix. The
  cost is a copy of the carry per stage (across machines too), or, with
  no carry, rerunning what the earlier stages did.

The result is an attrset with one attribute per declared output in both
backends, so a dependent never names the backend. A stage can publish
only an output it declared, and the order of `stages` is the order the
reference check enforces.

The backend is one setting for the whole package set, like an overlay
option, and is never detected. Evaluation can't see the daemon that will
build, and the two backends give different `.drv` hashes, so detecting
it would make the same expression evaluate differently depending on the
machine evaluating it, and caches would miss between them.

## The contract (fixed 2026-12-13; the daemon patch, the library and tk build against it)

**Declaring.** A derivation is pipelined when its environment (or its
structured attrs' `__json`) has `__pipeline = true` (the string `"1"` in
a plain environment). Nothing else about it changes: it declares its
outputs as any multi-output derivation does.

**Builder to daemon.** A daemon that supports pipelining gives a
pipelined build an inherited, connected stream socket whose fd number is
in `$NIX_PIPELINE_FD`. To publish an output, the builder writes the
output's name and a newline and reads one line back:

- `ok` once the output is registered: it is in the store, read-only,
  its references scanned and its path valid. From then on the builder
  must not touch it, and with a sandbox it is no longer at its path
  inside the build.
- `error: <message>` when the daemon refuses, and the build then fails
  with that message. The daemon refuses an output that isn't declared,
  one already published, a path the builder hasn't written, and an
  output that references an output of the same derivation not yet
  published (a reference to itself is fine).

`pipeline-publish NAME` does that exchange, and does nothing when
`$NIX_PIPELINE_FD` is unset, so the same builder runs on a stock daemon.
An output that was never published is registered at the end as today.
If the build fails, every output published before the failure stays
valid; the rest never appear.

**Daemon to client.** A client that negotiates the protocol feature
`pipelined-outputs` (as it negotiates `stringly-results`, which this
needs) gets one `STDERR_RESULT_STRINGLY` field per published output,
during the build op's log stream, before the op's reply:

    key:   nix.build.output-published
    value: {"drvPath":"/nix/store/...-foo.drv","output":"meta","outPath":"/nix/store/...-foo-meta"}

A client that didn't negotiate it gets none, so an unpatched tk sees
today's behaviour. A `nix-daemon --stdio` proxy (ssh-ng) that is itself
patched negotiates the feature with the daemon behind it and forwards
the field. The final `nix.build.result` still lists every output.

Scope of the first version: input-addressed outputs on Linux builds. A
content-addressed or impure output named on the socket is refused with
an error, never silently deferred.

## What it needs from us

Registering one output while the builder still runs is something the
Nix daemon doesn't do. Two ways in:

1. **Two derivations per crate, now, with no daemon change.** `foo-meta`
   runs rustc with `--emit=metadata` only; `foo` depends on its
   dependencies' `-meta` outputs and builds the rlib; the final binary
   depends on the rlibs. Each crate's frontend then runs twice (more
   total CPU), in exchange for a critical path that is the metadata
   chain plus the longest codegen, not the sum of full builds.
   triskaidekaphile already orders by critical path, so it would run the
   `-meta` chain first and fill free cores with codegen. This is the
   cheap experiment: a `buildRustCrate` variant, measured against cargo
   and plain `buildRustCrate` on one real workspace.
2. **Pipeline derivations proper.** Our own build execution (sandbox,
   build user, output registration) or a patched daemon, so a stage can
   be published mid-build, and a scheduler that treats each stage as its
   own node: a job's `meta` completes, its dependents become ready, the
   job keeps running. No work is done twice. On a remote host the stage
   is copied to its consumers as soon as it's published.

Do 1 first: it says how much shorter the critical path gets on real crate
graphs. If that is large, 2 removes the duplicated frontend work, and the
same machinery serves every other staged build.

## Upstream state (checked 2026-12-13)

Nix already has half of this, and the other half is wanted:

- `builder-rpc-v0` (https://github.com/NixOS/nix/pull/15793, merged
  2026-07-21): a derivation that lists it in `requiredSystemFeatures`
  gets a restricted daemon socket and submits its outputs one by one
  with `nix store add` / `nix store submit-output`. Content-addressed
  only, and the builder needs Nix (or the daemon protocol) in its
  closure. Its manual entry names pipelining as the payoff: "Nix doesn't
  yet implement this, but it could and should." Determinate Nix 3.24.5,
  which luna and Callisto run, doesn't have it.
- https://github.com/NixOS/nix/issues/15810 (open): a builder-rpc with no
  client code in the closure, since stdenv's bootstrap can't depend on
  Nix. One candidate is a line protocol over a pipe
  (`echo submit-output /nix/store/...-hello out > $NIX_DAEMON_PIPE`),
  which is close to our `$NIX_PIPELINE_FD`.
- The Dynamic Derivations working group (RFC 92) on Discourse is where
  this is discussed.

So no new RFC: what upstream lacks is a scheduler that starts dependents
on early outputs, input-addressed early outputs, a bootstrap-free
builder side, and numbers. The route is #15810 and the working group,
with a working implementation and a measured crate graph, once we have
both. The contract above stays as is for our patched daemon; its line
protocol should move toward whatever #15810 settles on.

## Prior art to read before building

- cargo's pipelining (on by default since Rust 1.38) and the
  `--json=artifacts` notifications it uses.
- Nix's dynamic derivations (RFC 92) and recursive Nix: derivations that
  produce derivations, which is a different problem (graph shape known
  late), not early outputs.
- rules_rust's `pipelined_compilation` setting (Bazel) gives metadata its
  own action, which is option 1 in Bazel's terms. Check how Buck2's Rust
  rules do it too.
