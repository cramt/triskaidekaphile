# What tk knows that ekabuild doesn't, and the reverse

Research, 2026-12-31. The basis for contributing tk's learnings to
[ekabuild](https://github.com/ekala-project/ekabuild) (MIT OR Apache-2.0)
instead of growing a daemon of tk's own.

Sources:

- **tk**: this repo at `8d53bd8`. Paths without a prefix are here.
- **ekabuild**: a clone at commit `65d2585`, read in place, nothing built
  or run. Paths are written `eka:crates/…` or `eka:docs/…`. Decision
  numbers (D22, D27, …) are from `eka:research/README.md`, which
  `eka:AGENTS.md:46` calls authoritative.

The beta rule (D39, `eka:AGENTS.md:20-29`): until ekabuildd has parity
with nix-daemon, only correctness work is accepted (conformance, byte
identity, durability, isolation, compatibility with real clients). Features,
benchmarks, tuning and default flips wait. The "Beta-OK?" column below
applies that rule.

A caveat that runs through the whole report. **tk's evidence is real but
small.** It comes from three machines at home (luna: 8 cores, spinning
disk shared with other work; Callisto: 4 cores/8 threads, SSD; saturn: 8
cores/16 threads, a desktop), mostly two at a time, a handful of rounds per
set. **ekabuild's evidence is large in count but synthetic.** Its placement
benches are VMs with 2 vCPUs running `sleep` builds over shaped links
(`eka:docs/m5-results.md:47-56`), and its estimate error was measured in its
own simulator with ±20% jitter (`eka:docs/concerns.md:186`, concern 180).
Neither side has measured the other's workload.

## Summary

| # | Item | tk | ekabuild | Verdict | Beta-OK? |
|---|---|---|---|---|---|
| 1 | Resource admission | Vector (cpu, memory, net slot, disk ops/s) per job; network and cpu lanes; memory never overcommitted | Token pool: slots + CPU tokens, no memory or disk dimension, `NIX_BUILD_CORES` = share at admission (D22, D27, D40c) | **Contribute** memory admission and a network lane for FODs; **discuss** D27's cores-as-limit | No (feature) |
| 2 | Priors for unknown jobs | Pessimistic per class, then a history's "typical build"; unknown build placed as 4 cores | 60 s `default_est`, else size prior | **Contribute** the typical-build prior and the 4-core placement size | No (tuning) |
| 3 | History keys | pname+shape, pname+role, shape; per-host raw records; peer lines | drv hash, family (pname+major), pname, size prior; no shape (concern 180 a) | **Contribute** shape and role keys; keep ekabuild's family key | No (feature) |
| 4 | What history records | wall, cpu (paired with its walls), memory peak, disk ops, crowding-corrected wall | Normalised wall only | **Contribute** cpu/memory/disk records and crowding correction | No |
| 5 | Machine speed | Probed each run; per-host records; log-line peer comparison | One EWMA ratio per executor, learned from builds (concern 180 b) | **Contribute** tk's finding that one ratio breaks; **discuss** probe vs learned | No |
| 6 | Placement cost | `wait + ship + run × risk − slack + harm`, crowding knee 1.5/physical core, doubt, overrun, head order | `max(W,S) + R + B + Π`, crowding only local, remote 1.0 (`eka:…/place/set.rs:742-746`) | **Contribute** crowding on remotes, slack, doubt; ekabuild's affinity and bounded-load terms are better than tk's | No |
| 7 | Load on shared machines | Sampler every 5 s; owner's cpu out of capacity; spare machines | None found | **Contribute** after beta | No |
| 8 | Critical-path order | HEFT upward rank, reservation, head order | DFS discovery order, as upstream (`eka:…/graph.rs:313-316`) | **Discuss**: tk's biggest single lever; ekabuild matches upstream on purpose | No |
| 9 | Races and hedges | Built and measured; sim says stragglers pay nothing, hedges pay on long builds | Built from tk's constants (`eka:…/place/hedge.rs:105-121`), default `off` | **Contribute** tk's sim numbers and the cancel-wedge finding | Wedge: yes (correctness of cancel on stock DetNix remotes) |
| 10 | Lost machines | Requeue, reopen lost outputs, 30 s notice, rejoin every 15 s | Circuit breaker, transient retries, lost holder rebuilt (`eka:docs/m6-results.md:11`) | **ekabuild already covers it**; tk's startup "don't wait for asleep machines" is the one gap | No |
| 11 | Measurement | cgroup cpu/memory.peak/io.stat locally; remote via nixconf nix-src patch in `nix.build.result` | Native cgroup cpu + `memory.peak` (`eka:…/ekabuild-build/src/cgroup.rs:24-63`), no `io.stat`; no `stringly-results` found | **Contribute** `io.stat`; **ekabuild makes tk's patch obsolete** for ekabuild builders | io.stat no; reading stock remotes' CPU maybe |
| 12 | Transport | `--option` over ssh, batched `AddMultipleToStore`, 6-handshake gate, grpc fixed windows | `--option` (`eka:…/remote/ssh.rs:32-34`), `AddMultipleToStore` (`eka:…/remote/stage.rs:9`), ControlMaster, grpc server on default windows | ssh/batching: **ekabuild already has it**; grpc windows: **contribute a test** | grpc: yes if it reproduces |
| 13 | Build while evaluating | `stream`: iets feeds drvs, tk plans and builds | None; the daemon sees `BuildPaths` after evaluation | **Discuss** (protocol design) | No |
| 14 | Planner's narinfo | Direct parallel lookups, 192 wide, misses for a minute | Upstream TTLs (1 h negative, `eka:…/narinfo_cache.rs:7`) | Differs; mostly tk-side | No |
| 15 | `allowSubstitutes = false` | A miss everywhere is not "nobody built it" | Upstream semantics (`eka:…/nodes.rs:1220`) | tk-side only | n/a |
| 16 | Pipelined derivations | Input-addressed `submit-output` + `nix.build.output-published`; daemon patch on Callisto | builder-rpc-v0 as upstream: CA, recorded, registered at the end (`eka:…/ekabuild-build/src/recursive.rs:192-215`) | **Discuss**; evidence thin | No |
| 17 | Simulator | Replays real rounds through the real driver; 2-4% of real rounds | `placesim`: synthetic workloads with the real cost function | **Contribute** record-and-replay | Maybe (test tooling) |
| 18 | Observability | OTLP traces + gauges, 500 run records, `top`/`ps` | `tracing`, `place.log`, `machines.json`, active builds with cgroup stats | **Contribute** after beta | No |
| 19 | NAR prefetch | Out-of-order download where `max(d,r)+u < r+max(d,u)` | Not found | **Probably obsolete** in ekabuild; discuss | No |
| 20 | RAM build dirs | Per-build tmpfs when history says it fits | One `build-dir` setting | **Contribute** after beta; evidence thin | No |
| 21 | Per-build substituter check | 1.1-1.4 s per build on DetNix; tk sends `substitute = false` | Not verified | **Check** in ekabuild | Maybe (it's upstream behaviour) |

---

## 1. Resource admission

**tk.** Every job has a charge `(cpu, memory, network slots, disk ops/s)`
and is admitted while every dimension has room (`src/cost.rs`,
`src/sched.rs`; `docs/explanation/scheduling.md`, "A resource vector per
job"). Substitutes and network-bound fetches go to a network lane with no
cpu; builds go to the cpu lane; a fetch measured at over half a core moves
to cpu (`src/cost.rs:206`). Only a cpu shortage reserves the cpu lane
(`2d453a8`). Memory is never overcommitted; cpu is, up to 1.5x what the
owner left (`docs/explanation/executors.md`, "Machines that do other
things"). The request is learned; the limit stays the machine:
`NIX_BUILD_CORES` is always the executor's core count, because "a request
learned while the build was capped could never grow past the cap"
(`scheduling.md`, "Request and limit").

Measured:

- A flat 2 GiB memory prior made memory, not cpu, the limit: `crane-utils`
  waited 49 s with cpu free behind twelve unpack builds
  (`docs/explanation/history.md`, "A flat memory prior").
- The disk dimension at 250 ops/s beat 1,000 and unlimited on the
  precompile bench: 154.0 s against 169.4 and 155.0, and without it the
  critical `llvm-lib` substitution slowed from 25-33 s to 41-60 s
  (`bench/results/2026-12-08-precompile-disk-sweep`; README "Precompile").
- One noisy I/O sample reserved the cpu lane and idled the cpu: unpack
  builds done at 174 s instead of 74 s (README; `2d453a8`).
- Charges summed to exactly the machine left cores idle: 4-5 builds where
  Nix ran 8, 1,598 s against 1,309 s; hence the 1.5x overcommit
  (`executors.md`).
- A build short of cpu now starts with what is free: luna alone went from
  3.6% slower than Nix to even (`local1`, `local2`; moby started at
  115-123 s against Nix's 38 s before, `docs/research/evaluator-protocol.md`,
  "End to end").

**ekabuild.** One token pool per executor: `slots` = `max-jobs`, `cpus` =
`build-cpus` (`eka:crates/ekabuild-sched/src/pool.rs:1-8`, D22). Admission
needs a free slot and one CPU token; a build gets
`min(want, max(1, free_cpu / (1 + still_waiting)))` tokens as its
`NIX_BUILD_CORES` (`pool.rs:15-23`, D27). Order is priority class with
aging, then per-request fair share, then rank, then FIFO (`pool.rs:39-46`,
D40c). There is no memory or disk dimension in the pool (no memory
mention in `pool.rs`); the research recommended "cgroup-v2 memory
admission" and "consumable resources" (`eka:research/README.md`
recommendation 12) and it is not built. Substitutions have their own cap,
`max-substitution-jobs` (`eka:crates/ekabuildd/src/build_ops.rs:637-643`).
I found no separate lane for FODs: `is_fod` is read only by eligibility
and the hedge's FOD cap (`eka:…/nodes.rs:1892,3196,3207`). A FOD seems to
take a build slot as upstream. Not verified beyond that grep.

**Verdict.**

- Memory admission: **contribute**. ekabuild's own research asked for it.
  tk's lesson is that the prior must follow the cpu request (1 GiB per
  core, at least 256 MiB, `docs/explanation/measurement.md`, "Priors"),
  and that memory is the one thing never to overcommit, since pool
  machines have no swap.
- A network lane for FODs: **contribute**. It is tk's founding idea
  (README "Why", point 1). tk has no isolated number for it alone; the
  precompile and deploy benches measure it mixed with everything else.
- D27 (cores = share at admission): **discuss**. It caps a build for its
  whole run at what was free when it started. tk found the opposite rule
  works: charge the learned average, let the build use the whole machine,
  and overcommit cpu to 1.5x. D27 is a parity choice too: upstream gives
  every build `cores`. A jobserver (D4 c, `pool.rs:22-23`) would make
  this moot.
- Disk ops/s: **after beta, weak case**. It mattered on a spinning disk
  shared with other work. On SSDs tk sets it to unlimited
  (`measurement.md`, "CPU, memory and disk, from a cgroup").

All of it is feature work. Not for the beta.

## 2. Priors for jobs with no history

**tk.** Priors are on the slow, large side (`measurement.md`, "Priors").
Two findings changed them:

- "Every core for 60 s" made a cold run build one parallel job at a time
  per machine. Once three builds of 10 s or more are measured, an unknown
  build is charged the history's median parallelism and wall time
  (`History::typical_build`, `9fd069e`).
- An unknown build is taken to use 4 cores *for placement* (its charge
  unchanged), and is not hedged onto a machine running another unknown
  build (`a80cfb3`). Cold, it won 3 of 3 rounds of `mixed-cold1`: 1,273.1 s
  against 1,560.1, 18.4% against 19.0% predicted (`41d671d`; README). In
  replays, 19 of 22 cold sets end sooner, and two sets where luna was
  slower than its probe end 11-18% later.

**ekabuild.** `default_est` = 60 s (`eka:…/place/cost.rs:124`), and a
size prior: median seconds per input byte of the last 256 sized runs, once
16 exist (`eka:…/place/estimate.rs:220-239`). It knows no parallelism, so
there is nothing to size an unknown build with.

**Verdict.** Contribute the typical-build prior once ekabuild records
parallelism (item 4). Tuning, after beta. The cold evidence is one set of 3
rounds on 2 machines, plus replays.

## 3. History keys

**tk** (`docs/explanation/measurement.md`, "The keys"; `src/store/shape.rs`,
`src/history.rs`):

1. **exact**: kind, system, pname and *shape*. The shape hashes the
   builder, its arguments, its environment and the kinds of input, with
   store paths, name, pname, version, long hashes and URL paths blanked.
2. **pname + role**: the role is the name with pname and version blanked
   and digits made `#`, so a `-vendor`, `-env` or `python3.14-` step keeps
   its own record (`16456d0`).
3. **shape** alone: a derivation built the same way as another.

Never the drv path: it changes with every edit beneath it, "so a history
keyed on it is empty exactly when it is wanted". Measured:

- All 133 crate unpack builds of the precompile bench share one shape, so
  a new crate starts from measured costs, not a 60 s prior (README).
- Roles: crane's vendor step had read as the Rust build's pname and was
  planned at 3,027 s; with roles a fresh mixed-1's critical path went from
  6,080 s to 5,127 s. Over 84,103 derivations in luna's store, 308 pname
  records were shared by more than one role (`measurement.md`).

**ekabuild** (`eka:…/place/estimate.rs:1-24`, concern 180 a): the drv
hash part, then the *family* (pname plus major version, `gcc-13`), then the
pname, each per system; the median of the newest 8/16/32 runs. "No shape
hash for unnamed drvs", though `eka:docs/m7-design.md:196` planned one.
Records go into store migration v6, bounded to 32 per `(system, pname)`.
Default `placement-estimates = off` (`eka:…/estimate.rs:29-37`; m7-design
§5.3).

**Where each measured its error.**

- tk, on real builds: the peer line's leave-one-out error 1.22x mean and
  1.51x at p90, against 1.29x and 1.75x for a single median ratio (256
  predictions, seven sets' histories). The crowding-corrected time cut the
  median error of crowded builds from 27% to 22% (37 builds,
  `docs/explanation/executors.md`, "Crowding"; `bf09a3e`). Per-host
  overrun at p90: luna 3.1x, saturn 2.2x.
- ekabuild: median error 7-16% in `placesim estimates` with "new drvs of
  the same families, ±20% jitter" (concern 180). That is the simulator
  checking its own jitter, not real builds. Its exit asked for ≤ 30%
  (`eka:docs/m7-design.md:199`).

**Verdict.**

- **Contribute** the shape key and the role. They are what makes a cold
  derivation start from data. ekabuild's family key is something tk
  lacks, and is cheap; keep it.
- The drv-hash key is harmless in ekabuild: it falls through to family.
  But tk's argument says it will rarely hit after an update.
- ekabuild keeps a median of recent runs; tk an EWMA with α = 0.5. No one
  has compared them. Don't argue it without data.
- Feature, after beta. Note that tk's shape hash has never been checked
  for false sharing beyond "acceptable for a prior" (`measurement.md`).

## 4. What history records

**tk.** Per job: wall, cpu, memory peak, disk ops and bytes, each with the
source that measured it (`src/worker/usage.rs`). Cpu is kept with the
walls of the runs that measured it (`history::Rate`), because a shared
record divided by every run's wall read cockatrice at 4.6 cores against
luna's own 3.9 (`measurement.md`). Runs with a RAM build dir keep their
memory peak apart (`Sample::ram`). Wall is learned uncrowded: wall over the
crowding the machine had, weighted by time (`drive::CrowdClock`,
`bf09a3e`). One I/O sample may move the learned rate by at most 4x
(`history.md`).

**ekabuild.** A `BuildRecord` is normalised wall time and the machine
(`eka:…/place/estimate.rs:100-118,272-285`). `took` runs from admission to
result, so a remote's staging counts as run time (concern 180 c). Nothing
about cpu, memory or crowding.

**Verdict.** Contribute. Without cpu per build there is no average
parallelism, and so no learned charge (item 1) and no crowding (item 6).
ekabuild already has the numbers: its cgroups read cpu and memory
(item 11). Feature, after beta.

## 5. Machine speed

**tk.** A speed probe each run: three runs of an awk loop, the fastest
counted. Learning speed from builds "never converged", because expected
times were mixes of earlier hosts' times; luna, pinned at 800 MHz,
probed 667 ms against Callisto's 225 ms while history showed them alike
(`measurement.md`). Then a probe was not enough either: luna probes 1.6x
faster than Callisto but builds on a busy spinning disk. So records are
kept per host, raw, and a host new to a package borrows a peer's record
through a line in log time over packages both built. A single median ratio
broke when saturn joined: small builds ran alike, big ones 2x apart
(`three1`; `ram2`, `ram3`, `peer1` NOTES).

**ekabuild.** `speed(e)` is an EWMA per executor of `reference / actual`,
the reference being the median of the same drv's (else family's) runs on
other executors. The local executor is the unit and never learns, because
without an anchor speeds drifted together in `placesim` (local reached
9.5). Ratios clamped to 0.1-10 (concern 180 b; `eka:…/estimate.rs:13-16,
183-201`).

**Verdict.** ekabuild's scalar ratio is the model tk measured breaking on
three machines. **Contribute** the finding and the per-host record with
peer lines. ekabuild's anchor (local never learns) is a good idea tk
doesn't have. Tuning, after beta.

## 6. Placement cost

**tk** (`src/place.rs`; `executors.md`, "The cost model"):

- `wait + ship + run × crowding`, then `max(0, wait + ship + run × risk −
  slack) + harm`, with `risk = overrun × doubt`.
- **Crowding**: 1 up to 1.5 charged cores per physical core, then in
  proportion. Fitted over 1,845 / 913 / 1,227 same-build pairs on luna /
  Callisto / saturn, 1.5 per physical core beat physical cores and threads
  on every machine, by 0.3-2.0% (`executors.md`). Threads had read saturn's
  19 builds on 8 cores as uncrowded (`three2`).
- **Slack**: a leaf finishing at 80 s instead of 40 costs nothing. Without
  it 19-22 builds piled on saturn while Callisto ran 0-2 (`three3`,
  `three4`).
- **Doubt** by source (own record 1, peer 1.5, shared or typical 2) and
  learned **overrun** (p80 per host): every bad pick of the three-machine
  sets was a machine that had never built a package winning by a few
  seconds, then taking 2-3x (`three5`; `cf08de1`).
- **Head order**: the first four ready jobs near the top rank are placed
  in the order whose last one ends soonest. From mixed2's six histories:
  median 1,049.6 s to 931.4, cockatrice on luna in 300 of 300 replays
  against 200. The confirming set could not tell the two apart
  (README; `scheduling.md`).
- **Staging fixed cost**, learned per host: median 0.20 s into Callisto
  (214 stagings, p90 1.09 s), 0.76 s into luna from saturn (32), against
  5 ms costed before (`cb6c08a`; `executors.md`).

**ekabuild** (`eka:…/place/cost.rs:242-301`; `eka:docs/m5-design.md`
§3.2-3.3):

- `T = max(W, S) + R + B + Π`. `S` is `c_fixed` (prior 0.3 s) + `c_path`
  (10 ms, 5 ms for ssh-ng batches) + bytes after dedup and compression
  over `bw_in`, + peer seconds. `R = est / speed × crowding`.
  `Π = (1/p_success − 1) × R` plus a bounded-load penalty (ε 0.25, λ 1).
- **Crowding is computed only for the local executor**, as used CPU tokens
  over `build-cpus`, at least 1; every remote gets 1.0
  (`eka:…/place/set.rs:742-746`).
- Near-ties within 5% go to a power-of-two choice by free slots, and must
  also be near in `max(W, S)` (M5 fix 2). A delay cap (concern 141).
  `should_move` stops re-placement thrash: 31,388 moves for 200 builds
  before (`eka:docs/m5-results.md`, "Fixes").
- `B` (copy-back) is always 0: "not tracked yet" (`set.rs:771-773`).
- Chunk-level affinity (M6c, `choose_guarded`) and lazy copy-back (D8).

**Verdict.**

- **ekabuild is better** at data placement: inventory, chunk affinity,
  peer-to-peer fetches, bounded load, re-placement hysteresis. tk has none
  of the chunk work, and its own docs say affinity was not where its wins
  came from (`eka:research/orchestrator.md:42`).
- **tk is better** at run time: crowding on every machine with the 1.5
  knee, slack, doubt, overrun. **Contribute** these, starting with
  crowding on remotes (it needs item 4's cpu records and item 7's load).
- ekabuild's `p_success` term has no tk counterpart. Keep it.
- All tuning, after beta.

## 7. Load on machines that do other things

**tk.** A sampler on every machine whose builds run in
`nix-daemon.service` reports, every 5 s, the owner's cpu, the daemon's
builds' cpu and available memory (`src/load.rs`). A build machine's
capacity is what the owner left over 15 s, times 1.5. Before it, luna "had
room" for eleven builds on top of its services: libffi, expected at 557 s,
took 3,082 s, and Callisto sat idle for 48 of 51 minutes (`executors.md`).
Spare machines (`--spare`) lend only what the owner doesn't use, minus a
core and 2 GiB, get work last, and the owner can say no
(`triskaidekaphile nah`). The sampler holds a sleep inhibitor
(nixconf `2f9ac8e8` lets wheel take it over ssh).

**ekabuild.** I found no remote load signal in `ekabuild-sched` (no PSI or
load reads; grep for `pressure`, `load` in `place/machine.rs`). Builder
capacity is the machine line's `maxJobs`. Peers and leases (M6b) are its
model for lending; DRF reservations (M7d) share a builder between
orchestrators, not with an owner.

**Verdict.** Contribute after beta. This is a feature for the home-pool
case, which ekabuild's VMs don't have. tk's evidence is from luna (a busy
home server) and saturn (a desktop at its login screen).

## 8. Critical-path order

**tk.** HEFT upward rank: duration plus the largest rank of anything that
needs it; ready jobs go highest first; a cpu job that doesn't fit reserves
the cpu lane; "feed idle cpu" puts a build's last missing input ahead
while under half the cpu is used, but never ahead of the critical path
(`scheduling.md`; `6539503`, `b1101b4`). Ranks are recomputed after every
build. The whole closure is planned before the first job.

**ekabuild.** `rank` is a node's position in a depth-first walk from the
request: "upstream's worker starts goals in this order, so admission
follows it" (`eka:crates/ekabuild-sched/src/graph.rs:313-316,953-970`).
The hedge's "critical path" is the running frontier's longest remaining
estimate, since "the scheduler knows no downstream work per job"
(`eka:…/place/hedge.rs:17-22`).

**Verdict.** **Needs a discussion.** This is the gap with the most at stake
and the least isolated evidence. tk never measured critical-path order
alone against discovery order; its wins mix it with everything else. The
two big-build sets (`mixed2`: Nix 2,038.8 s, tk 1,085.7) were decided by
*where* the long builds went, which rank decides first. ekabuild discovers
goals lazily, like upstream, so an upward rank needs the closure known
ahead. That is a design change, not a tuning flag. After beta.

## 9. Races and hedges

**tk.** Stragglers (twice expected and 30 s more) get a second run if it
would finish in under half the remaining time; the head of the critical
path (within 3% of the top rank) is hedged if the second machine takes at
most 1.5x; an idle machine races without the margin; a losing run is
cancelled by dropping its connection (`executors.md`, "Machines slower
than they look"; `e5ebdd5`). A machine whose builds use at least a core
apiece is computing, so its long unknown build is costed at its size so
far: saturn's four races onto luna and Callisto had all lost after copying
100 MB.

What tk's simulator then found (`docs/research/simulator.md`, "Question 2",
250 and 150 paired replays):

- Straggler races pay nothing: off moves both sets -1.4% to +0.4%.
- All second runs together pay 10-12% on mixed-1 (the long builds), +3.2%
  or -1.2% on wide-today1.
- Loosening thresholds costs 5-9% on wide-today1.
- Knee 1 without the hedge was the best variant on three of four columns
  (-3.4%, -2.9%, -4.7%, +0.2%). The default stayed at 1.5, because the
  set's rounds started from different histories (README).

**A correctness finding.** Cancelling by connection drop can wedge a
Determinate Nix 3.24.5 daemon: its `killUser` child takes the
file-transfer mutex in a fork callback; two workers on luna held their
build uid, output lock and active-builds entry for 20 hours. Builds with
`substitute = false` have not wedged since, unproven (`executors.md`, "A
cancelled build can wedge its daemon"). Not reported upstream.

**ekabuild.** M7e (`eka:docs/m7-design.md` §6; `eka:…/place/hedge.rs`)
took tk's constants as they are: `straggler_factor` 2, slack 30 s, gain
0.5, critical window 3%, slowdown 1.5 (`hedge.rs:105-121`). It adds what
tk lacks: hedges only on idle capacity, cancelled once a real build waits
(D22), at most 10% of fleet slots, FODs as stragglers only, no hedge of
`--check`/`--repair`/`__impure`/`no-hedge`, and a 10 s reconnect cost for
stock ssh-ng builders. Default `off` (D39).

**Verdict.**

- **ekabuild's safety rules are better.** Drop nothing of tk's for them,
  but tk could adopt "cancel when a real build waits".
- **Contribute** tk's simulator finding that stragglers paid nothing on
  two machines. The evidence is two sets, so offer it as data, not as a
  default.
- **Contribute the wedge as a correctness concern now.** ekabuild cancels
  stock ssh-ng builders by closing the session (m7-design §6). Against a
  Determinate 3.24.5 builder that can leave a build uid and output lock
  held. It only fires with `speculative` on, but the same cancel happens
  on every timeout and client interrupt. Ask whether ekabuild's own
  cancel path (cgroup.kill, pidfd reaping, research recommendation 14)
  avoids the analogous bug. It should, since it doesn't fork in the
  daemon. Not verified.

## 10. Lost machines

**tk** (`executors.md`, "Machines that come and go"): a broken connection
puts the job back (at most 3 times); a probe marks a silent machine away;
finished jobs whose outputs lived only there run again; an away machine is
asked every 15 s and joins mid-run (it joined at 18.6 s and ran 6 of 24
jobs in a test). ssh `ServerAliveInterval` 10 s × 3. At start, a machine
described before is planned for from memory and not waited on: 3.9 s
before the first job became none (`machines/` state). In the simulator,
losing Callisto never failed a job; Nix without a keepalive took about 2
hours longer (`simulator.md`, "Question 3").

**ekabuild.** Circuit breaker with backoff 15 s-600 s, quarantine after a
failed import, `remote-transient-retries` 2 (`eka:…/place/cost.rs:28-45`),
`p_success` in `Π`, lost holders rebuilt (`eka:…/executor.rs:296`,
`eka:docs/m6-results.md:11`), and VM tests for a killed `nix-store
--serve`, a crash, and links dropped mid-stage and mid-copy-back
(`eka:docs/m5-results.md`, `vm-remote-faults`). ssh keepalive 15 s × 3
(`eka:…/remote/ssh.rs:9`).

**Verdict.** **ekabuild already covers this**, with better tests than tk.
Drop tk's version when tk moves onto ekabuild. The one gap is startup for
machines that are usually asleep (laptops, desktops), which a daemon-wide
scheduler can solve differently (it lives longer than a tk run). Not a
beta item.

## 11. Measurement

**tk** (`measurement.md`):

- Local chroot stores: a cgroup per `nix-daemon --stdio` child, reading
  `cpu.stat`, `memory.peak` (reset through its fd, recorded as the rise)
  and `io.stat` (`src/worker/cgroup.rs`).
- The system daemon and remotes: the CPU in Determinate's logged
  `nix.build.result` via the `stringly-results` feature, because Nix 2.35
  leaves the 1.37 reply fields empty (`DerivationTrampolineGoal`;
  `d0851ea`). Measured 89.8 s over ssh, 90.1 s over grpc, 81.7 s on the
  socket for a 4-core 20 s build.
- Memory and disk remotely need a patch to Nix's `getCgroupStats`, carried
  on nixconf's nix-src pin, adding `memoryPeak` and `blockIo` to the
  result (`441ed26`). The daemon must have enabled those controllers:
  luna's hadn't after a restart with old workers in its cgroup.
- Caveats found: `io.stat` misses writes still dirty at the end;
  writeback lands in the next job's window (288 ops one run, 3,159 the
  next); both count tmpfs pages as memory.

**ekabuild.** Native per-build cgroups with `cpu.stat` user/system and
`memory.peak` (`eka:crates/ekabuild-build/src/cgroup.rs:24-63,292-301`),
exposed in `QueryActiveBuilds` as `cpuUser`, `cpuSystem`, `memoryPeak`
(`eka:crates/ekabuildd/src/build_ops.rs:2068-2072`), and lease CPU in its
wire protocol (`eka:…/lease/wire.rs:126`). No `io.stat`. No
`stringly-results` anywhere in the crates (grep), so it neither reads
Determinate remotes' logged CPU nor emits `nix.build.result`.

**Verdict.**

- **ekabuild makes tk's nix-src patch obsolete** for any builder that
  runs ekabuildd. Keep the patch only for stock remotes.
- **Contribute** `io.stat` (cheap, same cgroup) once there is a consumer.
- **Contribute** "record cpu and memory into history" (item 4).
- Reading `nix.build.result` from Determinate remotes is a compatibility
  question. D1 accepts Determinate extensions on merit. Probably feature,
  after beta.

## 12. Transport

| Lesson | tk evidence | ekabuild | Verdict |
|---|---|---|---|
| A user's `nix-daemon --stdio` keeps `SetOptions`; pass `--option builders ''` etc. on its command line | saturn and luna offloaded a leaf back and forth until killed (`7ca6a8e`; README) | Does it: `--option NAME VALUE` with `builders ""` and `substitute` (`eka:…/remote/ssh.rs:32-34,224-226,329`); its research cites tk (`eka:research/orchestrator.md:157-160,464`) | **Already there** |
| One `AddMultipleToStore` per holder, pipelined path infos | 756 paths (81 MB) in 7.9 s against 24.0 s one by one (`cce7b84`) | One `AddMultipleToStore` per run (`eka:…/remote/stage.rs:9,583`); CAS staging for ekabuildd remotes | **Already there**, plus CAS |
| sshd `MaxStartups` drops past 10 unauthenticated; gate handshakes | ~20 connections at t=0 lost saturn for 3 of 5 rounds (`6cdce19`, `815727e`) | `ControlMaster=auto` with a per-host `ControlPath` (`ssh.rs:11,483-484`), lazy connections, up to `maxJobs` + 2 transfer + control (`eka:…/remote/pool.rs:1-14`) | Mostly covered. Several first connects before a master exists may still each handshake. **Not verified**; worth a test with `maxJobs` ≥ 10 |
| grpc: h2 ≥ 0.4.16 sends GOAWAY `too_many_data_frames` once small DATA frames outweigh half the window; use fixed 64 MiB / 16 MiB windows | 4 × 300k-line builds on Callisto each lost 3 times, 0 with fixed windows, copies unchanged (200 MB in 15.5 s) (`7a336fa`; `docs/explanation/grpc.md`, "Wide, fixed windows") | Serves `NixRemote` with tonic defaults (`eka:crates/ekabuildd/src/grpc/mod.rs:249-255`), h2 0.4.20 (`eka:Cargo.lock`) | **Contribute a test.** The trip is on the side receiving many small frames; for logs that is the client, so ekabuild's server may be fine and its clients (iets, tk) are the ones to configure. Not verified which side trips for `Connect` traffic. Correctness if it reproduces |
| Builds with `substitute = false` when the plan already asked | 1.1-1.4 s per build of sequential lookups on DetNix (`5807254`; `docs/research/build-overheads.md` §2) | Passes `substitute` on the remote command line (`ssh.rs:33`) | Already there for remotes; see item 21 for local |

## 13. Building while the evaluator evaluates

**tk.** `triskaidekaphile stream` reads one JSON line per derivation from
the evaluator (iets with `IETS_DRV_FEED`, a local patch), plans nothing
until a root wants it, and starts what is sure to be needed before
evaluation ends (`src/stream.rs`;
`docs/research/evaluator-protocol.md`). Measured on real deploys
(README table):

- `update-10` (disk trimmed, 4 rounds): stream 52.1 s, Nix 62.4, batch
  82.8. `update-9`: stream 63.8, Nix 59.0. Over those 8 rounds, 58.0 s
  against 60.7: "ahead, not by much, and the two sets differ by more than
  that".
- Earlier sets on an untrimmed SSD spread 183.6-415.7 s; the disk decided
  them, not the scheduler.
- e2e on one machine: the changed package started 2-5 s sooner than with
  Nix, but the run lost on admission (moby held for 80 s, since fixed).

**ekabuild.** Nothing like it. The daemon sees `BuildPaths` after the
client evaluates. M7f is about the evaluator's *upload* cost (`AddTrees`,
`NixRemote`; `eka:docs/m7-design.md` §7), and the `NixRemote` `Scheduler`
service is `UNIMPLEMENTED` (`eka:crates/ekabuildd/src/grpc/mod.rs:19-20`).
Outreach on protocol proposals is a pending decision (D5 in m7-design,
D36).

