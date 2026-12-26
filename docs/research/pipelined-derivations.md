# Pipelined derivations: starting dependents before a build ends

Research and design, 2026-12-11; API section 2026-12-13. The Nix-language
half ("What's built") and triskaidekaphile's side ("triskaidekaphile's
side") are built, and tested only against fake daemons and modelled
machines: no patched daemon exists yet. Nothing is timed.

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
  outputs = [ "rmeta" "out" ];   # meta first, then out
  requiredSystemFeatures = [ "builder-rpc-v0" ];
  # the builder runs `nix store submit-output "$rmeta" rmeta` once meta is written
  ...
}
# a dependent that compiles against foo needs only foo.rmeta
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
- **Stock Nix still builds the package.** The shim backend (one
  input-addressed derivation per stage) runs anywhere, so nothing breaks
  for users without a builder-rpc daemon or triskaidekaphile; with them,
  dependents start sooner and no work is done twice.

How a builder says a stage is done: it submits the output to the daemon
mid-build (upstream's `builder-rpc-v0`, see "The contract"). For Rust, a
wrapper reads rustc's `--json=artifacts` lines and submits `meta` when
the `.rmeta` is written.

## The API: one declaration, a native build and a shim

A package declares its stages once. Which build runs is a backend
choice, and a dependent can't tell them apart: it writes `foo.rmeta` or
`foo.out` either way.

```nix
pipeline.mkDerivation {
  pname = "foo";
  # Portable form: one script per stage, run in order. carry names the
  # working state a stage hands to the next (empty when each script
  # starts from its inputs, as rustc's --emit=link does).
  stages = [
    { output = "rmeta"; build = "rustc --emit=metadata ..."; }
    { output = "out";  build = "rustc --emit=link ...";     }
  ];
  carry = [ ];
  # Optional single-pass form for the native backend: one script that
  # publishes every declared output, in order, as it finishes it.
  onePass = "rustc-pipelined --emit=metadata,link ...";
}
```

- **native:** one input-addressed derivation with `builder-rpc-v0`,
  each output submitted with `nix store submit-output` as it is done
  (see "The contract"). It needs a daemon with `builder-rpc-v0` and our
  input-addressed extension; there is no stock-Nix fallback inside it,
  which is what the shim is for.
- **shim:** one derivation per stage, `foo-rmeta`, then `foo` with
  `foo-rmeta` as an input. Each stage copies in the previous stage's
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

## The contract (revised 2026-12-13: upstream's builder-rpc-v0 API, input-addressed)

Upstream Nix 2.36 lets a builder submit outputs mid-build
(`builder-rpc-v0`, see "Upstream state"), but only content-addressed
ones the builder first adds with `nix store add`. We use the same API,
`nix store submit-output PATH NAME` over the same restricted daemon
socket, and extend it to input-addressed outputs: the builder gets its
output paths in the environment as every derivation does (`$out`,
`$rmeta`), writes an output there and submits it in place. That keeps
dependents' `.drv`s ordinary (no content-addressed resolution in tk, no
`ca-derivations` on the daemons). We add the message that tells the
client, and the scheduler that acts on it.

**Declaring (native backend).** An input-addressed derivation with
`builder-rpc-v0` in `requiredSystemFeatures`. It declares its outputs
as any multi-output derivation does. Upstream withholds output paths
from builder-rpc derivations, since its outputs are content-addressed;
an input-addressed one gets them as usual.

**Builder to daemon.** To publish output `meta`, the builder finishes
writing `$rmeta` and runs `nix store submit-output "$rmeta" rmeta` (the
`nix` in its closure: our patched Determinate, or upstream 2.36 or
later). The daemon recognises the derivation's own output path, then
registers it in place: canonicalised, read-only, references scanned
against the inputs and the outputs already submitted, valid. The command
returns once that is done, and the builder must not touch the path
again. The daemon refuses an undeclared output, one already submitted, a
path not written, and an output that refers to a sibling output not yet
submitted (a reference to itself is fine). An output already valid (a
racing copy, a substitution) is accepted and the existing path kept.
Outputs not submitted are registered at the end as today. A refusal fails only the `submit-output` call, not the build: the library logs it and carries on, and the output is registered at the end, because publishing early is an optimisation and the happy path is what counts. Outputs
submitted before a failure stay valid. Content-addressed builder-rpc
derivations behave as upstream.

Pinned down by the daemon patch (nixconf `pipelined-outputs.patch`):

