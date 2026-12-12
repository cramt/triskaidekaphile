# mixed3: ordered head against rank order, `ee639a3`

`bench/pool.sh 3 bench/mixed.nix` on luna with Callisto. This set checks
docs/research/simulator.md's predictions P11 and P12, which were written
before it ran:
- **P11:** today's policy, which orders the ready head by when its last job
  ends.
- **P12:** `head_order=rank`.

It is the first set where each variant learns only from its own rounds (each
from the warm-up's history). Nix is left out; it took 2,032.8–2,049.9 s in
mixed2.

| | r1 | r2 | r3 | median | prediction |
|---|---|---|---|---|---|
| today's (ordered head) | 1,192.7 | 956.8 | **892.0** | 956.8 | P11: 931.4 (851.8–1,135.5) |
| `head_order=rank` | 1,002.4 | 967.0 | 902.0 | 967.0 | P12: 1,049.6 (865.1–1,150.0) |

**Both predictions hold on the median.** Both medians fall inside their
predicted ranges. P11's r1 is outside its range for the reason below.

**The set can't tell the two policies apart.** In all six counted runs, both
variants made the same placement: cockatrice on luna (845–925 s, 1,182 s in
r1 below), rhystic-tracker on Callisto (857–981 s). From these histories rank
order already gives cockatrice the faster machine. P12 predicted that in 67%
of replays; it happened 3 times in 3. The case the ordered head fixes, as in
mixed2 r1 and r3, never came up. Same placements leave the times to luna's
other load:

| luna's other load (cores, mean) | r1 | r2 | r3 |
|---|---|---|---|
| today's | 2.75 | 0.55 | 0.35 |
| `head_order=rank` | 1.11 | 1.22 | 0.41 |

P11's r1 ran with 2.75 cores of other work on luna (peaks of 6.7), and
cockatrice took 1,182 s instead of ~900. With it, P11's mean is 1,013.8 s
against P12's 957.1. Without it, r2 and r3 are 10 s apart each.

**The warm-up stacked everything (1,726.5 s).** Starting from an empty
history, tk put rhystic-tracker, cockatrice and pi-coding-agent on luna within
22 s, then hedged a copy of each onto Callisto. Both machines built the same
two long builds for ~1,450–1,720 s. A build nothing is known about looks the
same size as any other. Neither the ordered head nor the knee can help, and
the hedges turn the stacking into duplicate work. That is the next thing to
fix: unknown builds should spread across the machines.

**Simulator, gate 2** (`triskaidekaphile sim 2026-12-12-mixed-mixed3`,
today's policy):

| | r1 | r2 | r3 |
|---|---|---|---|
| real | 1,185.1 | 954.0 | 889.2 |
| sim median | 1,014.2 | 898.0 | 920.2 |
| off | −14.4% | −5.9% | +3.5% |
| real in sim p5–p95 | yes | yes | yes |
| builds per machine, real / sim | 6,7 / 8,5 | 11,2 / 11,2 | 9,4 / 9,4 |

- **Ranges:** all 3 rounds fall inside p5–p95.
- **Placements:** the long builds land the same in every replay, as they did
  for real.
- **Median round:** 5.9% off, just over mixed's 5% bound.
- **r1:** the sim is 14.4% fast. It replays the recorded owner readings
  but underestimates how much 2.75 cores of other work slowed cockatrice.
