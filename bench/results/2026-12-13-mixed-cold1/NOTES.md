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