- `submit-output` is behind `dynamic-derivations` on both sides, as
  upstream has it: the builder's `nix` needs
  `--extra-experimental-features 'nix-command dynamic-derivations'`,
  and the daemon needs `dynamic-derivations` on (which is also what
  makes its store advertise `builder-rpc-v0`; nixconf adds the feature
  explicitly, since NixOS writes its own `system-features`). With
  `nix-command` alone the command fails before it reaches the daemon.
- The path given may be the output's path or the scratch path the
  builder sees in `$NAME` (hash rewriting outside a sandbox); anything
  else is refused.
- The daemon registers a copy, so the builder can still read what it
  submitted (inside a sandbox it keeps its own copy at the path), but a
  later write never reaches the store.
- Output checks (`allowedReferences` and friends) apply when the output
  is submitted, and may name outputs that come later.
- In a check or repair build (`--rebuild`, `--repair`) a submission is
  only recorded, and the output is compared or replaced at the end with
  the rest; no `nix.build.output-published` is sent then.

`pipeline-publish NAME` wraps `nix store submit-output "${!NAME}" NAME`.
A daemon without `builder-rpc-v0` advertises no such system feature and
won't take the derivation, so on stock Nix the package set uses the shim
backend (one derivation per stage), not the native one.

**Daemon to client.** A client that negotiates the worker protocol
feature `pipelined-outputs` (it needs `stringly-results`) gets one
`STDERR_RESULT_STRINGLY` field per submitted output, during the build
op's log stream, once the output is valid:

    key:   nix.build.output-published
    value: {"drvPath":"/nix/store/...-foo.drv","output":"rmeta","outPath":"/nix/store/...-foo-rmeta"}

A client that didn't negotiate it gets nothing new. A patched
`nix-daemon --stdio` proxy (ssh-ng) negotiates it upstream and forwards
the field. The final `nix.build.result` still lists every output.

## What's built (2026-12-13)

- `nix/pipeline`: `pipeline.mkDerivation` with both backends, exported as
  `lib.pipeline`, `lib.pipelineOverlay` and `overlays.pipeline-shim`, and
  `pipeline-publish`. The native backend takes `nix` as an argument (the
  patched one) and has no stock-daemon fallback, as the contract says.
  Flake checks build a three-stage toy both ways; the native one runs
  without builder-rpc-v0 against a fake `pipeline-publish` that refuses
  what the daemon will (`nix/pipeline/fake-daemon.nix`).
- `nix/pipeline/rust`: a fork of nixpkgs' `buildRustCrate` on it, which
  crate2nix's Cargo.nix takes as `buildRustCrateForPkgs`. A plain library
  crate has outputs `rmeta` and `out`; proc-macros, crates with binaries
  and other crate types link, so they are one stage.
- `lean` (2026-12-26): `pipeline.mkDerivation { lean.path = [ ... ]; }`
  builds without stdenv (`nix/pipeline/lean-builder.sh`). It unpacks `src`
  where stdenv would, then runs `configurePhase` and the stages with only
  `path` on PATH. Its other arguments can only be UPPER_CASE environment,
  so a hook meant for stdenv can't be silently dropped. The rust fork uses
  it for a library the caller marks `lean = true`, meaning its source has no
  build.rs. Such a library never runs a C compiler or linker. On an idle
  Callisto a trivial crate's stdenv derivation spends 0.22–0.41 s in
  setup.sh alone (about 14.5k bash statements over 22 inputs, mostly
  stdenv's default hooks), against 0.06 s of rustc. A bare derivation running
  the same rustc takes 0.09 s from start to stop. The checks compare the
  lean `.rmeta` and `.rlib` with stdenv's byte for byte. On this repo
  through chief-artificer's cargo backend (`bench/run.sh`, plain `nix build`
  on Callisto itself, 8 jobs × 8 cores, 3 interleaved rounds), 328 of the
  shim's 399 Rust derivations are lean:

  | | cold, wall s (mean of 3) | spread | CPU s |
  |---|---|---|---|
  | cargo (`buildRustPackage`) | 225.0 | 224.2–226.3 | 1,433 |
  | shim | 315.9 | 311.4–321.6 | 2,042 |
  | shim, lean | 294.1 | 291.4–295.8 | 1,901 |

  That's 22 s and 141 CPU-seconds less (7%). The rebuild after an edit
  stays at 79.6 s: only the root rebuilds, and it has a build.rs.
