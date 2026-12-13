# A replay simulator

*2026-12-12, design. Steps 1-7 are in `src/`: "Run record v2" and the "As built" sections say where they differ from it. Step 7's predictions, written before their bench sets ran, are under "Predictions".*

This design runs the real scheduling code against a virtual clock and
modelled machines, from recorded runs, in seconds. The bench then only has
to confirm what the simulator predicts, not find it.

## Why the bench can't carry this

The bench measures one run at a time on luna, which is shared with other
work. To separate a 5% change from run-to-run spread at the usual 80% power,
each variant needs `2 (1.96 + 0.84)² CV² / 0.05²` runs:

| set | triskaidekaphile rounds | CV | runs per variant | wall time per variant |
|---|---|---|---|---|
| `full2` | 101.3–106.6 s | 2.8% | 5 | 9 min |
| `mixed-1` | 1,998–2,196 s | 4.9% | 15 | 9 h |
| `two1` | 158.6–219.3 s | 14.7% | 135 | 7 h |
| `three5` | 98.5–167.3 s | 29.1% | 530 | 24 h |
| `update-8` | 183.6–415.7 s | 55% | about 1,900 | not possible |

Sets are three to five rounds. `update-8` to `update-9` shows that the disk's
state alone moved a whole set by 5-6x (`docs/explanation/bench.md`). Only
`full2`-like sets can settle a 5% question. The sets that matter for the
project's purpose (a few big builds, a flaky pool) are the ones that can't.

## What the simulator is

The simulator is one binary, `triskaidekaphile sim`. It takes a run record,
the plan, the history as it was before the run, the executors' profiles and
the timeline of what happened to the machines. It drives the same decision
code `build` uses against a `SimWorld`. The output is a run record in the
same format as a real run, so `bench/summary.sh`, the plotting and the
comparison scripts read both. A run is deterministic for a seed. Noise is
sampled from a seeded RNG, so a policy is compared over 50 seeds × N
recorded runs, not over 3 rounds.

## What is recorded today

A job in `--trace` (`TraceEntry`, `src/run.rs:31`) and in
`~/.local/state/triskaidekaphile/runs/*.json` (`telemetry::keep`,
`src/telemetry.rs:100`) has its name, pname, class, executor, start, end,
staging time, cpu (home only), charge, expected time, `raced` and
`cancelled`. Against what a replay needs:

| needed | today | where |
|---|---|---|
| plan nodes and edges | names only, no node id, no deps, no `.drv` path | `TraceEntry` |
| history before the run | end of set only; `pool.sh:50` deletes it before the warm-up | `bench/results/*/history.json` |
| executor profile (cores, physical cores, speed, role, slots, disk) | log header only, not in JSON | `rN-*.log`, line 1-3 |
| machine load readings (`load::Reading`) | not recorded | `load::Watch` |
| decisions (place terms, race, hedge, withdraw, lose, join, requeue) | stderr, and `place` lines only without `--quiet` | `rN-*.log` |
| feed growth times (`stream`) | not recorded | `run.rs:651` |
| remote cpu | `null` on every ssh executor | `cpu_s` |
| Nix per-build start and end | order and machine only, no times | `rN-nix-*.log` |

The probed speed differs between runs of the same set, so it is an input
and not a constant. Across one set luna read 0.54, 0.60 and 0.64, and
Callisto 0.68 to 0.95 across the sets of 10-11 December. History can't be
recovered by replaying the `record_*` calls either: they need each job's
start and end crowding (`Live::crowd`, `run.rs:318`) and the speed, and the
trace has neither.

### The DAG of an existing bench set can be recovered

Every bench expression is pinned (`bench/wide.nix` pins nixpkgs by hash,
`bench/mixed.nix` pins my-nixpkgs by commit), and the salt changes hashes,
not shape. `bench/sim/dag_from_expr.py` instantiates the expression with two
salts. What differs between the two closures is the salted derivations, and
their input edges, followed through the unsalted (already valid) ones, are
the plan's edges. Each name is then matched to a name in the trace:

```
$ bench/sim/dag_from_expr.py bench/wide.nix bench/results/2026-12-10-wide-two1/r4-triskaidekaphile-pool.json
{ "nodes": 27, "in_trace_not_in_dag": [], "in_dag_not_in_trace": [],
  "edges": { "gnugrep-3.12": ["pcre2-10.49"], "libarchive-3.8.10": [...3],
             "libmpc-1.4.1": [...2], "libxslt-1.1.45": [...], "lua-5.4.9": ["readline-8.3p3"],
             "mpfr-4.2.2": ["gmp-with-cxx-6.3.0"], "readline-8.3p3": ["ncurses-6.6"],
             "triskaidekaphile-wide": [...26] } }
```

This gives 27 of 27 nodes with no unmatched names, on `full2` r1 and r3 and
`two1` r4. The pool sets ran builds only (the warm-up made everything else
valid), so for `wide-*` and `mixed-1` the matched builds are the whole
plan. `mixed-1` is 12 independent builds plus the root.

This does not work for:

- `precompile-*` and `update-*`: their plans are mostly substitutes, whose
  edges are narinfo references against a store state that no longer exists.
- live runs: nixconf evaluations are not salted, the derivations are gone,
  and the record has no `.drv` paths.

So existing pool sets are replayed from re-instantiation. Everything after
needs the plan in the record.

### Run record v2

*Implemented in `src/record.rs`.* The record goes in the existing
`runs/*.json` as new top-level keys, which old readers ignore. `--trace`
was a bare array of jobs, so it is now the same object, and its jobs are
under `jobs`: `bench/summary.sh`, `dag_from_expr.py` and
`fit_contention.py` read both forms.

```jsonc
{
  "version": 2,
  "plan": {
    "nodes": [ { "id": 0, "class": "build", "name": "ncurses-6.6", "pname": "ncurses", "role": null,
                 "drv": "/nix/store/…-ncurses-6.6.drv", "shape": "…", "system": "x86_64-linux",
                 "features": [], "parallel": true, "prefer_local": false,
                 "deps": [12, 40], "download_bytes": 0, "nar_bytes": 0, "file_bytes": 0,
                 "need": { "paths": 412, "bytes": 18350080, "unknown": 3 } } ],
    "roots": [26], "already_valid": 4802
  },
  "executors": [ { "name": "daemon", "host": "local", "cap": { "cpu_milli": 8000, … },
                   "physical_cores": 4, "speed": 0.55, "role": "dedicated",
                   "systems": […], "features": […], "reached": true, "watched": true } ],
  "history_sha256": "…",          // the history file as the run read it
  "events": [                      // every decision, in order, with its time
    { "t": 0.0,  "kind": "place", "node": 5, "on": 1, "terms": [ { "on": 0, "wait": 0.0, "ship": 0.0, "run": 1109.8, "harm": 0.0, "slack": 0.0, "risk": 2.0, "fits": true }, … ] },
    { "t": 0.0,  "kind": "start", "node": 5, "on": 1, "ticket": 0, "raced": false, "cores": 8,
      "est": { "duration": 1832.1, "cpu_milli": 3920, "mem_mb": 2048, "lane": "cpu", "source": "here:pname" } },
    { "t": 78.5, "kind": "race", "node": 9, "on": 1, "hedge": false, "best_left": 47.0, "here": 21.3 },
    { "t": 5.0,  "kind": "reading", "on": 1, "owner_cpu_milli": 310, "build_cpu_milli": 7400, "build_mem_mb": 11000, "nah": false },
    { "t": 0.2,  "kind": "join", "on": 2, "came_back": false }, { "t": 812.0, "kind": "lose", "on": 2, "reopened": [3, 7] },
    { "t": 31.0, "kind": "growth", "first": 120, "nodes": 14 }, { "t": 40.2, "kind": "unwanted", "nodes": 2 },
    { "t": 90.1, "kind": "ended", "node": 9, "on": 1, "ticket": 12, "ended": "ok" },
    { "t": 90.1, "kind": "stop", "node": 9, "on": 0, "ticket": 4, "winner": 1 },
    { "t": 90.1, "kind": "done", "node": 9, "ok": true }
    // also: nowhere, withdraw (its owner said no), requeue
  ],
  "jobs": [ { …TraceEntry…, "node": 5, "ticket": 17, "on": 1, "crowd_start": 1.0, "crowd_end": 1.25,
              "lane": "cpu", "source": "here:pname", "copied_bytes": 0 } ]
}
```

Where this differs from the first sketch:

- `place` is logged only for a placement that runs (the round's admissions
  and network work, which has no terms); a job that waits is placed again
  every round, and logging those would swamp the record.
- A run's end (`ended`: ok, failed, lost, cancelled, dropped) is separate
  from its job's (`done`), since a raced job has several runs and one end.
- `need` is `null` on a run with one executor, which never works it out.
- There is no `substituted_bytes`: staging counts the paths an executor
  substituted for itself, not their bytes.

A sampler reads every 5 s, and a reading is logged only when it differs
from the last one for that executor: at most 720 lines an hour per watched
machine.

The history file is not embedded in the record. It is 110 KiB on a 27-build
set, and `runs/` keeps 500 runs. The record carries its digest instead:

- The bench copies the file before each run
  (`$out/$tag-$variant.history.json`). This is a `bench/pool.sh` and
  `bench/update.sh` change, two lines each.
- Live runs keep the last 50 snapshots under `runs/history/<sha256>.json`.

## The seam

### What `Driver::run` mixes today

`Driver::run` (`src/run.rs:576-1385`, 810 lines) is one loop. Each pass
does the following:

| lines | what | decision or effect |
|---|---|---|
| 593-600 | executors planned from memory start away | decision on `e.answered()` |
| 624-634, 697-707, 731-739 | survey what each store holds | effect (`survey`, `run.rs:534`) |
| 651-716 | take the evaluator's growths, re-estimate, `sched.grow` | decision on a channel |
| 721-751 | join machines that answered | decision on `e.answered()`, `e.look_for()` |
| 754-758 | capacity from the load sampler | decision on `e.capacity()` (`load::capacity`, `src/load.rs:180`, is pure) |
| 763-798 | withdraw runs from a machine whose owner said no | decision on `e.owner_says_no()`, effect `cancel.fire()` |
| 809-833 | stragglers and the critical path's head | decision |
| 834-881 | build the `Placer` | decision |
| 882-904 | admit; fail what no machine can build | decision (`Scheduler::admit`, `src/sched.rs:252`) |
| 910-967 | races and hedges | decision |
| 968-1086 | options, `Live`, spawn: stage then `BuildPathsWithResults` | effect |
| 1087-1105 | wait on the completion channel, or a 5 s / 50 ms tick | effect (clock) |
| 1106-1157 | a run ends: drop, cancel the losers, `find_lost` + `lose` | decision, with `find_lost` (`run.rs:98`) probing |
| 1158-1180 | requeue a lost job, `MAX_ATTEMPTS` | decision |
| 1184-1319 | history, holdings, early copy home | decision (record) + effect (copy) |
| 1358-1365 | `sched.complete`, re-estimate, re-rank | decision |
| 1369-1375 | copy the roots home | effect |

`sched.rs` and `cost.rs` already have no IO. `place.rs` has none either,
but it takes `&[Executor]` (`src/place.rs:173`), the live handle with its
transport, connection pool and sampler. It only reads `host`, `speed`,
`physical_cores`, `platform` and `is_spare()`. `sched.rs:641` already has a
`simulate` for the scheduler core, but it uses `first_fit` and leaves out
placement, races, losses and learning. It is the drift this design avoids.

### The split

There are two changes, in this order.

**1. `executor::Profile`.** This is what a machine is, as plain data:
`name`, `host`, `cap`, `physical_cores`, `platform`, `speed`, `role`.
`Executor` (`src/executor.rs:17`) holds a `Profile` plus what is live:
`transport`, `watch`, `reached`, the pool, the gate and the look.
`Placer::executors` becomes `&[Profile]`, and so do `place::crowding`,
`per_path` and `link_prior` (`place.rs:34-93`). There are 107 field reads
to change across `place.rs` (27), `run.rs` (43), `main.rs` (28),
`stream.rs` (6) and `stage.rs` (3), all mechanical (`e.host` becomes
`e.profile.host`). `cost::Seat` (`src/cost.rs:142`) stays. It is the
estimate's view and is built from a `Profile`.

