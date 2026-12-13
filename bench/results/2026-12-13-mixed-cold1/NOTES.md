# mixed-cold1: unknown builds, `c9704e8`

`TRISKAIDEKAPHILE_BENCH_COLD=1 bench/pool.sh 3 bench/mixed.nix` on luna with
Callisto. Every triskaidekaphile run started from an empty history (each
round's `rN-*.history.json` has 0 jobs), the case of a new big package. This
set checks docs/research/simulator.md's predictions P13 and P14, written
before it ran:
- **P13:** today's rule. A build nothing has measured is sized at 4 cores
  for placement, and isn't hedged onto a machine running another such build.
- **P14:** `unknown_builds=charge`, the old behaviour.

Nix's warm-up took 2,036.0 s, both long builds on Callisto as always.

| | r1 | r2 | r3 | median | mean | prediction |
|---|---|---|---|---|---|---|
| today's rule | **883.8** | **1,407.6** | **1,527.9** | 1,407.6 | 1,273.1 | P13: 1,147.3 (861.7–1,514.1) |
| `unknown_builds=charge` | 1,536.6 | 1,587.2 | 1,556.5 | 1,556.5 | 1,560.1 | P14: 1,446.8 (1,114.0–1,596.9) |

Other load was low in every run: 0.39–0.77 cores on luna, 0.17–0.33 on
Callisto.

**The rule won 3 of 3 rounds**, 18.4% on the mean, against the 19.0%
predicted. Both medians fall inside their predicted ranges. Every P14 round
is inside its range; P13's r3 is 14 s above its p95.

**The win came from one split in three, not the predicted 69 of 80.**
- **r1:** the rule split the long builds from the start (cockatrice on
  luna, rhystic-tracker on Callisto, 1 second run).
- **r2:** cockatrice and rhystic-tracker both started on luna at 62 s.
  cockatrice was hedged onto Callisto 8 s later, and that copy won at
  1,135 s.
- **r3:** caddy, cockatrice and rhystic-tracker started on luna within
  19 s, and cockatrice was hedged at 228 s.
- **P14:** it stacked all the big builds on luna in every round and
  hedged both long ones.

**Why luna takes them:** to an unknown build luna looks quicker. r3's first
placement has luna's run term at 35.3 s against Callisto's 53.3, from the
speed probe. At 4 cores each and 1.5 charged cores per physical core,
luna's 8 threads hold three unknowns before anything goes to Callisto. So
the long builds share luna whenever they come early in the salted order.

**Simulator** (`triskaidekaphile sim 2026-12-13-mixed-cold1`):

| | r1 | r2 | r3 |
|---|---|---|---|
| real | 881.1 | 1,404.7 | 1,525.1 |
| sim median | 940.6 | 940.6 | 942.3 |
| off | +6.8% | −33.0% | −38.2% |
| replaying the round's own schedule | +4.9% | +5.4% | +1.5% |

- **The executor model holds:** replaying each round's own schedule lands
  within 1.5–5.4%.
- **The cold decisions don't.** The sim's replays split the long builds
  where the real code, from the same empty history, stacked them twice out
  of three. A round starting from an empty history should match its first
  admission exactly. Finding where it doesn't is the next step, and it
  explains why the sim's split rate was too optimistic.

**Why the cold decisions differed** (after the set, offline). From an
empty history every build ties on rank, and the replay was missing two
of the record's tie-breakers:
- **The plan's order.** Ties go by node id, which follows the drv paths
  and so the salt. The replay used name order.
- **The `.drv` copy to Callisto.** Each salted `.drv` is new to
  Callisto, so the real placer adds `5 ms + bytes / 20 MB/s` of `ship`
  there (2,088-7,512 bytes). The replay held every `.drv` everywhere.
  When everything else ties, those microseconds choose the head's order.

With both, the sim's first admissions match the record, 13 of 13
placements with every term (docs/research/simulator.md, "Gate 2 from
empty histories"). After that the rounds still diverge:

| | r1 | r2 | r3 |
|---|---|---|---|
| real | 881.1 | 1,404.7 | 1,525.1 |
| sim median | 959.7 | 1,133.5 | 982.7 |
| off | +8.9% | −19.3% | −35.6% |
| long builds split | 35 of 50 | 46 of 50 | 38 of 50 |

r2 and r3 put the long builds on luna because short builds kept ending
there while an 8-core unknown held Callisto. In the model those
1-11 s builds vary by σ 0.8, and the replays stack the long builds that
way in 8-30% of seeds.

**Started apart against won apart.** P13's "69 of 80" counted where the
long builds *won*. By that count this set split them 3 of 3: in r2 and
r3 cockatrice's hedge on Callisto won (at 1,135 and 1,299 s). What
differs is where they *started*. Both started on luna, and cockatrice's
run there kept sharing luna with rhystic-tracker until the Callisto
copy won. `sim --cold` now counts both. The fixed sim starts them apart
in 41 of 83 replays of mixed2's and mixed3's warm-ups, and they win apart
in 71 of 83. Nine ways to keep them apart were tried in the sim
(docs/research/simulator.md, "Keeping unknown long builds apart"); none
pays.
