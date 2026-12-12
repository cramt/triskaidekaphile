# wide-today1: two machines, `96d07cb`

`bench/pool.sh 5 bench/wide.nix` on luna with Callisto (saturn left out by
name). The first set run by the code after the day's model fixes:
- remote cpu measured;
- memory and disk from the patched daemon;
- cpu paired with its walls;
- steps keyed by role;
- crowding at 1.5 per core;
- structured attrs read from `__json`;
- build dirs in RAM when they fit.

Every round kept the history it started from (`rN-*.history.json`) and Nix's
timed build events (`rN-nix-*.events.jsonl`).

| | r1 | r2 | r3 | r4 | r5 | mean |
|---|---|---|---|---|---|---|
| `nix build`, max-jobs = threads | (wedged) | 269.5 | 274.1 | 274.8 | 280.3 | 274.7 |
| triskaidekaphile, RAM when it fits | 228.5 | 226.2 | 189.1 | 199.0 | 210.2 | **210.6** |
| triskaidekaphile, build dirs on disk | 268.1 | 198.4 | 197.6 | 196.8 | 210.3 | 214.2 |

Nix takes 1.30x as long as triskaidekaphile: 274.7 s against 210.6, and
against 206.1 over the same rounds r2–r5. Both triskaidekaphile variants beat
Nix in every round they shared.

**RAM against disk: no difference on a quiet luna.** Across the 17 builds
luna ran at least twice each way in r2–r5, the geometric mean of the RAM/disk
ratio is 0.967. Per build it ranges from 0.72 (libxml2) to 1.30 (nettle),
which is noise at n = 2–4. That matches `ram3`: the 2.4x of `ram1` came under
load from other sessions. In r1, 27 builds started 30 times in RAM and none
fell back to disk. The decision is safe; whether it pays waits for a set with
luna under load.

**r1's Nix run wedged.** 6,232 `deleting` lines in its log: luna's daemon ran
an automatic GC mid-run (its root SSD was 88% full). After it, Nix's `mpfr`
"building" line had no builder process for 10 minutes, and the run was killed
at 953.5 s. Before r2, /tmp on luna's root was cleared of 38 GiB of stale
cargo targets (22.2 → 60.7 GiB free). nixconf a1c41b36 ages luna's /tmp at 3
days so it does not fill again.

**Simulator, gate 2** (`triskaidekaphile sim 2026-12-12-wide-today1`, 50
seeds), replaying the RAM variant:

| | r1 | r2 | r3 | r4 | r5 |
|---|---|---|---|---|---|
| real | 224.4 | 222.7 | 186.0 | 195.7 | 207.1 |
| sim median | 229.9 | 224.5 | 223.2 | 216.3 | 219.3 |
| off | +2.4% | +0.8% | +20.0% | +10.5% | +5.9% |
| real in sim p5–p95 | yes | yes | no | yes | yes |
| builds per machine, real / sim | 18,9 / 15,12 | 16,11 / 16.5,10.5 | 14,13 / 16,11 | 15,12 / 16,11 | 15,12 / 15,12 |

- The median round is 5.9% off, within the 10% bound.
- Every round is within the 25% bound.
- 4 of 5 rounds fall inside p5–p95, against a bound of 80%.
- 4 of 5 rounds have builds per machine within ±2.
- 0% of build-seconds are fitted.

The simulator is slow in every round, so its predictions here are
conservative. The real times are the run records' own walls, which leave out
pool.sh's startup.

*Later, replayed from each round's saved history* (the replay above rebuilt
it from empty, which this set made unnecessary): -0.2%, -4.8%, +9.7%,
+2.4% and -2.5%; the median round (r5) is 2.5% off, the worst (r3) 9.7%;
4 of 5 rounds fall inside p5–p95 (r3's 186.0 against a p5 of 189.2); every
round has builds per machine within ±1. Each round's first admission
matches its record decision for decision (34 of 34 placements, every term).
The sim is no longer slow in every round.