- `libFrom` (2026-12-26): a crate's binaries as their own unit. With
  `libFrom = <the crate's library unit>` (also in `dependencies`), the fork
  compiles no library and runs no build script. It takes the library unit's
  build-script output and OUT_DIR from its info directory, rewrites paths
  under the library's build directory to its own, and rebuilds the build
  vars from that output (`use_lib_build`). The binaries then see the same
  cfgs, rustc-env, link arguments and OUT_DIR as a build of both at once.
  The library compiles as soon as its dependencies' metadata is there, not
  at the end of the build behind every rlib.
- Build scripts as units of their own: tried and not kept (2026-12-26).
  Given `build`, the fork compiled and ran a crate's build script in a
  derivation that waited only for its build dependencies (and the build
  units of `links` dependencies, for DEP_*), as cargo's RunCustomBuild unit
  does, and the crate copied its results in (`use_lib_build`). That allowed
  libraries with a build script to build lean as well. On this repo through
  chief-artificer, 32 build units, 247 derivations against 215, 3
  interleaved rounds on an idle Callisto (8 threads):

  | | before, cold s | split, cold s |
  |---|---|---|
  | native, `nix build` | 251.4 | 252.8 |
  | shim, `nix build` | 290.7 (earlier run) | 290.8 |
  | native, tk | 262.8 | 265.6 |

  The root's build unit finished 4 s after tonic-prost, about when the
  root library would have reached its build script anyway: its build
  dependencies (prost-build, tonic-prost-build) are on the same busy
  machine, and the build is CPU-bound there, so starting work earlier
  doesn't finish it earlier. It may pay on a wider pool, where an idle
  machine is free to run it; measure there before bringing it back.
- `nix/crates`: this repo's crate graph through crate2nix, as plain
  `buildRustCrate`, the shim and the native backend; `bench/crates-*.nix`
  are the bench sets, with the cargo build as a fourth.

Three things the building turned up:

- **The output is `rmeta`, not `meta`.** stdenv gives every derivation a
  `meta` attribute (description, license), which shadows an output of
  that name: `foo.meta` is never the output. mkDerivation refuses `meta`
  and other attribute names as outputs.
