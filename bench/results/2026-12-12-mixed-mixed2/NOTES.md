# mixed2: the owner's packages, two machines, `4dcebef`

`bench/pool.sh 3 bench/mixed.nix` on luna with Callisto. The set confirms
docs/research/simulator.md's predictions P1 (today's policy) and P2
(`full_speed_per_core=1`, no races or hedges). The run records' `policy`
field shows each variant ran with its settings.

| | r1 | r2 | r3 | mean |
|---|---|---|---|---|
| `nix build`, max-jobs = threads | 2,032.8 | 2,033.7 | 2,049.9 | 2,038.8 |
| triskaidekaphile, today's policy | 1,166.6 | 997.6 | 1,092.9 | 1,085.7 |
| triskaidekaphile, knee 1, no races or hedges | **1,068.4** | **873.6** | **1,088.5** | **1,010.2** |

No run overlapped a daemon GC.

**Against Nix, Nix takes 1.88x as long.** In every round it put cockatrice,
rhystic-tracker and caddy all on Callisto. It ran the two ~2,000 s builds
side by side while luna sat idle, as it did in mixed-1.

**Knee 1 beat today's policy in 3 of 3 rounds, by 7% on the mean.** Where the
gap came from, using the three longest builds:
- **r1:** today's policy started both long builds on luna at t = 0. It raced
  rhystic-tracker onto Callisto at 190 s, and that copy won (850 s), so
  cockatrice ended at 1,163 s. Knee 1 split them from the start: cockatrice
  on Callisto (1,060 s), rhystic-tracker on luna (876 s).
- **r2:** both split them. Today's policy put caddy on Callisto next to
  rhystic-tracker (981 s); knee 1 put caddy on luna, and rhystic-tracker took
  842 s.
- **r3:** both made the same placements and finished 4 s apart.

The warm-ups started from an empty history. tk stacked both long builds on
luna there too, then hedged copies onto Callisto, and took 1,436.6 s against
Nix's 1,248.6 (Nix happened to split them that time).

**The placer doesn't give the longest build its fastest machine.** cockatrice
took 781–870 s on luna and 1,060–1,079 s on Callisto. In r3 both variants sent
it to Callisto, and in r1 knee 1 did. With it on luna, those rounds would
likely have ended near 900 s.

*Later:* rhystic-tracker ranked first in those rounds and took luna as the
first long build placed. Ordering the jobs near the top rank by when the
last of them ends puts cockatrice on luna from all six saved histories,
and the replays end at a median 931.4 s against 1,049.6
(docs/research/simulator.md, "The head's order").

**The predictions: right in direction, wrong in level.**
- **P1** predicted 1,727.5 s (1,426.7–2,219.3); real mean 1,085.7.
- **P2** predicted 1,520.5 s (1,321.1–2,084.7); real mean 1,010.2.
- **The gap:** the sim predicted 12% between them at one model core per
  physical core, against 7% measured. It also predicted that P2 loses by
  2.5% at 1.25 model cores per physical core, and P2 won.
- **Why both fall below their ranges:** the sim's truth table for mixed
  comes from mixed-1. There, the two long builds always overlapped on one
  machine and took 1,700–2,000 s. Here they took 794–1,163 s.

**Simulator, gate 2 on this set** (`triskaidekaphile sim
2026-12-12-mixed-mixed2`, today's policy):

| | r1 | r2 | r3 |
|---|---|---|---|
| real | 1,163.5 | 994.8 | 1,083.7 |
| sim median | 1,251.1 | 1,397.5 | 1,239.7 |
| off | +7.5% | +40.5% | +14.4% |
| replaying the round's own schedule | +0.9% | +3.9% | +7.6% |

- **The executor model holds:** replaying each round's own schedule lands
  within 0.9–7.6%.
- **The replayed decisions don't.** The sim's runs of the real decision code
  spread from 856 to 2,110 s and stack the long builds more often than the
  real runs did.
- **Gate 2 fails here** (median round +14.4%, against 5% for mixed). The
  cause is open. Candidates are the load readings the model generates and
  the speed probe at the start of each run.

*Later: the cause was the history.* The replay rebuilt each round's history
from empty, replaying only today's policy's rounds. The real rounds read
one history file that both variants wrote, so r2 started from what r1's
knee-1 run had learned. Replayed from the saved `rN-*.history.json`, with
the recorded owner readings and the variant rounds in the truth, each
round's first admission matches its record decision for decision (15 of
15 placements, every term), and the rounds land at:

| | r1 | r2 | r3 |
|---|---|---|---|
| real | 1,163.5 | 994.8 | 1,083.7 |
| sim median | 1,117.8 | 954.1 | 1,107.0 |
| off | -3.9% | -4.1% | +2.1% |
| real in sim p5–p95 | yes | yes | yes |
| builds per machine, real / sim | 2,11 / 2,11 | 4,9 / 4,9 | 11,2 / 11,2 |

Gate 2 holds on this set. docs/research/simulator.md ("Gate 2 from saved
histories") has which part of the fix moved what.