**2. `drive::Core` and `drive::World`.** This is a new module,
`src/drive.rs`. `Core` owns everything `Driver::run` keeps across passes:
`Scheduler`, `estimates`, `attempts`, `running` (the placer's ends),
`live` (each run's ticket, executor, start and crowd, without its `Cancel`),
`next_ticket`, `needs`, `Holdings` and the `Report`. It borrows
`&mut Plan`, the derivations, `&mut History` and `&[Profile]`. Its two
entry points hold the loop body as it is today:

```rust
impl Core<'_> {
    /// One pass: growths, joins, capacity, withdrawals, admission, races.
    /// Ends with every launch and cancel handed to `world`.
    pub fn round(&mut self, world: &mut dyn World);
    /// A run ended: drop, win, requeue or fail; record; re-rank.
    pub fn finish(&mut self, done: Done, world: &mut dyn World);
    pub fn finished(&self) -> bool;
    pub fn report(self) -> Report;
}

/// Everything the decisions ask of the outside, and everything they do to it.
pub trait World {
    fn now(&self) -> Duration;
    /// The machine answered since last asked (`Executor::answered`); asks again if not.
    fn answered(&mut self, e: ExecutorId) -> Option<Answer>;
    /// Recent load readings, for `load::capacity`; None where unwatched.
    fn readings(&self, e: ExecutorId) -> Option<&VecDeque<load::Reading>>;
    /// Which of these up executors no longer answer (`find_lost`).
    fn probe(&mut self, up: &[ExecutorId]) -> Vec<ExecutorId>;
    /// What each store holds of `paths`, into `holdings` (`survey`).
    fn survey(&mut self, on: &[ExecutorId], paths: &BTreeSet<StorePath>, holdings: &mut Holdings);
    fn went_away(&mut self, e: ExecutorId);
    /// Stage, then run; a `Done` comes back through the caller's loop.
    fn launch(&mut self, l: Launch);
    fn cancel(&mut self, ticket: u64);
    /// Copy outputs home early (`goes_home`); failure is not the run's.
    fn copy_home(&mut self, outs: BTreeSet<StorePath>);
    /// More of the plan from the evaluator, if any came.
    fn growth(&mut self) -> Option<Growth>;
}
```

`Launch` is the `(Admission, raced, Options, need, request)` that is built
today at `run.rs:972-1048`. `Done` and `JobError` (`run.rs:197-223`) become
public, with `ended` and `started` as `Duration`s from `world.now()`.
`owner_says_no` is `readings().back().nah`, which is what
`Watch::says_no` (`src/load.rs:331`) already reads. Building `Options` stays
in the core, because what a build is told (`cores`, `substitute = false`) is
a decision.

`RealWorld` holds what `Driver::run` keeps for effects: the executors, the
`thread::scope`, the channel, each live run's `Cancel`, `t0`, the
`Prefetching` and the `Sources`. Its loop becomes:

```rust
thread::scope(|s| {
    let mut world = RealWorld::new(s, executors, local, …);
    while !core.finished() {
        core.round(&mut world);
        match world.next_done(tick) { Some(d) => core.finish(d, &mut world), None => continue }
    }
});
```

`SimWorld` implements the same trait over a virtual clock (an event queue
keyed `(Duration, seq)`) and the executor model below. Its loop is the same
three lines, except that `next_done` pops the next event and moves the clock
to it, ticking every 5 s as the real loop does.

Three rules keep the shared code deterministic:

- No `HashMap` or `HashSet` on the decision path. Today there are none in
  `sched.rs`, `place.rs`, `cost.rs`, `history.rs`, `stage.rs` or `run.rs`.
- Time comes only from `world.now()`. Today `Instant` appears on the
  decision path only as `run.rs:636` (`t0`). `stage.rs` keeps its
  `Instant`s, because staging is the world's.
- `Holdings` stays behind a `Mutex`, which the real world's job threads
  need and which costs the sim nothing. The sim world's staging marks
  holdings as `stage::stage` does.

Not chosen:

- An event/command inversion, where the core returns
  `Vec<Command>` and takes `Event`s, with no trait. It is cleaner to test,
  but `find_lost` runs inside completion handling, before the requeue
  (`run.rs:1168-1176`). As commands, that becomes a round trip that defers
  the requeue to a later event and changes the order of decisions. The
  extraction would then not be a move, and a move is what makes "no
  behaviour change" checkable.
- A second driver written for the sim. It is what `sched.rs:641` is, and it
  has already drifted. It has no placement, races or learning.

### As built (steps 2 and 3)

The split went in as designed, with these differences:

- `Profile` has `name`, `host`, `cap`, `physical_cores`, `platform`,
  `speed` and `role`, and `seat()` gives the estimates' `cost::Seat`. The
  placer, `crowding`, `per_path` and `link_prior` take it. 71 field reads
  became `e.profile.*`, rewritten by a script from rustc's error columns;
  `place.rs`'s tests build `Profile`s with no transport.
- `World` has more methods than sketched, each the one call the loop made:
  `start` (time zero comes after the first survey, as `t0` did), `reached`
  and `watched` (read once, at the start, and by the "nothing runs" check),
  `look_for` apart from `answered` (setup asks without looking again),
  `feed` returning `Feed::{Growth, Empty, Ended}` in place of `growth`,
  `copy_roots_home`, `next_done` (since 2026-12-13 `next`, which hands
  back a run's end or an output it published before it ended:
  docs/research/pipelined-derivations.md), and `settle`. `settle` joins every job
  thread before the roots are copied home, which `thread::scope` did when
  it ended; without it the copy could overlap a cancelled run still
  cutting its connection.
- `readings` returns the deque by value: the sampler's is behind a mutex.
  `load::capacity` and the owner's no are read from it in the core, so
  `Executor::capacity`, `owner_says_no` and `Watch::capacity` are gone.
- `Holdings` is not owned by `Core`. It is a `&Mutex<Holdings>` that the
  core and the world both borrow, since the real world's job threads hold
  it for the length of the thread scope.
- The caller's loop has a fourth call, `Core::tick`, which is the
  "admitted nothing and nothing runs" check and the 5 s / 50 ms choice.

`Core`'s methods open by binding its fields to the names the loop's locals
had, so each body is the loop's text moved; where the loop assigned a
local (`total += …`, `estimates = …`) the method assigns through the field.

The move was checked in two commits. The first left the loop as one
function in `drive.rs` and only swapped its effects for `world.*` calls,
then recorded, through a scripted world, the decisions of five `sched.rs`
test plans (`src/drive/tests.rs`, `tests/data/drive/`). The second split
that function into `Core`, and the recorded logs did not change. Moving
`HEDGE_SHARE`, `RACE_MARGIN`, `TICK` or the crowding history learns from
each changes them, so the test does see the decisions.

On the real pool the first round cannot be byte-identical from run to run,
whatever the code: a fresh salt reorders the drv paths, so builds tied on
rank (all of `wide`'s are "typical" against the live history) are admitted
in a different order, and the first load reading, which covers the
planning just before, moved home's room by up to 0.7 cores between runs.
With the same history and frozen machine descriptions, wide runs before
the `Profile` split, after it, and after the move all placed and started
the same three jobs with the same terms to 0.1 s when home's owner read
1.16-1.22 cores; one that read 1.65 charged its second build 3 cores
instead of 4 and held the third back, as `load::capacity` gives. The
gate 2 replay (step 5) is what makes this check exact.

### Size


| change | moved | edited | new |
|---|---|---|---|
| `Profile` split | 0 | about 110 field reads, 5 files | about 40 lines |
| `drive::Core` + `World` | about 560 lines out of `run.rs` | about 60 call sites to `world.*` | about 150 lines (trait, `Launch`, `RealWorld` glue) |
| record v2 | 0 | `run.rs` launch and finish, `telemetry.rs:100` | about 200 lines |
| `SimWorld`, executor model, truth table, Nix policy, `sim` command | 0 | 0 | about 1,500 lines + tests |

The changes to existing files are about 900 lines, nearly all moved or
renamed. `run.rs` drops to about 350 lines: `RealWorld`, `build`,
`build_on`, `Cancel` and `survey`. *As built it went from 1,397 lines to
471: `RealWorld` is about 200 of them, one method per `World` call, and
`Driver::run`, which builds it, 55. `drive.rs` (1,585 lines) is the moved
code with about 150 lines of trait and types and about 150 of `Core`
plumbing.*

### What depends on the work in flight

Two other agents are changing `src/history.rs`, `src/cost.rs`,
`src/worker/*` and the record call sites in `run.rs` (1184-1283). The
extraction comes after both land:

- The core's `finish` contains those `record_*` call sites. Moving them
  while they change would merge in conflict twice. The extraction is a move
  of whatever they leave.
- `cost::estimate_all` and `cost::ranks` are called from the core
  (`run.rs:683-686`, `1363-1364`) and from `SimWorld` setup. The sim uses
  whatever signature they leave. If `Seat` gains fields, `Profile` supplies
  them.
- `worker/*`: if remote cpu becomes measured (today `cpu_s` is `null` on
  every ssh executor), the executor model gets each build's parallelism on
  every host instead of only on luna. The model below works without it.
- `70666d4` (an ssh host's cpu request comes from a host that measured it)
  changes the charges that mixed-1's replay will see. That is question 1
  below.

## The executor model

The simulator keeps two things separate:

- the **truth**, which is how long a job really takes on a host. It is
  fitted from recorded runs and never shown to the scheduler.
- the **beliefs**, which are `History`, read and written by the shared
  decision code exactly as in a real run.

A model whose truth came from the scheduler's own cost model would only
validate itself.

### Which contention model

`bench/sim/fit_contention.py` holds out one run of each set at a time. It
fits each build's solo time on each host from the set's other runs, then
predicts the held-out time as `solo × max(1, load / physical cores)`, with
load measured four ways over the build's life in the held-out trace:

```
$ cd bench/results && ../sim/fit_contention.py '2026-12-1*-wide-*' 2026-12-10-wide-two1 2026-12-11-mixed-1
```

| load counted as | 16 wide sets (1,757 builds) | `two1` (147) | `mixed-1` (38) |
|---|---|---|---|
| nothing (no contention) | median 1.09x, p90 1.48x | 1.17x, 1.88x | 1.31x, 3.33x |
| runs overlapping | 1.07x, 1.38x | 1.08x, 1.56x | 1.23x, 3.61x |
| their cpu charges (`place::crowding`'s input) | 1.10x, 1.46x | 1.22x, 1.80x | 1.53x, 4.30x |
| **their measured parallelism** (`cpu_s / wall` on luna, 1.0 unknown) | **1.06x, 1.28x** | **1.09x, 1.49x** | **1.18x, 3.96x** |

Error is `max(predicted / real, real / predicted)`. Parallelism-weighted
processor sharing is best on every group of wide sets. Charges are worse
than counting nothing, because on ssh executors every charge was a flat 1.0
core (the bug `70666d4` fixed). The scheduler's own crowding therefore read
the wrong thing on remote hosts, and this is evidence of that, apart from
the simulator.

### The model

For each executor:

- **CPU.** This is processor sharing over physical cores. Each run `r` on
  host `h` has a solo duration `D(r, h)` and a parallelism `p(r)`. With
  `L = Σ p(r)` over the runs on `h` (losing race copies included, until
  cancelled), plus the owner's load `o_h(t)`, every run there advances at
  `1 / max(1, L / P_h)` of solo speed. Rates change only at run starts and
  ends and at readings, so the clock jumps between events exactly with no
  time step.
- **Truth table `D(r, h)`.** This is the median solo time from the recorded
  runs, excluding the run being replayed when validating. For a `(job, host)`
  never recorded, it is a per-host-pair log-linear fit over jobs both hosts
  built (`log D_b = a + b log D_a`). `three1` found that one ratio does not
  hold: small builds run alike on luna and saturn, and big ones at half the
  speed. The fit is the world's and has nothing to do with
  `History::compare`.
- **`p(r)`.** This is `cpu_s / wall` from home's cgroup records, the median
  over the set, and 1.0 when a job never ran at home. Remote measurements
  replace it when `worker/*` provides them.
- **Staging.** This is the placer's own formula
  (`per_path × copies + bytes / link`, `place.rs:229-252`) with the link
  rate from the recorded `copy:<host>` history. In the pool sets staging is
  0.0-1.9 s a job, so a cruder model would do. Using the same formula means
  the placer's estimate and the world's truth differ only by the link
  rates, which are recorded.
- **Load readings.** Every 5 s, `SimWorld` produces a `load::Reading` per
  watched executor: `owner_cpu_milli` from the recorded readings (or a
  scenario), `build_cpu_milli = 1000 × min(L, threads)`, and `nah` from the
  scenario. `load::capacity` (`src/load.rs:180`) turns readings into
  capacity unchanged. This loop matters: on a watched machine, the room the
  scheduler sees includes what its builds really use, so the model's
  parallelism feeds back into admission as it does for real.
- **Races and cancels.** Both copies load their hosts. A cancel takes
  effect at the winner's end plus the recorded cancel latency (in mixed-1,
  under 2 ms, `2020.333` against `2020.335`).
- **Machines leaving and joining.** This is a timeline from the record
  (`lose` and `join` events) or from a scenario. When a machine leaves at
  `t`, its runs end `Lost` at `t + d`, where `d` is the connection break
  (an ssh read error, recorded as the `LOST` line's time against the
  machine's last reading). `probe` then reports it lost, and its holdings
  are forgotten (`Holdings::forget`). A joining machine answers `answered()`
  at its scripted time. Its first `survey` sees what it held before.
- **Noise.** A multiplicative lognormal factor per run, with σ fitted to the
  held-out residuals of the parallelism model (median 1.06x on the wide
  sets puts σ near 0.09) and drawn from a ChaCha RNG seeded per (seed, run,
  ticket). It is deterministic per seed, and a copy started later doesn't
  change any other run's draw.

Substitution and disk are left out of version 1. The pool sets have no
substitutes after their warm-up, and the update and precompile sets are
bound by luna's root SSD and spinning disk (`update-8` against `update-9`).
A disk model is phase 2: a shared byte rate per host with its own processor
sharing, fed by the cgroup `io_bytes` the local records already have.

### As built (step 4)

The model is in `src/sim/`: `set.rs` reads a set's rounds, `truth.rs`
fits the solo times, `model.rs` is the processor sharing on a clock that
jumps from event to event, and `open.rs` replays a round with every
decision forced. The model sees no owner load on version 1 records: they
have no readings, so whatever the owner used is folded into the fitted solo
times.

- A version 1 round's executors come from its log's header lines. Before
  physical cores were probed (`roots1`, `crowd2`, `three1`, `three2`) the
  header read `8 cores at speed 0.54`; those take half the threads, which is
  what luna, Callisto and saturn have.
- `dag_from_expr.py` now also writes each node's `preferLocalBuild`,
  `enableParallelBuilding` and required features (from structured attrs
  where a derivation has them). Its output for both bench expressions is
  kept in `bench/sim/dags/`, so no replay needs `nix-instantiate`.
- Staging takes the recorded median for the job on that host, else the
  host's median. Version 1 records have no input sizes, so the placer's
  byte formula has nothing to work with.

Gate 1 (`sim::gates::gate1_holds`, a `cargo test`) over the same rounds
and builds as the fit script, warm-ups included:

| group | builds | median | p90 | bound | fit script (static) |
|---|---|---|---|---|---|
| wide, 13 sets with rounds | 1,757 | 1.063x | 1.294x | 1.10x, 1.35x | 1.06x, 1.28x |
| `two1` | 147 | 1.097x | 1.522x | 1.12x, 1.60x | 1.09x, 1.49x |
| `mixed-1`, cockatrice and rhystic-tracker | 7 | 1.024x | | 1.10x | |

The "16 wide sets" above were the glob's directories. Three of them
(`local1`, `local2`, `poll1`) have no pool rounds. `mixed-1` has 7 long
builds, not 8: r1's rhystic-tracker on luna is the only time it ran there,
so with r1 held out nothing predicts it. The event loop is a little worse
at p90 than the script's static fit. A build that is predicted late stays
on its machine longer, which loads the builds beside it, so its error
spreads to them.

### What it will not reproduce

- `two1`'s ncurses on Callisto ran 2-3x its estimate with at most 7 builds
  beside it (`two1/NOTES.md`). Load does not explain it (p90 1.49x on
  `two1`). The truth table records it as Callisto's ncurses time, and the
  replay reproduces it only because it happened. It does not appear in a
  counterfactual that moves ncurses elsewhere.
- `mixed-1`'s tail (p90 near 4x on 38 builds). The Go and npm builds there
  have nothing from Callisto's cgroups, and their parallelism defaults to
  1.0. Version 1 gates mixed-1 on makespan and on the two long builds only.

## Validation

There are three gates, in order. A gate failing stops the work after it.
Each number is chosen from what the recorded data shows the model can reach,
with margin, not from what would be convenient.

**Gate 1: the executor model, open loop.** The recorded placements and start
times are forced in, and the sim predicts each build's end. Leave one run
out, as in the spike.

| sets | median error | p90 error |
|---|---|---|
| wide (`roots1` to `full2`, 16 sets) | ≤ 1.10x | ≤ 1.35x |
| `two1` | ≤ 1.12x | ≤ 1.60x |
| `mixed-1`, cockatrice and rhystic-tracker only | ≤ 1.10x | (n = 8) |

The spike already reaches 1.06/1.28 and 1.09/1.49 in Python. The Rust model
has to match it, and it has to do so through the real event loop.

**Gate 2: the shared code, closed loop.** The real decisions are made from
each recorded run's inputs: its plan, the history before it, its profiles
and its readings.

- *The first round, exactly.* With the same inputs at `t = 0`, the sim's
  first `admit` produces the same placements and the same `place` terms, to
  the printed 0.1 s, as the recorded log. This holds for every run of
  `mixed-1`, `two1`, `full1`, `full2` and `three6`. It is a property of
  sharing the code and needs no model. Any mismatch is a bug in the seam or
  in the record.
- *Makespan.* Over 50 seeds per run, `|median(sim) − real| / real ≤ 10%`
  for each set's median run, and no single run off by more than 25%. The
  real round falls within the sim's 5th to 95th percentile for at least 80%
  of rounds. `mixed-1` is tighter, at ≤ 5% on the median: its makespan is two
  builds, and gate 1 covers them.
- *Where work went.* Builds per host within ±2 of the record per run
  (`three6`: saturn 17-19, Callisto 2-3, luna 5-7).
- *A trend in a set.* Replaying a whole set in order, from an empty history
  (warm-up, then r1 to r5, each learning into the history the next reads),
  reproduces `two1`'s slide (158.6 → 216.3 s) as r4-r5 slower than r1-r2.
  This shows learning is wired through, since only the history differs
  between those replays.

**Gate 3: Nix.** This is below.

Sets used: `mixed-1` (two big builds, two machines), `two1` (two machines,
noisy, history-driven), `full1` and `full2` (three machines, steady, against
a steady Nix), and `three6` (three machines with the deployed pool for
Nix). `update-*` and `precompile-*` are not used until the disk model
exists.

### As built (step 5): gate 2 does not hold on these sets

`SimWorld` (`src/sim/world.rs`) is a `drive::World` over the executor
model. `drive::run`, which `build` also runs, makes every decision. The
world adds noise drawn per (seed, job, machine, copy), a reading every 5 s
per watched machine (owner 0, builds' parallelism up to the threads), and
staging at the recorded medians. Every store already holds what the plan
does not build. `triskaidekaphile sim gates` prints every gate, and
`triskaidekaphile sim SET` prints one set's rounds. 50 seeds of all five
sets take 35 s. In `cargo test`, `replays_land_near_every_recorded_round`
replays mixed-1, two1 and full2 in 4 s, unoptimised. It fails if a launch
is lost between the decisions and the world, and it fails if
`HEDGE_SHARE` moves to 0.5.

None of these rounds kept the history it started from, so the replay
rebuilds it. It runs each set in order from an empty history: the warm-up,
then every round up to the judged one, each learning into the history the
next reads. The truth leaves the judged round out. The noise σ is each
job's own where it has four held-out residuals or more, else the set's.
`mixed-1` needs this: its builds of 300 s or more vary by σ 0.025, and its
Go and npm builds under 100 s by about 0.8. The wide sets' σ is about 0.08
at every length.

A (job, machine) pair that a set never timed takes the median of what
its sibling sets recorded there, before any pair fit (`Truth::borrow`).
The siblings are the other wide sets of 10 December; mixed-1 has none. This
came in with step 6. full1's Callisto had timed only builds of 4-34 s, and
the fit through them put diffutils at 118 s on Callisto, which two1 and
roots1 recorded at 55 and 87 s. Gate 1 does not borrow: it predicts only
recorded pairs.

50 seeds a round:

| set | median round, off (bound) | worst round (25%) | real within p5-p95 | builds ±2 | its own schedule |
|---|---|---|---|---|---|
| `mixed-1` | r1, 15.6% (5%): fails | 16.3% | 2 of 3 | 2 of 3 | +1.5 to +4.9% |
| `two1` | r3, 4.1% (10%) | 20.2% | 3 of 5 | 4 of 5 | +5.2 to +12.3% |
| `full1` | r3, 7.5% (10%) | 9.3% | 2 of 5 | 1 of 5 | +2.5 to +46.3% |
| `full2` | r1, 6.6% (10%) | 6.8% | 4 of 5 | 1 of 5 | +1.1 to +27.4% |
| `three6` | r4, 0.3% (10%) | 8.6% | 3 of 5 | 1 of 5 | +1.9 to +9.5% |

So the median and worst-round bounds hold on the four wide sets. Gate 2
fails on four counts:

- the 5% on `mixed-1`;
- 14 of 23 rounds within p5-p95, against 80%;
- builds per machine within ±2 in 9 of 23 rounds;
- the trend. Replaying `two1` in order with one truth and r1's
  machines, r1-r2 come out at a median 193.6 s and r4-r5 at 188.3 s
  (real 160.5 and 214.1). r4-r5 are slower in 32% of seeds.

The sim's three-machine rounds put 0-1 builds on Callisto. The recorded
rounds put 2-5 there. Today's crowding from 1.5 cores per physical core
lets saturn (16 threads, the fastest probe) take 18-21 before its builds
slow.

"Its own schedule" is `open::follow`: the round's own decisions on the
model. Each run goes on its recorded machine, starts its recorded gap
after its inputs' simulated ends, and a losing copy stops when its job's
winner ends. Only the model's times change. It reproduces `mixed-1`
within 5%, and `two1`'s slow r4 and r5 within 8% and 12%. Where the
closed loop is 11-16% off on those rounds, the model is not what differs.
The decisions are.
The `full1` r4 and `full2` r1 outliers have critical chains through jobs
that one machine timed only once or twice.

The decisions differ because none of these rounds ran today's code. The
sets ran 10 and 11 December. Since then, crowding starts at 1.5 charged
cores per physical core instead of 1 (`a19f5b3`), a build's cpu request
on an ssh host comes from a host that measured it (`70666d4`), and cpu
is divided by the walls that measured it (`8252274`). The warm-ups show
it. Each started from an empty history for real as well, with the same
27 builds, so their first rounds are comparable to the log:

| set | placed | same machine | same `run` terms |
|---|---|---|---|
| `two1` | 19 | 13 | 4 |
| `full1` | 19 | 11 | 7 |
| `full2` | 19 | 13 | 6 |
| `three6` | 19 | 13 | 6 |

"Same" here allows for the header's speed, which is printed to two
decimals. Every term matches until a machine's crowding starts. In the
log, saturn's `run` term rises from its 9th build (23.3 s, then 26.2 =
9/8 of it); in the sim, from its 13th. The order differs only among jobs
tied on rank, which the real run broke by drv path and a fresh salt
reshuffles. `mixed-1`'s warm-up also built one-time dependencies, so its
plan is not the replayed one.

`two1`'s slide was its decisions. In r4 and r5 the old code put ncurses
on Callisto beside a crowd whose parallelism-weighted load was 1.8x and
2.9x Callisto's physical cores. Its solo time there fits at 64-72 s, the
same as on luna. Today's decisions crowd it less, so no slide appears,
and the history that differs is not the cause. That is consistent with
the NOTES ("not the number of builds beside it") only if the builds beside
it were heavier than their count, which the cgroup parallelism says they
were.

What gate 2 needs is in step 0: a set run by today's code with each
round's history copied before it, as `bench/pool.sh` would after a
two-line change. Without one, gate 2 can only be failed by the code's own
changes, and the replay can't say whether the seam is exact. The
record-following replay and the warm-ups' first rounds are what these
sets can check, and both point at the decisions, not the model.

Steps 6 and 7 go on regardless of the doc's rule that a failing gate stops
what comes after it. Nix's policy shares only the executor model (gate 1)
with triskaidekaphile, not the decisions. Question 1's answer is
reported with this gate's state beside it.

**A triskaidekaphile bug the replay found.** `store/drv.rs` reads
`enableParallelBuilding`, `preferLocalBuild`, `requiredSystemFeatures`,
`allowSubstitutes`, `pname` and `version` from the derivation's
environment only. A structured-attrs derivation keeps them in `__json`,
so for it they are all unset. In the wide bench, 25 of the 27 builds use
structured attrs. 19 of them set `enableParallelBuilding` and were
charged as serial builds: the warm-ups' "1.0 cores" for ncurses, whose
`.drv` has `"enableParallelBuilding":true` inside `__json`. 283 of the
wide closure's 778 derivations use structured attrs. A
`requiredSystemFeatures` that is lost lets a `kvm` or `big-parallel` build
be placed on a machine without the feature. The DAG files keep both views
(`attrs` as triskaidekaphile reads them, `attrs.*.nix` as Nix does), and
the replay uses triskaidekaphile's, since that is what the recorded runs
did.

### Gate 2 from saved histories

`mixed2` and `wide-today1` are the first sets run by today's code with each
round's history copied before it (step 0). `mixed2` failed gate 2 (median
round +14.4%, r2 +40.5%, builds per machine off by 2-2.5) while each
round's own schedule replayed within 0.9-7.6%. So the decisions differed,
not the model.

**The cause was the history each round started from.** The replay rebuilt
it from empty: the warm-up, then today's policy's rounds up to the judged
one, each learning in the model. `bench/pool.sh` keeps one history file per
set, and both of `mixed2`'s variants wrote to it. The real r2 therefore
started from what r1's knee-1 run had learned, which no replay of today's
rounds saw. The speed probe was not the cause: the replay already used each
round's recorded speeds. No nondeterminism in triskaidekaphile was found.
Given what a round read, its first admission is the record's, decision for
decision.

Now a round with a saved history (`rN-*.history.json` beside a version 2
record) is replayed from that file (`closed::sequence`). The rest of the
round's start comes from its record:

- each node's shape, which is how the history knows it (`world::plan_of`);
- the owner's cpu as the round's sampler read it. luna's owner held
  1.9-2.9 cores at the start of `mixed2`'s rounds and Callisto's 1.1, and
  `load::capacity` takes them out of the room. The model still folds the
  owner's use into the truth's solo times, as gate 1 fitted it.

The truth also learns from rounds of the set run with another policy
(`Set::others`, `triskaidekaphile-pool+KNOB=V,…`). They are the same builds
on the same machines. The judged round's tag is left out of both.

`mixed2`, 50 seeds a round, median off by round:

| replay starts from | r1 | r2 | r3 | builds per machine within ±2 |
|---|---|---|---|---|
| empty, today's rounds only (before) | +7.5% | +40.5% | +14.4% | 1 of 3 |
| saved history | -5.5% | -1.9% | -22.0% | 3 of 3 |
| saved history, variant rounds in the truth | -4.0% | -2.5% | -2.2% | 3 of 3 |
| the same, and recorded owner readings | **-3.9%** | **-4.1%** | **+2.1%** | 3 of 3, all exact |
| empty, variant rounds in the truth | +20.8% | +47.8% | +21.7% | 0 of 3 |

- With the saved history alone, r3 replays 22% fast. Its cockatrice ran on
  Callisto, which only the knee-1 rounds timed, so 51% of its build-seconds
  were fitted.
- With the owner readings, the first admission is exact in every round:
  15 of 15 placements on `mixed2` and 34 of 34 on `wide-today1`, on the
  same machine with the same `run`, `harm`, `risk` and `fits` to 0.1%.
  Without them, luna showed room for a fifth build that the real run did
  not have.

Gate 2 on the two sets:

| set | median round, off (bound) | worst round (25%) | real within p5-p95 | builds ±2 | first admissions exact |
|---|---|---|---|---|---|
| `mixed2` | r3, 2.1% (5%) | 4.1% | 3 of 3 | 3 of 3 | 15 of 15 |
| `wide-today1` | r5, 2.5% (10%) | 9.7% | 4 of 5 | 5 of 5 | 34 of 34 |

`wide-today1` was 5.9% off on its median round and 20.0% on r3 from
empty histories. The older sets kept no history and replay as before.
Over all seven sets, 20 of 31 rounds fall within p5-p95, against the 80%
bound, and the older sets are the ones that miss. `cargo test` holds the
exact first admissions and `mixed2`'s 5% bound.

### Gate 2 from empty histories (`mixed-cold1`)

`mixed-cold1` started every round from an empty history. Its first
admissions did not match the record: 1 of 13 placements on the same
machine, and r1 and r3 placed 7 and 5 builds where the record placed 4.
From an empty history every build ties on rank, and the decisions are
made on two things the replay did not have.

- **The tie order.** The scheduler breaks ties on rank by node id. A real
  plan numbers its nodes by drv path, so the bench's salt sets the order.
  The replay used the set's DAG in name order. Every recorded round now
  replays with its record's plan order (`Start::order`,
  `world::as_recorded`). With this alone, r3 matched and r1 and r2 still
  differed inside the head's order.
- **The copy of each `.drv` to Callisto.** The salt makes every build's
  `.drv` new to every store but home's, so the real placer charges
  Callisto `5 ms + bytes / 20 MB/s` of `ship` for each, from its size in
  home's store: 2,088 bytes (posthog-cli) to 7,512 (caddy-cloudflare),
  stable per package to ±24-80 bytes across rounds. The replay held every
  `.drv` everywhere, so `ship` was 0. When every build ties, these
  microseconds are the only difference between the head's orders, and
  `order_head` keeps the order with the least total. The replay now gives
  each `.drv` to home only, at the size the set's runs copied
  (`DagNode::drv_bytes`, the median of `copied_bytes` over remote runs
  that copied just it), the round's own where it copied one, and the
  placer's 4 KiB guess where no run did. rhystic-tracker's `.drv` (7,160
  bytes) is the second biggest, so in a tie it costs the most to send to
  Callisto: this pushes it towards luna.

Each alone leaves 2 of 3 rounds different; together all 13 placements
match, terms and all. The comparison now includes `wait` and `ship`, and
the old wide sets, whose `.drv`s now cost the 4 KiB guess, move by 0.1%
at most.

Readings also come when the record has them. The sampler read luna's
owner down from 1.9 to 0.4 cores by 3.9 s in r2, where a grid from zero
had it at 5 s. A replay of a recorded round now samples at the times
the record logged readings, then every 5 s after the record ends. This
moves wide-today1's median round from 2.5% to 1.5% off and its worst
from 9.7% to 10.4%, and leaves mixed2 as it was.

| `mixed-cold1` | r1 | r2 | r3 |
|---|---|---|---|
| real | 881.1 | 1,404.7 | 1,525.1 |
| first admission, same machine (before) | 4 of 4 (0) | 5 of 5 (1) | 4 of 4 (0) |
| sim median (before) | 959.7 (940.6) | 1,133.5 (940.6) | 982.7 (942.3) |
| off (before) | +8.9% (+6.8%) | -19.3% (-33.0%) | -35.6% (-38.2%) |
| within p5-p95 | yes | yes (was no) | no |
| long builds split (before) | 35 of 50 (44) | 46 of 50 (43) | 38 of 50 (45) |

The rest of the gap comes after the first admission. In r2 and r3 the
long builds went to luna at 62 s and 7-20 s. In both, 1-11 s builds kept
ending on luna while an 8-core unknown (cpa-prometheus, or mimir) held
Callisto's charge. Those builds vary by σ 0.8 in the model, and the
order in which they end, set against the 5 s readings, decides where the
long builds go. The replays stack them in that way too (r3's seed 0 puts
both on luna by 25 s), but in 8-30% of seeds, not 2 rounds of 3.

The fix moves the cold replays of the other sets too. mixed2's warm-up
splits its long builds in 48 of 50 replays (was 41 of 45), mixed3's in 23
of 33 (was 28 of 35). Today's rule against `charge`: mixed2 -21.6%
[-24.2, -18.8] (was -23.4%), mixed3 -10.8% [-13.8, -7.8] (was -14.3%).
The table in "Builds nothing has measured" is from before this fix.

Every policy question below that is asked of `mixed2` or `wide-today1`
replays their rounds from these saved histories, with `--lose` too. The
gates replay each round with the policy it ran (`--as-ran`), so a change
to the decisions does not move them; a policy question replays today's
code. Each variant is replayed
from the same file as today's policy. A set of the variant alone would
start from its own warm-up, so this is the paired comparison that the
bench's shared history also made.

## Nix as a baseline

For "triskaidekaphile against Nix" to mean something in simulation, Nix
runs on the same `SimWorld`, as a second policy against the same executor
model. It does not share `sched.rs` or `place.rs`. What it does is read from
the bench's own Nix logs:

- **Order.** Builds start by discovery depth from the root, and by
  derivation name within a depth. In `full2` r1, the 13 leaves started in
  name order (bzip2, diffutils, expat, file, findutils, gnused, jq, libffi,
  libpng, lz4, nettle, patch, zlib). The heads of the chains one level down
  followed in name order (gmp, libxml2, pcre2, xz, zstd), then ncurses, two
  levels down. `mixed-1`'s log is in name order too, after `fluxer`
  (`preferLocalBuild`). This is consistent with Nix's worker ordering ready
  goals by key (`b$<name>$<path>`). Checking that against the Nix source is
  the first task of step 6 below.
- **Placement.** Each build goes to the remote machine with a free slot and
  the lowest `running / max-jobs` (`speedFactor` is 1 everywhere here). In
  `full2` r1, saturn (16 slots) took 9 of the first 13 and Callisto (8) took
  4, which keeps both ratios near 0.5. *(Not so: the hook divides the
  running count by `speedFactor`, which is 2 for saturn. See "As built
  (step 6)".)* Home builds only when no remote slot
  is free and a local slot is (`max-jobs = auto`, 8). In `full2` all 26
  builds went remote. `preferLocalBuild` builds at home. With every slot
  busy the build is postponed and retried every `build-poll-interval` (5 s
  in nixconf, `docs/research/build-overheads.md` item 5).
- **Resources.** Each build gets every thread of its machine (`cores = 0`)
  and uses `p(r)` of them, under the same processor sharing. Nix has no
  per-job charge, which is the point of the comparison.
- **Transfer.** Inputs are copied to the remote before each build, and
  outputs are copied home after it (`copying path … from`). Both use the
  same link model as staging.
- **Per-build overhead.** This is one constant per remote build (the ssh
  session, the build hook and slot locks). It is calibrated on `full1` and
  validated on `full2`, `two1` and `mixed-1`, never fitted to the set it is
  judged on.
- **The deployed pool.** Its probe lowers a peer's max-jobs as the peer's
  load rises. Version 1 models only the static machines file. `three6`'s
  `nix-pool` is used only for direction (gate 3c).

Gate 3:

- (a) Makespan within 5% of `full1` (120.3 s, as calibration), `full2`
  (120.2), `two1` (190.6-191.7, its four steady rounds) and `mixed-1`
  (2,029.8).
- (b) The first wave's machine assignment in `full2` r1 matches the log,
  build for build.
- (c) Direction. Nix with saturn at 4 slots comes out at least 25% slower
  than with 16 (`three6` against `full1`: 180.3 s against 120.3). The sim
  shows triskaidekaphile 8-22% faster than full Nix on `full2` (real: 15%).
  On `two1` the sim claims no difference over 15% either way (real: 4%, in
  noise).

The bench needs one change to give Nix per-build times:
`nix build --log-format internal-json` through a line timestamper into
`$tag-$variant.events.jsonl`. Activity starts and stops (type 105, with the
machine) then give per-build start, end and host, and gate 1 can be run on
Nix's builds too. It is a `bench/pool.sh` change only.

### As built (step 6)

The source (Determinate Nix 3.24.5, `/pool/code/nix-src-cgroup`) bears out
the order and corrects the placement above:

- **Order.** `Worker::run` works its awake goals in a `std::set` ordered by
  `Goal::key()`, which for the goal that builds is `dd$<name>$<path>`. A
  goal's subgoals are made when it first works and are woken in the next
  pass. So builds are tried by their breadth-first depth from the root,
  then by name. The wide root depends directly on 18 of the 26 builds, not
  all of them. Depth 1 is the 13 independent leaves plus five that wait on
  inputs. Depth 2 is gmp, libxml2, pcre2, xz and zstd. ncurses is depth 3.
  That is the log's order.
- **Placement.** `build-remote` takes the machine with a free slot and the
  lowest `load / speedFactor`, where `load` is the number of slots locked,
  not a share of max-jobs. A tie goes to the higher speedFactor, then the
  lower load, then the machines file's order. saturn's speedFactor is 2
  (`env.txt`: `… 2 nixos-test,…`), not 1. That alone gives saturn 9 of the
  first 13 builds and Callisto 4. With no remote slot free, the hook
  declines if a local slot is free, so the build runs at home. Otherwise
  it postpones. A remote build holds no local slot (`childStarted(…,
  inBuildSlot = false)`).
- **Waits.** A postponed goal is tried again only when
  `build-poll-interval` has passed since the waiting began or was last
  woken, not when a slot frees. Postponed goals sit in a `std::set` of
  weak pointers, ordered by address, so their order on a poll is
  arbitrary. The model takes depth, then name.

`src/sim/nix.rs` runs this on the same executor model. Every build is
given all threads and keeps its measured parallelism busy. Nix reads
structured attrs, so its `preferLocalBuild` comes from Nix's view in the
DAG file. Gate 3, 50 seeds, the same truth and noise as the
triskaidekaphile replays:

| check | sim | real | bound | |
|---|---|---|---|---|
| (a) `full1` (calibration) | 121.5 s | 120.3 | 5% | +1.1% |
| (a) `full2` | 120.4 s | 120.2 | 5% | +0.1% |
| (a) `two1`, r1-r4 | 237.8 s (199.8 with no noise) | 191.2 | 5% | +24.4%: fails |
| (a) `mixed-1` | 2,025.3 s | 2,029.8 | 5% | -0.2% |
| (b) `full2` r1, first wave | 19 of 19 on the log's machine | | all | holds in both the log's order and the simulated one |
| (c) deployed pool against full | +6% (129.4 s, 121.5 s) | +50% (`three6` 180.3, `full1` 120.3) | ≥ +25% | fails |
| (c) triskaidekaphile against Nix, `full2` | 16% faster (100.8, 120.4) | 15% | 8-22% | |
| (c) triskaidekaphile against Nix, `two1` | 22% faster (186.1, 237.8) | 4% | within 15% | fails |

- The per-build overhead calibrates to 0.00 s. With none at all, Nix on
  `full1` already comes out 1.1% slow, so the bisection has nowhere to
  go. Whatever Nix spends per remote build (the ssh session, the hook,
  copies in and out), the model's slowness on saturn's crowded runs
  already covers it on `full1`. They can't be told apart here.
- `two1` fails on noise, not policy. Each build lands on the machine the
  log has it on. With no noise the run takes 199.8 s (+4.5%). The noise is
  each job's held-out residual from the triskaidekaphile rounds, which
  includes the model's own error; on `two1` that is large around ncurses
  on Callisto. The maximum over noisy paths then puts the median at
  237.8 s. Real Nix ran `two1` within 1.1 s across four rounds, so its
  run-to-run noise is far below that σ. The noise model conflates "the
  model is wrong about this build" with "this build varies". Telling
  them apart needs repeated rounds of one schedule, which Nix's steady
  sets are.
- The deployed pool fails because its probe is not modelled. `three6`'s
  machines file had Callisto at 2 slots and saturn at 4. Statically that
  costs 6%. The deployed probe also lowers a peer's slots as its load
  rises, including luna's own builds there. That is where the other 44%
  came from, and version 1 leaves it out, as planned. The direction holds.

So the model gives triskaidekaphile's real margin over Nix on `full2`, and
Nix's makespan on `full2` and `mixed-1`, with no fitting to either. On
`two1`, Nix's makespan is within 4.5% only without noise.

### Question 1, from what these sets allow

The variants (`HEDGE_SHARE` off, one long build each) need the decision
constants to be settable from outside `drive.rs`, which is step 7. What
the replays above say about today's code on `mixed-1` (50 seeds a round,
from the history each round's predecessors would have left):

- Its makespan is 1,651-1,798 s against the recorded 1,973-2,143 s,
  about 16% shorter. The recorded rounds' own schedules, replayed on the
  model, come within 1.5-4.9%. So the model reproduces "both on Callisto,
  hedged" as it happened, and the gain is the placement.
- The two long builds win on different machines in 28, 26 and 33 of 50
  seeds. Both win on luna in 19, 2 and 10, and both on Callisto in 3, 19
  and 7. Hedging is still on: the median replay starts 5, 3 and 1.5
  second runs.
- **What rests on fitted times.** With r1 held out, rhystic-tracker on
  luna was never timed there (r1's hedge copy is its only record). Its
  1,091 s is carried from Callisto's 1,435 s by the pair fit, and fitted
  times are 39% of the build seconds in r1's replays. With r2 or r3 held
  out, they are 5% and 8%. The build that ended last had a fitted time in
  no seed: it is cockatrice, recorded on both machines.
- Gate 2 fails on `mixed-1` (15.6% against 5%), and that is this same
  difference. So the 16% is a prediction for step 7's bench set, not a
  validated result.

### As built (step 7): the policy questions

The constants the questions turn on are in `src/policy.rs`, one `Policy`
that a real run keeps at its defaults and `triskaidekaphile sim SET --set
knob=value` changes: `straggler_factor`, `straggler_min_over`,
`race_margin`, `idle_race_margin` (the 1.0 a machine with nothing to do
gets), `hedge_share`, `hedge_margin`, `full_speed_per_core` (the crowding
knee) and `max_attempts`. The margins and `hedge_share` take `off`. A knob
the type does not know, or a share outside (0, 1], is an error. The
scratch headroom is left out: the model has no build dirs, so no replay
would see it. A variant runs in every round of the sequence, the warm-up
included, as a bench set of it would.

`sim` prints every round's seeds pooled, which is what a bench set of the
same rounds is judged against, with the second runs each replay started,
the cpu-seconds the copies that lost kept busy (their wall times the job's
parallelism), and in how many replays each long build won on a machine of
its own.

`--core-credit X` refits the truth and replays it with X cores of
processor sharing per physical core. The model is fitted at 1, which is
also what a crowding knee of 1 charged core per physical core assumes, so
a policy that wins only at 1 may be winning against the model's own
assumption. Gate 1 at each credit:

| credit | wide (1,907) | `two1` (147) | `mixed-1` long builds (7) |
|---|---|---|---|
| 1 (as fitted) | 1.066x, p90 1.318x | 1.097x, 1.522x | 1.024x |
| 1.25 | 1.066x, 1.336x | 1.092x, 1.545x | 1.031x |
| 1.5 | 1.066x, 1.368x: fails | 1.089x, 1.589x | 1.059x |

1 fits best, but 1.25 is not ruled out: the gap is 0.018 at p90. Every
answer below is given at both.

#### Question 1: mixed-1's two long builds

150 replays a variant (3 rounds, 50 seeds), every round from the history
its predecessors would have left under that variant:

| variant | `--set` | median | p5-p95 | split | second runs | lost copies' cpu-s | at credit 1.25 |
|---|---|---|---|---|---|---|---|
| today's | | 1,727.5 | 1,426.7-2,219.3 | 87 of 148 | 3 | 4,383 | 1,837.6 |
| no hedge | `hedge_share=off` | 1,716.0 | 1,390.0-2,367.2 | 65 of 145 | 2 | 666 | 1,902.8 |
| no second runs at all | `race_margin=off idle_race_margin=off hedge_share=off` | 1,954.3 | 1,571.9-2,639.0 | 6 of 150 | 0 | 0 | 1,992.2 |
| knee 1 | `full_speed_per_core=1` | 1,670.3 | 1,393.6-2,222.0 | 109 of 146 | 3 | 3,290 | 1,820.5 |
| **one each, no second runs** | `full_speed_per_core=1` and the three above `off` | **1,520.5** | **1,321.1-2,084.7** | 142 of 147 | 0 | 0 | 1,882.8 |

"Split" counts the replays where each long build won on a machine of its
own.

- **What splits them is the crowding knee, not the hedge.** With no
  second runs, today's placer puts both on one machine in 144 of 150
  replays, Callisto in 126.
  Each is charged 1.8-2.8 cores, the pair 4.6, under Callisto's 6 at 1.5 a
  core, so the second sees no crowding there, and luna's estimate is
  another machine's record, doubted at 1.5x. Today's split (87 of 148)
  comes from races and hedges started after the fact. With a knee of 1
  (4 cores), the pair crowds Callisto and the second goes to luna: 142 of
  147. A knee of 1.25 does not split them (14 of 149).
- **The hedge buys nothing here.** Turning it off moves the median by
  -0.7% at credit 1 and +3.5% at 1.25. It cuts the lost copies'
  cpu-seconds from 4,383 to 666. With the knee at 1, second runs cost: the
  same knee with them is 1,670.3, without them 1,520.5.
- **One each, no second runs, is 12% faster at credit 1 and 2.5% slower
  at 1.25.** So the answer rests on how much a core's second thread adds
  when two big builds share a machine. mixed-1 can't say: its long builds
  overlapped on the same machine in every recorded round, warm-up included.
  A bench set of this variant is the measurement.
- **Fitted times.** With r1 held out, 28-39% of the build seconds are
  fitted (rhystic-tracker on luna, timed only by r1's hedge copy), 5-10%
  for r2 and r3. The build that ended last had a fitted time in 1 of 450
  replays. The truth is from code older than today's: its parallelism on
  Callisto is luna's cgroup median, as nothing measured it there, and both
  long builds always had company, so their solo times come from the model's
  contention correction, not from a run alone.
- **Today's policy is predicted 16% faster than mixed-1 ran** (1,727.5
  against 2,051.5). The recorded rounds ran code from before `70666d4`, and
  gate 2 fails on mixed-1 by the same 16%. The first prediction below is
  that today's code, unchanged, runs a fresh mixed set in that range.

#### Question 2: race and hedge thresholds

Each variant replays the same seeds as today's policy, and the noise is
drawn per (seed, job, machine, copy), so a seed under two policies differs
only where their decisions do. "Paired" is the geometric mean of
variant/today over the 250 (wide-today1: 5 rounds) or 150 (mixed-1)
replays, with a bootstrap 95% interval. Its median spread is about 1%,
where the unpaired medians' p5-p95 is 30%. `sim SET --json PATH` writes
the per-seed makespans this is computed from.

| variant | wide-today1, credit 1 | credit 1.25 | mixed-1, credit 1 | credit 1.25 |
|---|---|---|---|---|
| today's (median s) | 223.3 | 212.0 | 1,727.5 | 1,837.6 |
| no second runs at all | +3.2% [1.3, 5.2] | -1.2% [-2.6, 0.2] | +11.9% [9.1, 15.0] | +9.8% [6.9, 13.1] |
| no races (hedge kept) | -0.4% [-1.5, 0.7] | -1.4% [-2.4, -0.6] | -0.6% [-2.5, 1.4] | +0.4% [-1.1, 2.0] |
| no hedge (races kept) | +0.8% [-0.7, 2.3] | +0.2% [-1.0, 1.5] | +0.1% [-2.2, 2.5] | +3.2% [1.2, 5.6] |
| `race_margin=1` | +6.9% [5.6, 8.3] | +9.1% [7.8, 10.5] | +0.9% [-1.0, 2.8] | -0.1% [-1.6, 1.4] |
| `hedge_share=0.8` | +6.8% [5.6, 8.1] | +5.2% [4.2, 6.2] | -0.3% [-1.9, 1.3] | -0.3% [-1.8, 1.3] |
| `hedge_margin=2` | +1.4% [0.4, 2.4] | | -0.2% [-2.0, 1.7] | |
| `straggler_factor=1.5`, `=3`; `straggler_min_over=10`, `=60` | -0.3 to +1.0% | | -1.0 to +0.4% | |
| knee 1 | -2.1% [-3.2, -0.9] | -0.9% [-1.9, 0.1] | -3.2% [-5.5, -0.8] | -0.8% [-3.2, 1.7] |
| **knee 1, no hedge** | **-3.4% [-4.6, -2.2]** | **-2.9% [-4.0, -1.7]** | **-4.7% [-7.0, -2.2]** | **+0.2% [-2.2, 2.9]** |
| knee 1, no second runs | -4.5% [-5.7, -3.1] | -1.9% [-3.1, -0.7] | -11.0% [-13.4, -8.2] | +3.4% [0.8, 6.2] |

`idle_race_margin=off` changes nothing on either set (0.0%): no machine was
ever idle with nothing ready while a build ran long enough to race. With
today's policy, wide-today1's replays start a median 2 second runs and
their losing copies hold 280 cpu-seconds (198 at 1.25). mixed-1's start 3
and hold 4,383.

- **More duplicates cost.** Loosening either threshold (`race_margin=1`,
  `hedge_share=0.8`) starts 5 second runs a round on wide-today1 instead
  of 2 and costs 5-9% at both credits. On mixed-1 it is neutral. Today's
  thresholds are not too tight.
- **Straggler races pay nothing.** Turning them off moves both sets by
  -1.4% to +0.4%, and wide-today1 saves 244 of its 280 wasted
  cpu-seconds. The straggler constants (factor, minimum) move nothing
  beyond 1%.
- **Taken together, the duplicates pay on mixed-1** (10-12% at either
  credit) because they undo the placer packing both long builds on one
  machine (question 1). The hedge is the part that does it at credit 1.25
  (3.2%). On wide-today1 they are worth -1% to +3%.
- **With a knee of 1, the placement does the duplicates' work.** Knee 1
  with no hedge is the one variant better on both sets at credit 1 and no
  worse at 1.25, and it is 3% better on wide-today1 at both. Knee 1 with
  no second runs at all is better still at credit 1 (-4.5%, -11.0%), but
  worse on mixed-1 at 1.25 (+3.4%).

A 3% difference is below what one bench set can resolve: wide-today1's
rounds spread 189-229 s. What one set can check is the range, below.

#### Question 3: a machine lost mid-run

`sim SET --lose E [--back S]` takes executor E away at 25, 50 and 75% of
each replay's own makespan without the loss, for good or for S seconds,
with the same seeds as the run without it. In `SimWorld` (`Outage`) the
runs there stop and end `Lost` 30 s later (`BREAK_NOTICE`: the executors'
ssh sends a keepalive every 10 s and gives up after 3), a run started there
before the loss is noticed fails after ssh's 10 s `ConnectTimeout`,
`probe` reports the machine away, and when it answers again its store
holds what it built before. The decisions are `drive`'s own: `lose`,
`reopen`, requeue, `max_attempts`.

Nix (`nix::run_losing`) runs the same machine loss on the same model. A
build on the lost machine fails once its connection gives up, and
`nix build`, which the bench runs without `--keep-going`, stops there.
It is run again at once, by hand. What came home stays built: every
remote build's outputs are copied home as it ends. While the machine is
away the hook skips it, and the model leaves out the failed connection
attempt each new hook makes, which is in Nix's favour. When the
connection gives up depends on Nix's ssh. luna's `/etc/ssh/ssh_config`
sets no `ServerAliveInterval`, so a connection waiting on a silent peer
(powered off, off the tailnet) ends only when TCP keepalive does: 7,200
s, then 9 probes 75 s apart (`TCP_KEEPALIVE_NOTICE`, 7,875 s). A peer
whose daemon restarts resets the connection at once, which is closer to
the 30 s column.

Callisto lost and not back (medians, p5-p95, against the same seeds with
no loss):

| | tk, wide-today1 | Nix, its ssh | Nix, 30 s keepalive | tk, mixed-1 | Nix, its ssh | Nix, 30 s keepalive |
|---|---|---|---|---|---|---|
| no loss | 223.3 (192.8-259.0) | 280.7 | 280.7 | 1,727.5 (1,426.7-2,219.3) | 2,019.7 | 2,019.7 |
| without Callisto at all | 318.6, +43.5% | 329.5 | 329.5 | 1,949.4, +13.0% | 1,983.7 | 1,983.7 |
| lost at 25% | 308.9 (274.5-343.0), +38.1% | 8,094.8 | 342.8, +24.2% | 1,918.0 (1,563.0-2,468.3), +10.2% | 10,096.9 | 2,251.9, +10.9% |
| lost at 50% | 290.4 (250.4-345.8), +29.5% | 8,179.8 | 337.6, +21.5% | 1,965.6 (1,602.0-2,941.7), +16.9% | 10,584.6 | 2,739.6, +34.6% |
| lost at 75% | 296.1 (231.8-364.1), +31.1% | 8,211.0 | 366.0, +29.9% | 1,966.3 (1,529.8-3,373.1), +21.0% | 11,086.1 | 3,241.1, +56.6% |

- **triskaidekaphile handles it.** No job failed in any replay, with
  Callisto back or not, under any of the variants. A median 2-6 jobs are requeued on wide-today1 and 0 on
  mixed-1, and a median 0 finished jobs are reopened (1-3 in some late losses). Losing Callisto at
  25% costs less than never having it (308.9 against 318.6). The loss
  costs about the 30 s notice plus the lost runs done again on luna. No
  bug was found, so nothing was fixed.
- **Against Nix as it is set up, a loss is the difference between minutes
  and hours.** Nix's connection to a silent peer outlives the run by about
  2 hours. With a 30 s keepalive, which is a client setting, Nix loses
  less than triskaidekaphile on wide-today1 (+22-30% against +30-38%),
  because Nix's rerun starts from its own slower no-loss run.
  triskaidekaphile still finishes first: 290-309 s against 338-366 s. On
  mixed-1 a lost long build is redone from scratch by both, and Nix's
  rerun also redoes whatever else was running, so it ends 15-39% later
  than triskaidekaphile.
- **Callisto coming back** 60 s later helps only when it returns well
  before the end: lost at 25%, wide-today1 takes 282.7 s instead of
  308.9. At 300 s it misses every wide round.
- **On mixed-1 the duplicates are the insurance**, which reverses part of
  question 1. With no loss, one each with no second runs is 12% faster.
  With Callisto lost at 50% or 75% it is 15-29% slower than today's
  (2,268.2 and 2,538.2 against 1,965.6 and 1,966.3), because today's races
  and hedge have a copy of each long build going on luna when Callisto
  goes. Averaged over the three loss points, it beats today's only if a
  machine is lost in fewer than about 40% of runs. Knee 1 alone keeps
  the duplicates and loses no ground: 1,913.3, 1,998.6 and 2,025.8 on
  mixed-1 (today's 1,918.0, 1,965.6, 1,966.3), and 308.1, 289.0 and 280.4
  on wide-today1 (308.9, 290.4, 296.1). With its no-loss gains (wide -2.1%,
  mixed -3.2% at credit 1; -0.9% and -0.8% at 1.25), it is the variant
  that is no worse than today's anywhere these replays looked.

#### The cold-build prior

A build history has never seen costs `History::typical_build`: the median
over every package built for 10 s or more. In mixed-1's history that is
272.8 s at speed 1, which is about 510 s on luna at its probed 0.535. The
idea was to fall back by role across packages first, so that a new
package's `-vendor` step costs what other packages' vendor steps did.

It was not built, because nothing could learn it or be judged by it:

- No history holds a role record. Roles were first keyed today
  (`ec6912e`), and luna's own history (310 records) and every bench
  history have 0 `:role:` keys.
- No run record has a role step to learn one from. Across the 504 builds
  in luna's 59 run records and every bench record, no build is a vendor,
  `-env`, `-deps` or similar step: the bench caches them, and the deploys
  build none.
- No replayable plan has a role node. `bench/sim/dags/` holds only the
  salted top-level packages, so a role fallback would change no decision
  in any replay. That is a certainty, not a measurement.

What the sim can bound is the best any cold prior could do.
`sim SET --cold` replays the warm-up, the one round that starts from an
empty history, from an empty history and from one that knows every build's
true solo time and parallelism on home (under its pname, so read as learned
elsewhere and doubted 2x), 50 seeds each:

| set | empty history | knows every build | paired | with knee 1 |
|---|---|---|---|---|
| wide-today1 | 227.3 (208.6-256.2) | 212.8 (193.9-238.6) | -7.1% | -8.8% |
| `two1` | 196.8 (186.3-214.0) | 193.2 (177.5-210.4) | -2.0% | |
| `full2` | 106.9 (102.1-111.9) | 102.2 (95.2-107.4) | -4.9% | |
| mixed-1 | 1,860.1 (1,625.6-2,210.0) | 2,035.3 (1,744.7-2,483.5) | +11.5% | -2.3% |

A perfect prior is worth 2-9% on a cold wide run, and a cross-package
median is much less than perfect. On mixed-1 it costs 11.5%. Knowing the
long builds' 2,000 s, today's knee packs both on Callisto (question 1),
while the blind run takes them for 60 s builds, calls them stragglers at
149 s and starts copies of both on luna. With knee 1 it gains 2.3%. Until
role steps are recorded, a better cold prior is not where the time is.

#### Question 4: the crowding knee, from saved histories

In `mixed2`, `full_speed_per_core=1` with no races or hedges won 3 of 3
rounds against today's policy (1,010.2 s mean against 1,085.7). The bench
did not separate the knee from the duplicates. Question 3 says dropping
the duplicates costs 15-29% when a machine goes at 50-75%. So the
candidate is knee 1 with races and hedges kept.

The sim now reproduces both of `mixed2`'s variants. Each variant's own
rounds, replayed from their own saved histories, land at +1.4%, +6.3% and
+1.6%, with builds per machine exact (`sim … --set` prints them under
"the rounds the bench ran with this policy"). Today's land at -3.9%,
-4.1% and +2.1%.

`--every-start` replays from all six of `mixed2`'s saved starts (300
replays). `wide-today1` uses its five, `mixed-1` its rebuilt histories.
Each variant is paired with today's policy seed for seed, as a geometric
mean with a bootstrap 95% interval:

| variant | `mixed2`, credit 1 | 1.25 | `wide-today1`, 1 | 1.25 | `mixed-1`, 1 | 1.25 |
|---|---|---|---|---|---|---|
| today's (median s) | 1,049.6 | 1,054.1 | 209.7 | 211.2 | 1,727.5 | 1,837.6 |
| knee 1 | +2.9% [2.2, 3.7] | +1.7% [1.2, 2.3] | -0.7% [-1.5, 0.2] | -0.9% [-1.9, 0.0] | -3.2% [-5.7, -0.7] | -0.8% [-3.2, 1.7] |
| knee 1.25 | +2.9% [2.1, 3.7] | +1.7% [1.2, 2.2] | +0.1% [-0.7, 0.9] | +0.1% [-0.6, 0.9] | 0.0% [-1.9, 2.1] | +2.0% [-0.3, 4.5] |
| knee 1, no races or hedges (the bench's) | +6.2% [5.2, 7.3] | +4.9% [4.0, 5.8] | -2.0% [-2.9, -1.1] | -1.0% [-2.0, 0.0] | -11.0% [-13.5, -8.3] | +3.4% [0.7, 6.4] |

Callisto lost for good, medians at 25 / 50 / 75% of each replay:

| | `mixed2` | `wide-today1` | `mixed-1` |
|---|---|---|---|
| today's | 1,447.9 / 1,434.8 / 1,482.0 | 315.9 / 299.1 / 273.4 | 1,918.0 / 1,965.6 / 1,966.3 |
| knee 1 | 1,452.3 / 1,450.5 / 1,490.4 | 311.8 / 293.4 / 270.5 | 1,913.3 / 1,998.6 / 2,025.8 |
| the bench's variant | 1,451.5 / 1,452.0 / 1,559.5 | 312.2 / 294.9 / 283.1 | 1,993.7 / 2,268.2 / 2,538.2 |

**The default stays at 1.5.** Knee 1 is 2.9% worse on `mixed2`, the one
long-build set whose replays are validated, and no better at 1.25. It
gains only on `mixed-1`, whose replays rebuild old code's histories, and
there it loses up to 3% when Callisto goes late.

**What the bench's 3 of 3 was.** It was mostly where each round started,
not the policy. Medians from each start:

| start | today's | knee 1 | the bench's variant | real |
|---|---|---|---|---|
| r1 | 1,117.8 | 1,117.8 | 1,339.0 | 1,163.5 (today's) |
| r1+ | 907.3 | 1,080.0 | 1,079.8 | 1,065.6 (variant) |
| r2 | 954.1 | 953.9 | 947.4 | 994.8 (today's) |
| r2+ | 924.8 | 926.2 | 926.2 | 871.1 (variant) |
| r3 | 1,107.0 | 1,107.4 | 1,107.4 | 1,083.7 (today's) |
| r3+ | 1,101.9 | 1,103.4 | 1,104.8 | 1,085.9 (variant) |

From the same history, the variant is never more than 0.7% ahead. It is
20% behind from r1's, where with no race to undo it both long builds
stay on luna. Each variant ran from the history the other had just added
to. r1+ started after today's r1 had timed rhystic-tracker on Callisto.
From that history today's policy puts cockatrice on luna (907.3 s), and
knee 1 puts it on Callisto (1,080.0 s).

**What decides `mixed2` is where cockatrice goes.** It takes 781-870 s on
luna and 1,060-1,079 s on Callisto, and rhystic-tracker about 850 s on
either. From r3 and r3+, every policy above sends cockatrice to Callisto.

**How this fits the fit behind 1.5.** `a19f5b3` chose 1.5 because it
predicts a crowded build's duration better, by about 1%. That is the
knee's whole job: how much slower builds run beside each other. On these
replays the knee moves makespans by 0-3%, the same order. What moved
`mixed2` by 15-20% was which long build each machine got. A knee of 1
changes that only by making a crowded machine look worse, and that is
right for some histories and wrong for others (r1+ against r1). Both
pieces of evidence say the knee is a small lever. The placement is a
separate problem with its own fix.

#### The head's order

The records show why cockatrice went to Callisto. Ready jobs are admitted
highest rank first, each to its best machine as it comes, and a rank is
home's estimate. In r1 and r3, rhystic-tracker ranks above cockatrice, so
it is placed first and takes luna. In r3 that was 649 s × risk 1.05 there
against 712 × 1.23 on Callisto. Cockatrice then sees luna crowded
(1,313 s, and 741 s of harm to rhystic-tracker) and takes Callisto (767 s,
real 1,079). In r2 cockatrice ranks first and gets luna. The estimates
were not the obstacle in r3: by them, cockatrice on luna then
rhystic-tracker on Callisto ends at 875 s, against 942 s for the pair as
placed. Admission order chose the pair.

`Placer::order_head` (`head_order=soonest_end`, the default) takes the
ready jobs ranked within `ORDERED_SHARE` (0.75) of the top. It tries every
order of the first four. Each order is placed greedily through the
placer's own choice, as a trial, and the order whose last job is expected
to end soonest is kept. An end is `wait + ship + run × risk + harm`, and
ties keep rank order. Four jobs is 24 trials. On the wide bench the head
is many similar builds, and beyond four their order matters little.

The share is wider than the critical path's 0.9 because a rank is one
machine's estimate. From r3+'s history, cockatrice ranked under 90% of
rhystic-tracker, though on luna the two take about as long (781-870 s
against 795-876). At 0.9 it stayed outside the head, so rhystic-tracker
still took luna first. At 0.75, `mixed2`'s replays take 3.2% [2.4, 4.0]
less than at 0.9. `wide-today1` and `mixed-1` change by 0.0%, and 0.6 or
0.5 add nothing.

`--set head_order=rank` is the old behaviour. A record now lists every
knob (`settings`). A record without that list is read with the knobs
added since at their earlier behaviour (`Policy::of_difference_record`).
The gates replay each round with the policy it ran (`sim SET --as-ran`).
Their numbers do not move, and nor do the five scripted plans' golden
logs in `tests/data/drive/`: no head there has two jobs whose order
matters.

Paired against rank order, the same starts and seeds:

| | `mixed2` (6 starts) | `wide-today1` | `mixed-1` |
|---|---|---|---|
| rank order, median (p5-p95) | 1,049.6 (865.1-1,150.0) | 209.7 (183.1-245.0) | 1,727.5 (1,426.7-2,219.3) |
| ordered head, median (p5-p95) | **931.4 (851.8-1,135.5)** | 207.6 (182.4-244.0) | 1,727.5 (1,426.7-2,219.3) |
| paired, credit 1 | **-6.1% [-7.1, -5.1]** | -0.7% [-1.1, -0.3] | 0.0% |
| paired, credit 1.25 | -6.4% [-7.4, -5.3] | -0.3% [-0.8, 0.1] | 0.0% |
| Callisto lost at 25 / 50 / 75% | 1,454.7 / 1,431.6 / 1,435.5 (rank: 1,447.9 / 1,434.8 / 1,482.0) | 309.8 / 299.5 / 273.2 (rank: 315.9 / 299.1 / 273.4) | unchanged |
| cockatrice wins on luna | 300 of 300 (rank: 200) | | |

- From each start, with today's policy: r1 1,117.5 s, r2 954.1, r3 920.2
  (real 1,083.7, in rank order), r1+ 907.3, r2+ 924.8, r3+ 902.6 (was
  1,101.9). r1 and r2 do not change. From r1's history Callisto's risk is
  3.0, so every order puts both long builds on luna, and the race at
  190 s splits them. From r2's, cockatrice already ranks first.
- `cargo test` holds the r3 case
  (`mixed2_r3_gives_cockatrice_luna_once_the_head_is_ordered`) and the
  placer's trial (`the_long_build_that_needs_a_machine_more_gets_it_first`).
- On `wide-today1`, today's policy still holds gate 2's bounds: -2.4,
  -5.4, +9.8, +2.5 and -2.8% by round, median round 2.8%, builds per
  machine within ±2 in every round, and 4 of 5 rounds within p5-p95 (r3's
  186.0 against a p5 of 188.9).
- **What is left is the estimates.** Cockatrice's Callisto estimate is
  1.4x low (767 s at r3 against 1,079 real). The bench's shared history
  learned it partly from the knee-1 rounds. Those de-crowd a run by
  charged cores over 4 (1.72 at the start of r1+'s cockatrice, with two
  small builds beside it), where today's policy re-crowds by charged cores
  over 6. A history learned under one knee is self-consistent, and the
  bench's mixed two. Rank order took the larger share of the loss.

**The knee, again, with the head ordered.** Knee 1 against today's,
paired: `mixed2` +0.1% [0.0, 0.1] (0.0% at 1.25), `wide-today1` +0.8%
[-0.1, 1.6] (+0.1% at 1.25), `mixed-1` -3.2% [-5.7, -0.6] (-0.9% at
1.25). With Callisto lost at 25 / 50 / 75%: `mixed2` 1,454.2 / 1,431.0 /
1,434.3 (today's 1,454.7 / 1,431.6 / 1,435.5), `wide-today1` 306.4 /
286.2 / 264.0 (309.8 / 299.5 / 273.2), `mixed-1` 1,907.8 / 1,977.5 /
2,022.4 (1,918.0 / 1,965.6 / 1,966.3). It is neutral on the two validated
sets with no loss. It gains 1-4% on `wide-today1` with Callisto lost. On
the rebuilt set it gains with no loss and loses up to 2.9% with one. The
default stays at 1.5. With races and hedges off as well, it is 3.1%
slower on `mixed2` and 4.1% slower on `mixed-1` at 1.25, so those stay.

#### Builds nothing has measured

From an empty history, mixed3's warm-up put rhystic-tracker, cockatrice
and pi-coding-agent on luna within 22 s. It then hedged a copy of each
onto Callisto, so both machines built the same two long builds for
1,450-1,720 s (1,726.5 s in all). mixed2's warm-up did the same (1,436.6
s), where Nix, which knows nothing either, split them (1,248.6 s). This is
also what a genuinely new big package looks like in daily use.

Why it happens:

- **Every unknown build looks the same.** A build history has never seen
  costs `History::typical_build`, or a 60 s prior before three builds
  have finished. Each is charged about a core.
- **Luna looks empty.** Luna probes 1.6x Callisto's speed, and six
  one-core builds fit under its knee (1.5 charged cores per physical
  core), so it takes them all.
- **Everything is the head.** All unknown builds tie on rank, so every
  one is within `hedge_share` of the top. Each is hedged as soon as
  Callisto has room.

**Reproduced.** `sim SET --cold` replays the warm-up from an empty
history. Two fixes to the simulator came first:

- **The set's own attrs.** The pinned DAGs had what triskaidekaphile read
  before `__json` was opened, so the replays charged caddy-cloudflare as
  serial where mixed3 gave it every core (`8abdeea`).
- **Ties in salted order.** Ties went in one fixed order by name. A real
  run's order follows its drv hashes, which the bench's salt makes new
  each run, so each seed now gets a fresh salt's order (`6e80dd9`).

The P10 and question 1 tables above are from before both fixes.

| warm-up | real | sim, today's before this change | second runs | long builds on one machine |
|---|---|---|---|---|
| mixed2 | 1,436.6 | 1,485.2 (1,408.5-1,562.0) | 6 | 49 of 50 replays |
| mixed3 | 1,726.5 | 1,296.4 (1,100.8-1,673.3) | 6 | 50 of 50 |

The sim shows both the stacking and the hedging. mixed3's real run is
above its p95. It hedged five copies onto Callisto at 45-117 s:
cockatrice, rhystic-tracker and pi-coding-agent, and two of the Go
providers. Why the replays don't reach 1,726.5 s is not established.

**What the derivation says doesn't separate them.** Neither long build is
`enableParallelBuilding`, read either way. The ones that are parallel are
the Go providers and caddy (27-328 s). The inputs' size doesn't separate
them either:

- rhystic-tracker's inputs are 1.10 GB in 4,724 paths, and cockatrice's
  0.16 GB in 4,454.
- agent-browser has 4,723 paths and builds in 5 s; fluxer has 0.68 GB and
  builds in 2 s.
- No set has a role step (the cold-build prior, above).

**What was tried.** Each idea is paired against today's code before this
change (`unknown_builds=charge`) over 50 salted seeds. A median is given
where an idea was dropped before it was paired.

| idea | what it did |
|---|---|
| an unknown build crowds as the whole machine | count-balances by probed speed, whatever the machine's size: mixed2 1,475.0, mixed3 1,285.1 (no gain), full2 115.6 against 109.0. full2 sent its configure builds to luna's disk |
| ...as half a machine's physical cores | the same on two 4-core machines; on saturn (8 cores) full2 134.9 |
| ...as a fixed number of cores | 3-4 cores is best. A size, not a share, so a 16-thread machine takes more before it crowds |
| charge it those cores too, so fewer start at once | wide gets worse (wide-today1 265.5, two1 211.3, full2 121.5) |
| no second run of an unknown build onto a machine running another | mixed's gain, but wide-set2 +74.9%: its luna made 30 s builds take 300 (gnused 2,073 s for real), and Callisto's races were the rescue |
| move it rather than copy it | mixed a few % better, wide-today1 254.5 and full2 142.0: short builds lose their work |
| no hedge where more builds tie at the top than there are machines | mixed -1% |

**The rule** (`unknown_builds=4`, the default; `charge` is the old
behaviour):

1. A build nothing has measured is taken to use 4 cores, at most its
   machine's, when the placer works out crowding for where it goes
   (`Placer::crowds`). Its charge, which admits it, stays the same. The
   long builds of these histories ran at 3.5-6.7 cores (cockatrice,
   rhystic-tracker, caddy-cloudflare); the wide set's at up to 2.2.
2. It is not hedged onto a machine running another such build. Straggler
   races, on their stricter margin, are left alone.
3. A race or hedge is costed at its charge (`place::Nth`). With the size
   on the copy too, the critical-path scenario (`src/drive/tests.rs`) held
   `c` on a machine 4x slower than its speed until 146 s instead of 36 s.
   wide-set2 went from +33.6% to +17.8%, three5 from +13.1% to +11.5%.
   With it, no golden log moves.

**Its parts**, paired against `charge`:

| | mixed2 | mixed3 | mixed-1 | wide-today1 | two1 | full2 | three5 | set2 |
|---|---|---|---|---|---|---|---|---|
| size only | -0.4% | -0.3% | -1.1% | -2.2% | -7.3% | -7.4% | +9.2% | -1.6% |
| hedge limit only | -15.9% | -8.3% | +3.1% | -0.5% | +13.1% | 0.0% | 0.0% | +32.4% |
| both (the rule) | -23.4% | -14.3% | -7.6% | -2.6% | -7.9% | -7.7% | +11.5% | +17.8% |

The size spreads unknown builds before they crowd, which is wide's gain.
The limit keeps a copy of one long build off the machine that has the
other. Each part alone misses the other's sets.

**Cold, every warm-up that replays** (50 salted seeds, credit 1):

| set | `charge` | the rule | paired [95%] |
|---|---|---|---|
| mixed2 | 1,485.2 (1,408.5-1,562.0) | **1,128.2 (868.9-1,426.9)** | -23.4% [-26.6, -20.2] |
| mixed3 | 1,296.4 (1,100.8-1,673.3) | **1,151.9 (851.0-1,570.2)** | -14.3% [-17.9, -10.6] |
| mixed-1 | 1,846.2 (1,557.6-2,235.1) | 1,661.6 (1,371.1-2,199.6) | -7.6% [-11.2, -3.7] |
| wide-today1 | 248.3 (221.8-276.3) | 235.6 (214.7-268.7) | -2.6% [-4.6, -0.5] |
| two1 | 197.5 (182.0-216.6) | 178.3 (159.9-211.7) | -7.9% [-10.5, -5.2] |
| full1 | 112.9 (105.9-131.0) | 101.5 (95.1-126.6) | -8.8% [-11.0, -6.4] |
| full2 | 109.0 (101.3-116.5) | 99.1 (92.3-119.4) | -7.7% [-9.7, -5.6] |
| crowd2 | 218.7 (203.8-248.9) | 191.8 (177.0-208.2) | -13.1% [-14.8, -11.3] |
| prio1 | 228.9 (205.9-256.4) | 198.3 (175.9-237.6) | -13.3% [-15.6, -11.0] |
| roots1 | 220.1 (209.1-234.9) | 192.7 (175.2-214.0) | -12.6% [-14.3, -11.0] |
| three1 | 115.1 (106.0-127.4) | 108.4 (99.5-126.3) | -5.1% [-7.3, -2.7] |
| three2 | 111.7 (98.5-136.5) | 105.2 (88.8-130.3) | -5.3% [-9.3, -1.1] |
| three3 | 111.4 (104.9-118.6) | 104.6 (94.5-124.2) | -4.9% [-7.1, -2.5] |
| three4 | 105.4 (98.2-113.2) | 95.5 (87.8-109.6) | -7.7% [-9.9, -5.3] |
| three5 | 120.2 (109.9-149.7) | 141.8 (104.2-184.4) | **+11.5% [6.4, 16.8]** |
| three6 | 112.5 (107.6-118.7) | 103.0 (99.1-118.0) | -7.6% [-8.7, -6.3] |
| crowd1 | 233.9 (223.2-245.6) | 213.0 (195.4-244.3) | -8.5% [-10.5, -6.6] |
| peer1 | 232.2 (220.6-245.7) | 208.4 (191.5-226.1) | -10.1% [-12.1, -8.0] |
| race1 | 215.8 (207.9-222.2) | 188.6 (176.6-201.2) | -12.2% [-13.3, -11.0] |
| ram2 | 333.0 (301.2-396.3) | 327.0 (255.8-463.7) | +0.5% [-4.6, 5.7] |
| ram3 | 217.8 (204.4-233.6) | 189.2 (172.6-203.8) | -14.1% [-15.4, -12.8] |
| set2 | 327.1 (316.0-332.4) | 351.3 (333.3-509.2) | **+17.8% [13.5, 22.5]** |

- **mixed.** Second runs go from a median 6 to 1. The stopped copies'
  cpu-seconds go from 15,090 to 3,081 (mixed2) and from 13,734 to 5,089
  (mixed3).
- **Where the long builds land.** mixed2's two long builds each win on a
  machine of their own in 41 of 45 replays, against 1 of 50; mixed3's in
  28 of 35, against 0 of 50. In the other 5 and 15 replays, one build alone
  is over half the run.
- **The two sets that lose are the two where luna was slower than its
  probe.** set2 is the luna disk that took gnused 2,073 s; its loss is the
  hedge limit (the size alone is -1.6%). three5 is the set where leaves
  sent to luna took 2-3x; its loss is the size (+9.2% alone), which
  spreads to luna by its probe.

**Warm rounds**, paired against `charge`, every start's seeds:

| | credit 1 | credit 1.25 |
|---|---|---|
| mixed2, 6 saved starts | 0.0% (median 932.4 s both) | 0.0% |
| mixed3, 6 saved starts | 0.0% | 0.0% |
| wide-today1, 5 saved starts | 0.0% | 0.0% |
| mixed-1 (histories rebuilt from a cold warm-up) | +0.2% [-2.0, 2.5] | +0.3% [-1.4, 2.0] |
| two1 (rebuilt) | +0.4% [-1.0, 1.8] | -1.0% [-2.2, 0.3] |
| full2 (rebuilt) | -3.2% [-3.9, -2.4] | +0.2% [-0.6, 0.9] |

From a saved history every build is measured, and no decision changes.

**At credit 1.25**, cold: mixed2 -25.6%, mixed3 -14.3%, two1 -7.6%, full2
-2.9%, wide-today1 -1.1% [-2.7, 0.7], and mixed-1 **+5.2% [1.2, 9.8]**.

**With Callisto lost** (`--lose 1`, medians at 25 / 50 / 75% of each
replay):

| | `charge` | the rule |
|---|---|---|
| mixed2, cold | 1,485.2 / 1,485.2 / 1,485.2 | 1,459.7 / 1,453.4 / 1,455.1 |
| mixed3, cold | 1,296.4 / 1,296.4 / 1,296.4 | 1,284.6 / 1,268.3 / 1,268.3 |
| mixed-1, cold | 1,955.7 / 1,937.6 / 1,937.6 | 1,954.7 / **2,237.4 / 2,298.8** |
| wide-today1, cold | 326.7 / 313.5 / 288.8 | 327.9 / 316.1 / 302.7 |
| mixed2, 6 saved starts | 1,454.7 / 1,431.6 / 1,435.5 | the same |
| wide-today1, saved starts | 309.8 / 299.5 / 273.2 | the same |
| mixed-1, rebuilt | 1,918.0 / 1,965.6 / 1,966.3 | 1,884.0 / 1,903.0 / 1,898.0 |

No job failed in any replay. The old policy's cold run had a copy of
everything on both machines, so losing one cost it nothing. On mixed2 and
mixed3 the rule still ends sooner at every loss point. On mixed-1 a late
loss redoes a long build, as question 3 found of the duplicates. Against
its no-loss gain (1,661.6 against 1,846.2) the rule is ahead unless
Callisto goes at 50-75% in more than about 36% of cold runs.

`cargo test` holds mixed3's case
(`mixed3s_warm_up_builds_its_long_builds_once_each`) and the placer's
(`builds_nothing_has_measured_spread_before_they_crowd`).

#### Keeping unknown long builds apart

mixed-cold1 (below, P13) put both long builds on luna at the start in 2
rounds of 3. P13's "69 of 80" counted where they *won*, and by that count
the bench split them in 3 of 3: in r2 and r3 cockatrice's hedge on
Callisto won. What cost those rounds was the start. cockatrice's run on
luna went on beside rhystic-tracker for 1,073 and 1,292 s until the
Callisto copy won. `sim --cold` now counts both. With the fixed sim
("Gate 2 from empty histories"), today's rule starts them apart in 29
of 50 (mixed2) and 12 of 33 (mixed3) replays, 41 of 83, and they win
apart in 71 of 83. So the replays were not far from the bench's 1 of 3
on where they start.

Nine variants of four ideas, each paired against today's rule over 50
salted seeds a set, judged in the fixed sim. "cold1" is mixed-cold1's six empty-history
starts in their recorded order, 300 replays. Cold is each set's warm-up
from an empty history; warm is from saved or rebuilt histories:

| idea | cold1 | mixed2 | mixed3 | mixed-1 | today1 | two1 | full2 | three5 | set2 | 22 cold sets better / worse |
|---|---|---|---|---|---|---|---|---|---|---|
| no second unknown on a machine while one that can start it runs none (`empty`) | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | +12.2 | **-7.1** | +1.8 | 1 / 8 |
| the same, counting only `enableParallelBuilding` unknowns | +1.9 | +0.1 | -0.5 | -0.1 | -0.9 | 0.0 | 0.0 | 0.0 | 0.0 | 0 / 0 |
| onto the machine running the fewest unknowns of those that can start it (`fewest`) | **+12.0** | -0.1 | -3.8 | +0.2 | -5.7 | +2.4 | +21.5 | +1.2 | +8.8 | 3 / 8 |
| an unknown sized at 3 cores, not 4 | -0.6 | +1.0 | -2.3 | +3.8 | +0.4 | +3.8 | -2.6 | +3.6 | +13.4 | 5 / 5 |
| ...at 6 | +7.9 | +5.2 | -1.0 | +4.4 | +1.6 | +2.3 | +13.6 | -0.6 | +7.3 | 0 / 11 |
| ...at 8 | +3.7 | +2.8 | +0.3 | +3.2 | -0.7 | +2.4 | +13.6 | +0.4 | +8.4 | 0 / 10 |
| a parallel unknown crowds as 4 cores, not its 8-core charge | +1.2 | -2.3 | -3.6 | +2.3 | -1.3 | 0.0 | 0.0 | 0.0 | 0.0 | 0 / 0 |
| a hedge of an unknown cuts the run it hedges where another unknown runs beside it | -0.2 | -1.3 | -0.6 | +1.7 | +8.2 | +2.1 | +30.8 | +11.1 | +6.1 | 1 / 20 |
| ...always | +55.6 | +35.1 | +17.5 | +37.8 | +21.8 | +5.1 | +34.1 | +12.2 | +7.5 | 0 / 22 |

Paired change in %, cold. Warm, every idea is 0.0 on mixed2's, mixed3's
and wide-today1's saved starts, since nothing is unmeasured there. On the
rebuilt histories: `empty` +5.4% on full2, `fewest` +6.6% on full2 and
+2.3% on mixed-1, the sizes +1.3 to +5.4% on full2 and two1, the move
+1.1 to +1.5% on full2.

None pays, so none is kept:
- **`empty` never acts on mixed.** By the time the long builds are
  placed, each machine already runs an unknown: in r2, cpa-prometheus on
  luna and pi-coding-agent on Callisto from the first admission. On the
  three-machine sets it sends unknowns to Callisto while saturn has room
  (full2 +12.2%). It is the one idea that helps three5 (-7.1% [-12.0,
  -2.3]), the set where leaves sent to luna took 2-3x, and it costs set2
  1.8%.
- **`fewest` acts, and splits the starts, but puts short builds on the
  slower machine.** cold1 is 12.0% [9.7, 14.4] later. On three5 it is
  +1.2% and on set2 +8.8%.
- **The size stays at 4 cores.** 3 helps full2 and three1-3 by 2-3% and
  costs set2 13.4% and two1 3.8%. 6 and 8 are worse on 10-11 of 22 sets.
- **Cutting the hedged run** was the remedy the bench suggested, and in
  both of its rounds the hedge copy won. But where a short build's hedge
  is cut, its work is lost: 20 of 22 cold sets end later.

With Callisto lost (`--lose 1`, cold), `empty` replays exactly as today's
rule on mixed2, mixed3, mixed-1 and wide-today1. On the medians at 25,
50 and 75%, `fewest` is 0.7-2.1% later on mixed2 and mixed3 at every
loss point, from 2.7% earlier to 4.9% later on mixed-1, and 0.3-2.5%
earlier on wide-today1.

What would split the long builds is knowing which are long, and nothing
in the derivation says (above). Each of these ideas trades that guess
against the short builds, and the short builds are most of every set.

## What it unlocks

These are the first three questions, each taking hours of bench time today
and minutes in the simulator. Each answer is a prediction, and one bench set
confirms or refutes it.

**1. Two long builds on two machines (`mixed-1`).** In r1 both ~2,000 s
builds started on Callisto, each charged 1.0 core. Both were hedged onto
luna at 331.9 s, and luna's copies won: cockatrice in 1,688 s and
rhystic-tracker in 1,719 s, with Callisto's still running at 2,020 and
2,051 s. In r2 and r3 the hedge started each on the other machine within
0-12 s, so for the whole run each machine built both packages: 2x the work
for one result. `70666d4` now plans the requests at 3.92 and 1.96 cores.
The questions: does that split them one per machine; is the hedge
(`HEDGE_SHARE = 0.97`, `run.rs:345`) worth it when the two heads of the
critical path are within 3% of each other and both are long; and what does
"one each, no hedge" cost against "both, hedged"? The sim replays mixed-1
with each and reports the makespan distribution. Today that takes 15 runs a
variant, 9 hours each.

**2. Race and hedge thresholds.** `STRAGGLER_FACTOR = 2.0`,
`STRAGGLER_MIN_OVER = 30 s`, `RACE_MARGIN = 0.5`, `HEDGE_SHARE = 0.97` and
`HEDGE_MARGIN = 1.5` (`run.rs:324-346`) came from a handful of rounds: "19
second runs in one set", and three cases of ncurses misplaced. mixed-1 r1
started 5 races and 2 hedges, so 7 of its 13 builds had a second copy
(agent-browser, cpa-prometheus, posthog-cli, caddy-cloudflare,
pi-coding-agent, then both long builds); r2 and r3 started 5 and 4. Each copy holds a slot and crowds its host. A sweep over the five
constants on every wide set and mixed-1, 50 seeds each, gives the frontier
between makespan and duplicated cpu-seconds. That is a few thousand
simulated runs, a minute of cpu.

**3. Losing a machine in the middle of a big build.** This is the project's
stated purpose, and the requeue path has never been benched. If a machine
goes away, `lose` (`run.rs:134`) reopens every finished job whose outputs
only it held and that something still needs, and `MAX_ATTEMPTS = 3`
(`run.rs:373`) bounds the retries. On mixed-1 and the wide sets, the sim
drops Callisto or saturn at 25%, 50% and 75% of the run. It answers: how
much a loss costs against a run without that machine; whether hedging the
long builds is the cheap insurance against it (which reverses question 1's
answer on a flaky pool); and whether copying outputs home early (`goes_home`,
`run.rs:86`) should cover more than roots and `preferLocalBuild` consumers.
For real, this would mean switching a machine off mid-run, many times over.

The next in line: easy backfilling against the strict cpu reservation
(`docs/explanation/scheduling.md`, "The reservation is strict"), once the
disk model makes the precompile bench replayable.

## Steps

Each step ends in something checkable, and no step needs the next one to
be useful.

0. **Bench recording (no `src/`).** `pool.sh` and `update.sh` copy the
   history before each run. Nix runs log `internal-json` with timestamps.
   *Check:* one `mixed` or `wide` set with `rN-*.history.json` and
   `rN-nix-*.events.jsonl`, giving per-build Nix start and end.
1. **Record v2** (after the record call-site work in `run.rs` lands).
   `plan`, `executors`, `history_sha256`, `events` and the job fields above.
   *Check:* a new `bench/sim/check_record.py` rebuilds the DAG from a v2
   record of a `wide` run and gets exactly what `dag_from_expr.py` gets; a
   `stream` deploy's record lists its growths.
2. **`Profile` split.** A pure refactor. *Check:* `cargo test`, clippy, and
   one `wide` run whose `place` lines read the same.
3. **`drive::Core` + `World`, `RealWorld`** (after the `history.rs` and
   `cost.rs` work lands). A move. *Check:* a test `World` scripted with
   completions gives the same event log as the move's parent commit, on the
   `sched.rs` test plans; and one `wide` run's first round is byte-identical
   to the run before the change, given the same history file.
4. **`SimWorld` + executor model, open loop.** *Check:* gate 1.
5. **Closed loop, `triskaidekaphile sim`.** *Check:* gate 2. Then
   `cargo test` replays `mixed-1`, `two1` and `full2` (a few seconds) and
   holds the makespan bounds, so a change that breaks the seam fails CI.
6. **Nix policy.** Start by checking goal order against the Nix source.
   *Check:* gate 3.
7. **Question 1**, then confirmation: the sim's predicted best variant and
   its predicted makespan are written down before one `mixed` bench set
   runs. *Check:* the set's median falls within the sim's 5th to 95th
   percentile for that variant.
8. **Disk model** (phase 2), with `precompile-disk-sweep` as its gate: the
   250 / 1,000 / unlimited ordering, 154.0 / 169.4 / 155.0 s.

## Predictions

Written before any bench set ran them. A prediction holds if the set's
median round falls within the sim's 5th to 95th percentile (step 7's
check). Each is the pooled replays of the set it names: every round, 50
seeds, credit 1. A variant other than today's needs a way to set the
policy on the real binary, which step 7 left out on purpose: `build`
always runs `Policy::default()`.

| # | set | variant | sim median | p5-p95 | also predicted |
|---|---|---|---|---|---|
| P1 | `mixed`, luna + Callisto, 3 rounds | today's | 1,727.5 s | 1,426.7-2,219.3 | the long builds win on different machines in about 60% of rounds |
| P2 | `mixed`, luna + Callisto, 3 rounds | one each, no second runs (`full_speed_per_core=1 race_margin=off idle_race_margin=off hedge_share=off`) | 1,520.5 s | 1,321.1-2,084.7 | different machines in nearly every round; 12% under P1 at credit 1, 2.5% over at 1.25 |
| P3 | `wide`, luna + Callisto, 5 rounds | today's | 223.3 s | 192.8-259.0 | 2 second runs a round, 280 cpu-seconds in losing copies; the sim errs slow (+5.9% on wide-today1's median round), so the lower half of the range |
| P4 | `wide`, luna + Callisto, 5 rounds | knee 1, no hedge (`full_speed_per_core=1 hedge_share=off`) | 215.7 s | 184.8-251.8 | 3.4% under P3 seed for seed; one set cannot resolve that, only the range |
| P5 | `mixed`, luna + Callisto, 3 rounds | knee 1, no hedge | 1,655.6 s | 1,313.7-2,182.6 | 4.7% under P1 seed for seed at credit 1, +0.2% at 1.25; with Callisto lost at 50-75% it is 6-7% over today's (question 3) |
| P6 | `mixed`, luna + Callisto, 3 rounds | knee 1 (`full_speed_per_core=1`), the all-round pick | 1,670.3 s | 1,393.6-2,222.0 | 3.2% under P1 seed for seed at credit 1, 0.8% at 1.25 |
| P7 | `wide`, luna + Callisto, 5 rounds | knee 1 | 217.7 s | 187.4-253.3 | 2.1% under P3 seed for seed at credit 1, 0.9% at 1.25 |
| P8 | `wide`, Callisto switched off at about 50% of each round, not back | today's | 290.4 s | 250.4-345.8 | no job fails; Nix in the same rounds does not finish within 2 hours unless its ssh gets `ServerAliveInterval` |
| P9 | `mixed`, Callisto switched off at about 50% of each round, not back | today's | 1,965.6 s | 1,602.0-2,941.7 | no job fails; P2's variant takes 2,268.2 (1,766.1-2,644.4) |
| P10 | the warm-up of P3's set (empty history) | today's | 227.3 s | 208.6-256.2 | a perfect cold prior would take 212.8 |
| P11 | `mixed`, luna + Callisto, 3 rounds, `TRISKAIDEKAPHILE_BENCH_VARIANTS="nix-pool-full triskaidekaphile-pool triskaidekaphile-pool+head_order=rank"` | today's (the head ordered) | 931.4 s | 851.8-1,135.5 | cockatrice wins on luna in every replay (300 of 300). Replayed from `mixed2`'s six saved starts, since a set's rounds start from what earlier rounds learned |
| P12 | P11's set | `head_order=rank` (before this change) | 1,049.6 s | 865.1-1,150.0 | cockatrice on luna in 67% of replays (200 of 300). P11 is 6.1% [5.1, 7.1] under it seed for seed, which one set cannot resolve: the check is each range, and where cockatrice goes |
| P13 | `mixed`, luna + Callisto, 3 rounds, every triskaidekaphile run from an empty history (`TRISKAIDEKAPHILE_BENCH_COLD=1`, below) | today's (`unknown_builds=4`) | 1,147.3 s | 861.7-1,514.1 | a median 1 second run a round; the two long builds win on machines of their own in most rounds (69 of the 80 replays that had two). Pooled over `sim 2026-12-12-mixed-mixed2 --cold` and `mixed3 --cold`, 100 replays |
| P14 | P13's set | `unknown_builds=charge` (before this change) | 1,446.8 s | 1,114.0-1,596.9 | a median 6 second runs a round; the long builds on one machine, each built on both (1 of 100 replays split). P13 is 19.0% [16.2, 21.6] under it seed for seed, and P13's median of 3 rounds is under P14's in 95% of draws of 3 from each, so unlike P11-P12 this set can resolve the order too |
| P15 | `mixed`, luna + Callisto, 3 rounds, every triskaidekaphile run from an empty history (`TRISKAIDEKAPHILE_BENCH_COLD=1`), as P13 but judged by the fixed sim | today's (`unknown_builds=4`) | 1,166.8 s | 871.6-1,512.4 | the long builds start on machines of their own in about half the rounds (41 of the 83 replays that had two) and win on machines of their own in most (71 of 83); a median 1 second run a round. Pooled over `sim 2026-12-12-mixed-mixed2 --cold` and `mixed3 --cold`, 100 replays, at `04e67ed`. mixed-cold1's real median (1,407.6) sits at the 88th percentile of this pool |
| P16 | P15's set | `unknown_builds=charge` | 1,448.1 s | 1,126.5-1,597.1 | the long builds start apart in 22 of 100 replays and win apart in 1 of 100; a median 6 second runs a round. P15 is 16.3% [14.1, 18.6] under it seed for seed, and P15's median of 3 rounds is under P16's in 93% of draws of 3 from each. mixed-cold1's real median (1,556.5) sits at the 89th percentile |

### P15 and P16: no candidate to bench

P15 and P16 were to pit today's rule against a way of keeping the long
builds apart. None of the nine tried paid in the fixed sim ("Keeping
unknown long builds apart"), so there is no candidate arm. They are P13
and P14 again, judged by the fixed sim, and the set that would check
them is the same command as below. Besides each median's range, it
checks where the long builds *start* (each round's first `start` of
cockatrice and rhystic-tracker): about half the rounds apart under
today's rule, about 1 in 5 under `charge`. mixed-cold1 already fits
both at its 88th-89th percentile and had them apart at the start in 1 of
3, so a second set would mostly add rounds to that count. It is not
worth 3 hours of luna and Callisto unless the next change to the
decisions also needs a cold set; then run it as that change's baseline.

### Benching P13 and P14

A set has one warm-up, so a cold run happens once a set. `bench/pool.sh`
with `TRISKAIDEKAPHILE_BENCH_COLD=1` starts every triskaidekaphile run,
warm-up or round, from an empty history. It writes the empty history to
the run's `rN-*.history.json`, so a replay knows the round started cold.
The salt still makes every build new to every store, and the warm-up
still warms the stores' inputs. Nix's warm-up is Nix from nothing, the
baseline mixed2's warm-up had (1,248.6 s):

```
TRISKAIDEKAPHILE_BENCH_COLD=1 \
TRISKAIDEKAPHILE_BENCH_RUN_TIMEOUT=3000 \
TRISKAIDEKAPHILE_BENCH_WARMUP="nix-pool-full" \
TRISKAIDEKAPHILE_BENCH_VARIANTS="triskaidekaphile-pool triskaidekaphile-pool+unknown_builds=charge" \
nix develop --command bench/pool.sh 3 bench/mixed.nix
```

That is 6 counted runs of 1,100-1,600 s each, and Nix's warm-up: about
2.5-3 hours. Each prediction holds if its variant's median round falls in
its p5-p95. Also check, from each round's log, where the two long builds
won, and the second runs it started (`raced`).

This was written when the sim replayed a round's plan in name order,
which a cold round's salt does not follow, so the check was against
`--cold`'s pooled range above, not gate 2. A replay now takes the
record's order ("Gate 2 from empty histories").

## Risks

- **The seam is a move into code that is changing.** Steps 1 and 3 wait for
  the history, cost and record work. If they land piecemeal, the extraction
  either waits or merges in conflict. It is the one point where this design
  depends on other people's timing.
- **A model that fits the sets but not the purpose.** All gates use luna,
  Callisto and saturn on 2026-12-09 to -11, mostly autotools C. Two big
  builds (mixed-1) is n = 8 for gate 1. A policy tuned in the sim can
  overfit those machines. Mitigation: every policy change is confirmed by one
  real set (step 7), and the confirmation is recorded against the sim's
  prediction, so the sim's own record of being right accumulates.
- **What the truth table doesn't know.** Counterfactuals put jobs on hosts
  where they never ran, and the per-host-pair fit decides those times. For
  mixed-1 that is exactly question 1 (cockatrice alone on luna was never
  recorded). The answer is reported with the share of its makespan that came
  from fitted times, not recorded ones.
- **Unmodelled causes.** Disk (`update-8`), the SSD's cleanup, the network
  (one `rustc` download at 1.8 MB/s for 147 s), and `two1`'s Callisto
  ncurses. Version 1 can't see them, and a policy whose effect works through
  them (`--net-slots`, the disk cap, prefetch) is out of scope until phase 2.
- **Nix's order is read from logs.** If goal order is not "depth, then
  name", gate 3(b) catches it in step 6 before any comparison is published.