**Verdict.** **Discuss.** It needs a protocol (a feed op, or the
`Scheduler` service). The evidence for its worth is thin: one clear win
set and one loss, all substitution-heavy. Feature, after beta.

## 14. The planner's narinfo lookups

**tk.** Asks HTTP caches itself, all at once by priority, kept-alive:
planning the wide bench's misses went from 7.9-8.7 s through the daemon to
2.2-3.9 s (`docs/explanation/history.md`, "Asking the substituters at plan
time"). 192 in flight, not 64: a cold plan of 602 paths over 10 caches,
18.1 s → 13.1 s (`ffc82f0`). A miss is trusted for a minute, not an hour:
an hour-old miss turned a deploy's substitutes into 1,372 planned builds
right after CI pushed (`scheduling.md`; `05e7a1b`).

**ekabuild.** Upstream TTLs: negative 1 h, positive per upstream
(`eka:crates/ekabuild-subst/src/narinfo_cache.rs:7`). Its research asked
for parallel substituter queries (recommendation 17). Whether lookups are
parallel across caches today: **not verified**.

**Verdict.** Differs, and mostly tk-side. ekabuild should keep upstream's
TTL default for parity; the setting is the user's. The parallel-lookup
numbers are worth handing over when ekabuild does recommendation 17.

## 15. `allowSubstitutes = false`

**tk.** A derivation missing from every cache is not new: setup hooks and
config files never substitute, and CI pushes runtime closures, not
build-time inputs. The "new over new" inference was unsound and was
removed (`evaluator-protocol.md`, "What was wrong with the stream
planner"; `05e7a1b`).

**ekabuild.** Upstream semantics with `always-allow-substitutes`
(`eka:crates/ekabuild-sched/src/nodes.rs:1220`). It makes no inference of
the kind tk did.

**Verdict.** tk-side lesson only. Nothing to contribute.

## 16. Pipelined derivations

**tk.** A contract on top of upstream's builder-rpc-v0: an input-addressed
derivation submits an output in place with `nix store submit-output`; the
daemon registers it mid-build and, to a client that negotiated
`pipelined-outputs` (needs `stringly-results`), sends
`nix.build.output-published` (`docs/research/pipelined-derivations.md`,
"The contract"; `abf84ce`). tk starts dependents on published outputs
(`src/pipeline.rs`). The daemon patch is nixconf's
`pipelined-outputs.patch` (`pipelined-derivations.md`); which hosts run it
is not verified here. Numbers on this repo's own crate graph,
Callisto, cold, 3 rounds: native 251.4 s, through tk 262.8, cargo in one
derivation 223-225 s (`pipelined-derivations.md`). So per-crate
derivations, pipelined, still lose to cargo on one machine. Build scripts
as their own units: no gain, not kept (`ffb1735`).

**ekabuild.** builder-rpc-v0 sockets served by the session code over a
restricted view (`eka:crates/ekabuildd/src/recursive.rs:1-20`).
`submit_output` follows upstream: opaque paths only, each output once,
*recorded* (`eka:crates/ekabuild-build/src/recursive.rs:192-215`), and
registered with the rest at the end. No early registration, no
notification.

**Verdict.** **Discuss.** ekabuild owns registration, so it is the natural
place for this, without a patched C++ daemon. But it diverges from
upstream (IA outputs, mid-build validity), and tk's numbers don't yet show
a win over cargo. Feature, well after beta. Upstream route is
NixOS/nix#15810 (`pipelined-derivations.md`, "Upstream state").

## 17. Simulator

**tk.** `triskaidekaphile sim SET` replays a bench set's rounds through the
real driver (`drive::Core` behind a `World`, time only from
`World::now`) against modelled machines, with `--set knob=value`,
`--lose E`, and a Nix baseline model (`docs/research/simulator.md`;
`6de7180`). Validation: mixed2's rounds within 2.1-4.1%, first admissions
matching the record decision for decision; wide-today1's median round
2.5% off, worst 9.7%; mixed-cold1's first admissions 13 of 13 (README).
Every policy question since then went through it.

**ekabuild.** `ekabuild-placesim` (`eka:crates/ekabuild-bench/src/placesim.rs:1-24`):
`log` summarises `place` lines; `sweep`, `estimates`, `fairshare`,
`affinity`, `hedge` simulate synthetic workloads with the real `cost` and
`choose`. It missed things the VMs then found: re-placement churn (M5 fix
1), DRF weights inverted under 60 s estimates (concern 241), late-binding
collapse (concern 242), idle slots (concern 243; `eka:docs/m7-design.md`
§5.3). It has no replay: "`place` lines carry no drv names/durations to
learn from" (concern 180, "Not done").

**Verdict.** **Contribute** the record-and-replay idea: a decision log with
drv names, estimates and actual durations, and a replay through the real
scheduler, not just the cost function. tk's run record v2
(`simulator.md`, "Run record v2"; `src/record.rs`) is the template. It is
test tooling, so it may be acceptable during the beta if framed as
testing scheduler correctness. That is the maintainer's call.

## 18. Observability

**tk.** Each run sends a trace (`TkRun`, a span per job with where it ran,
expected and actual time, staging, cpu and memory) and gauges
(`tk_run_*`) over OTLP/HTTP to the local collector, and keeps the last 500
runs as JSON (`src/telemetry.rs`; `fe618be`; README "What each run
reports"). `top` and `ps` show the fleet live from `QueryActiveBuilds` and
`/proc` (`18e72cc`). A build with no live process for a minute is marked
wedged.

**ekabuild.** `tracing` with a `place` target, `place.log` decision lines
with every term, `remote/machines.json` counters (imports, CAS paths),
`QueryActiveBuilds` with cgroup stats (`build_ops.rs:2068-2072`). The
research asked for an OpenTelemetry subset (recommendation 19). I found no
OTel exporter in `ekabuildd/Cargo.toml` (only `tracing`,
`tracing-subscriber`). Not verified beyond that.

**Verdict.** Contribute after beta. ekabuild's `place … T= [W= S= R= …]`
lines are tk's idea already (`eka:research/orchestrator.md:422`). tk's
`top` could be pointed at ekabuildd as is, since it reads
`QueryActiveBuilds`.

## 19. NAR prefetch

**tk.** Downloads a NAR out of reference order into a local `file://`
cache when `max(d, r) + u < r + max(d, u)` (`src/prefetch.rs`,
`plan::worth_prefetching`; `2febf8e`). The rule exists because Determinate's
import unpacks only after the download, while its streamed substitution
overlaps the two, and a prefetched NAR is written twice. Measured: worth
13 s on precompile (155.0 vs 168.3 s); on a real deploy the rule's choice
318 s against 431 (none) and 479 (all) (`update-4`; `scheduling.md`).
`stream` never prefetches.

**ekabuild.** Its substitution ingests a NAR while it arrives and
registers on commit (`eka:crates/ekabuildd/src/subst.rs:11-18`). I found no
out-of-order prefetch. Whether its scheduler substitutes references first,
as upstream, is not verified.

**Verdict.** **Probably obsolete inside ekabuild.** The double write and the
reference-order constraint are artefacts of driving a stock daemon from
outside. A daemon that owns ingest can fetch out of order and register in
order without writing twice. Discuss with the maintainer whether that
already holds; tk's numbers are the case for it. Feature, after beta.

## 20. RAM build dirs

**tk.** Under load from other sessions on luna's spinning disk, a tmpfs
build dir made configure-heavy builds about 2.4x faster, for Nix too
(`ram1`). On a quiet luna, no difference (per-build ratio 0.967,
`wide-today1`). tk gives a build its machine's tmpfs at
`/nix/var/nix/builds-ram` only when history says the scratch fits (its RAM
peak plus a quarter, or twice its disk peak the first time), only if the
tmpfs and memory have room at launch, and falls back to disk for good on
that host if the RAM run fails (`src/scratch.rs`; `ec4f0b9`;
`scheduling.md`). The override needs a trusted client, since `build-dir`
is restricted.

**ekabuild.** One `build-dir`, default `<state-dir>/builds`
(`eka:crates/ekabuild-build/src/local.rs:204-205`).

**Verdict.** Contribute after beta, as a per-build choice the scheduler
makes. Evidence thin: one machine, one load condition, never benched with
the per-build rule itself (README: "No bench set has measured that yet"
for the rule before `wide-today1`). Needs item 4's memory records.

## 21. Other build overheads

From `docs/research/build-overheads.md` (2026-12-10, mostly traced, not
benched):

- **The substituter check before each build** (§2): Determinate asks the
  substituters one after another before building, 1.1-1.4 s per build
  for tk's clients (traces from Tempo: 24, 79, 28 builds on luna, saturn,
  Callisto), 10 ms for `nix build`, whose `queryMissing` warms the cache.
  ekabuild's equivalent path is not verified. Worth checking: if ekabuild
  mirrors upstream's sequential loop, a client that plans its own
  substitutions (iets, tk) pays it per build. This is upstream behaviour,
  so changing it is a feature, but documenting it is cheap.
- **`build-poll-interval = 5`** (§5): about 2.5 s per wait in Nix's build
  pool. Not applicable to an async daemon.
- **Disk maintenance** (§4, and the deploy sets): a weekly-trimmed 85%-full
  SSD made deploys 5-6x slower; a store delete on btrfs kept I/O pressure
  at 25-55% for minutes. Bench hygiene for anyone benchmarking ekabuild
  on real machines, not a code change.
- **Retbleed IBRS on Callisto** (§3), sandbox setup (§8), registration
  (§7): host tweaks or tens of milliseconds. Not ekabuild's business.

---

## Contribute first

### Now (correctness, acceptable under D39)

1. **The Determinate cancel wedge.** File it as a concern: closing a
   stock ssh-ng session to cancel a build can leave a Determinate 3.24.5
   worker holding its build uid and output lock for hours
   (`docs/explanation/executors.md`). It bears on ekabuild's cancel of
   stock remotes on timeout, interrupt and (later) hedges. Include the
   reproduction conditions tk knows (concurrent file transfer in the
   daemon at fork time) and what is unproven.
2. **A grpc chatty-log test.** Port `bench/grpc-chatty.sh` as a test of
   ekabuildd's `NixRemote` front-end: 4 builds of 300k log lines through
   `Connect`. If a GOAWAY shows up on either side, it is a compatibility
   bug with real clients. If not, close the question.
3. **An ssh handshake burst test.** First contact with a stock builder
   with `maxJobs` ≥ 10 and sshd's default `MaxStartups`. If it drops
   connections before the ControlMaster is up, the builder gets
   quarantined for no reason. tk lost a machine for the run this way.
4. **Decision-log replay as test tooling** (item 17), if the maintainer
   accepts it as testing. It would have caught concerns 241-243 before the
   VMs did.

### After beta (features and tuning), ranked by expected gain

1. **Record cpu and memory per build into history** (item 4). Cheap,
   ekabuild already measures both. Everything below depends on it.
2. **Shape and role history keys** (item 3). Makes cold derivations start
   from data. Real evidence: the role fix's 6,080 → 5,127 s critical path,
   the 133-crate cohort.
3. **Memory admission and a network lane for FODs** (item 1). ekabuild's
   own research asked for the first.
4. **Crowding on remotes, slack, doubt and overrun** (item 6), with the
   1.5-per-physical-core knee and its fit.
5. **Per-host records and peer lines instead of one speed ratio** (item
   5). Bring the `three1` failure as the argument.
6. **Critical-path order** (item 8). Biggest potential lever, biggest
   design change, least isolated evidence. Open as a discussion first.
7. **Typical-build prior and unknown builds placed as 4 cores** (item 2).
8. **Load sampling and spare machines** (item 7), for home pools.
9. **Hedging data** (item 9): tk's simulator result that stragglers paid
   nothing, before anyone flips `speculative` on.
10. **`io.stat`, RAM build dirs, OTel export, the stream feed, pipelined
    outputs** (items 11, 20, 18, 13, 16), each with its thin evidence
    stated.

### What tk drops once it runs on ekabuild

- Staging, lazy copy-back, lost-machine handling and lost-holder rebuilds
  (items 10, 12): ekabuild's are tested more broadly.
- The nix-src `memoryPeak`/`blockIo` patch, for ekabuildd builders
  (item 11).
- NAR prefetch, if ekabuild's ingest can fetch out of reference order
  (item 19).
- The ssh `--option` workaround and `AddMultipleToStore` batching: already
  in ekabuild.

## Questions for ekabuild's maintainer

1. Is a scheduler-only decision-log replay (item 17) acceptable during the
   beta as test tooling, or does it wait with M7d?
2. D27 sets `NIX_BUILD_CORES` to a share of free CPU at admission. Is that
   a parity choice you'd keep, or would a learned request with the
   machine as limit (tk's rule, item 1) be welcome after beta?
3. Admission follows upstream's DFS discovery order on purpose. Is an
   upward-rank order (item 8) in scope after beta, given it needs the
   closure planned ahead?
4. Is the missing shape key (concern 180 a) a decision or a gap? tk's
   `src/store/shape.rs` is the reference.
5. Does ekabuild's substitution need references valid before it downloads
   a path, or can it fetch out of order and register in order (item 19)?
6. Which side would you expect to trip h2's `too_many_data_frames` on
   `NixRemote` `Connect`, and do you want the chatty-log test (now item 2)?
7. Are home pools with machines that do other things (item 7) a target,
   or are peers and leases the intended model for lent machines?
8. Would you take tk's real-hardware numbers (two or three home machines,
   few rounds) as evidence for defaults, or only as input to your own VM
   benches?