- **The shim's metadata stage runs the whole rustc command and stops it at
  the .rmeta.** `rustc --emit=metadata` alone writes no MIR, so a dependent
  instantiating a generic or inline function fails ("missing optimized
  MIR"). And `--emit` is part of the crate hash: an rlib from
  `--emit=link` doesn't match an rmeta from `--emit=metadata,link`
  (E0460 at the final link). So both shim stages run the same
  `--emit=metadata,link --json=artifacts` command, the first killed when
  rustc reports the .rmeta, as rules_rust's `--rustc-quit-on-rmeta` does.
  The two runs' .rmeta files are byte-identical, and the shim-built
  graph links.
- **The last stage must be `out`.** stdenv needs an `out`, and as the
  default output it makes `${foo}` the whole result in both backends.

Untimed shape of the crate graph (salt `probe`, `bench/drv-depth.py`;
depth counts stages, each one build or one pipelined output, whatever it
costs):

| variant | derivations built | critical path |
|---|---|---|
| buildRustCrate | 204 | 18 whole crates |
| pipeline-shim | 389 | 20 stages: 16 rmeta, 4 whole |
| pipeline-native | 204 (185 pipelined) | 20 stages: 16 rmeta, 4 whole |

The chain is unicode-ident, proc-macro2, quote, syn, synstructure,
zerofrom-derive, then zerofrom through the icu crates, idna, url and
ureq to the root. Pipelined, the whole builds on it are the proc-macro
zerofrom-derive and synstructure, whose rlib it links, ureq, whose rlib the
root links, and the root; every other step is an rmeta stage. The cargo
build is one derivation.

## triskaidekaphile's side (built 2026-12-13)

Tested against a fake daemon (`src/worker/mod.rs`), a scripted world
(`src/drive/tests.rs`, scenario `pipelined`), the scheduler on its own
(`src/sched.rs`) and the simulator (`src/sim/world.rs`). Not run against
a daemon: the patch isn't there yet.

- **Worker.** The client offers `pipelined-outputs` with
  `stringly-results` (`Connection::pipelined` is true only when the daemon
  takes both). `stderr_loop` parses `nix.build.output-published` into
  `worker::Published` and hands it to the caller of `build_paths_with` as
  it arrives, before the op's reply. Over ssh-ng and a chroot store's
  `nix-daemon --stdio` the negotiation is with the patched proxy, which
  forwards the field. A grpc store needs nothing extra: nix-grpc-store
  tunnels the worker protocol's bytes to the daemon's socket, so the
  feature is negotiated with the daemon itself. A stock daemon on any of
  them sends nothing new, and tk behaves as before.
- **Nothing marks a derivation pipelined.** tk does not read
  `builder-rpc-v0` or any attribute to decide what may come early. Every
  input-addressed build may publish any output it declares
  (`pipeline::Declared`, up to 64 outputs), and what it does is learned from
  the messages and from history. A fixed-output fetch, a substitute and a
  prefetch have everything at the end.
- **Placement.** A native pipelined derivation has `builder-rpc-v0` in
  `requiredSystemFeatures`, and tk places it as it places a `kvm` build:
  only on an executor whose `system-features` (from `nix config show` on
  that machine, home included) has it (`Platform::can_build`). If none
  does, the job fails as `no executor that is up builds … with
  builder-rpc-v0`. A machine's description is remembered between runs and
  refreshed in the background (`executor::describe_in_background`), so the
  first run after a daemon gains the feature plans from the old
  description.
- **Edges.** A plan edge says what it reads (`plan::Dep`,
  `pipeline::Reads`): the outputs a consumer names of a build, or the
  whole of anything else.
- **Scheduler.** A running job's published outputs are in its state
  (`State::Running { published }`), and a failed job's in its outcome
  (`Outcome::Failed { kept }`). A job is ready once every edge has what it
  reads: the dependency finished, or published those outputs. A second
  run's publish of an output already published (a race or a hedge) counts
  once (`Publish::Again`). When a producer fails, jobs already started on
  its published outputs run on, jobs ready on them stay ready, and only
  jobs that needed more of it are skipped. When a run is put back
  (`requeue`), what it published is forgotten and jobs ready only on it
  wait again for the next run to publish it, because the store that holds
  it may be the one that went away.
- **Driver.** The world hands back `drive::Event::Published` as it comes
  (`World::next`). The path is marked held on the run's executor, so a
  dependent placed elsewhere stages it from there with the usual copy, and
  the placer's ship term costs the copy. A root output published away
  from home is copied home early. The record gets a `publish` event
  (`node`, `on`, `ticket`, `output`, `first`, `ready`).
- **History and the critical path.** When a run wins, the share of its
  build time (staging aside) at which it published each output is
  recorded per output under the job tiers without a host
  (`History::record_published`). An output no run published early has no
  share, and is taken to come at the end. `cost::ranks` costs an edge that
  reads only early outputs at that share of its producer
  (`cost::Publishing`), so the critical path through a crate graph is its
  metadata chain plus the last codegen.
- **Simulator.** A replayed build publishes each output at the share its
  history has (`model::Model::start_marked`). A DAG file can give a node
  outputs besides `out` (`attrs.NAME.outputs`) and an edge the outputs it
  reads (`reads.NAME.DEP`), and `Truth::given` builds a truth for a graph
  no set recorded. In `a_pipelined_crate_chain_is_predicted_from_when_each_crate_publishes`,
  three crates of 100 s in a chain with their metadata 40% in, plus a 10 s
  link, replay in 190 s against 310 s. That is the model's arithmetic on
  made-up times, not a measurement.

Not built yet:

- The run record's plan doesn't list a node's outputs or an edge's reads,
  so a recorded pipelined run can't yet be replayed from its record alone.
- A publish share is only updated by runs that publish early. A build that
  stops publishing an output early keeps its old share until history is
  cleared.
- A failed producer's kept outputs on a machine that is then lost are not
  reopened: a job that reads them fails staging, is requeued, and fails
  after `max_attempts`.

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
  which would let pipelined builds drop `nix` from their closure.
- The Dynamic Derivations working group (RFC 92) on Discourse is where
  this is discussed.

So no new RFC: what upstream lacks is a message telling the client an
output is ready, a scheduler that starts dependents on it, and numbers. The route is #15810 and the working group,
with a working implementation and a measured crate graph, once we have
both. The contract builds on builder-rpc-v0, so when #15810 settles, only
`pipeline-publish` changes.

## Prior art to read before building

- cargo's pipelining (on by default since Rust 1.38) and the
  `--json=artifacts` notifications it uses.
- Nix's dynamic derivations (RFC 92) and recursive Nix: derivations that
  produce derivations, which is a different problem (graph shape known
  late), not early outputs.
- rules_rust's `pipelined_compilation` setting (Bazel) gives metadata its
  own action, which is option 1 in Bazel's terms. Check how Buck2's Rust
  rules do it too.
