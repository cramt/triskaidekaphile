//! The simulator's checks against the recorded sets
//! (`docs/research/simulator.md`, "Validation"), as numbers.

use std::fmt;

use super::closed;
use super::open::{self, Prediction};
use super::set::{Round, Set};

/// The wide sets of 10 December with three rounds or more, as
/// `fit_contention.py '2026-12-1*-wide-*'` takes them.
pub fn wide_sets() -> Vec<String> {
    let dir = super::set::repo().join("bench/results");
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_str().map(String::from))
        .filter(|n| n.starts_with("2026-12-1") && n.contains("-wide-"))
        .collect();
    out.sort();
    out
}

/// Quantiles of the error ratio.
#[derive(Debug, Clone, Copy)]
pub struct Spread {
    pub n: usize,
    pub median: f64,
    pub p90: f64,
}

impl Spread {
    pub fn of(errors: &[f64]) -> Spread {
        let mut e: Vec<f64> = errors.iter().map(|x| x.ln()).collect();
        e.sort_by(f64::total_cmp);
        // the fit script's quantile: the element at q (n - 1), rounded down
        let q = |x: f64| {
            e.get((x * (e.len().max(1) - 1) as f64) as usize)
                .map_or(f64::NAN, |v| v.exp())
        };
        Spread {
            n: e.len(),
            median: q(0.5),
            p90: q(0.9),
        }
    }
}

impl fmt::Display for Spread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "n={:4} median x{:.3} p90 x{:.3}",
            self.n, self.median, self.p90
        )
    }
}

/// Gate 1 over some sets: every round held out in turn, its builds
/// predicted from the others with placements forced.
pub fn gate1(sets: &[Set], only: Option<&[&str]>, credit: f64) -> (Spread, Vec<Prediction>) {
    let preds: Vec<Prediction> = sets
        .iter()
        .filter(|s| s.runs.len() >= 3)
        .flat_map(|s| open::leave_one_out(s, credit))
        .filter(|p| only.is_none_or(|o| o.iter().any(|n| p.name.starts_with(n))))
        .collect();
    let errors: Vec<f64> = preds.iter().map(Prediction::error).collect();
    (Spread::of(&errors), preds)
}

/// One of gate 1's groups, and the bounds the doc set for it from what the
/// fit script reached, with margin.
pub struct Gate1 {
    pub group: &'static str,
    pub sets: Vec<String>,
    /// Only builds whose name starts with one of these.
    pub only: Option<&'static [&'static str]>,
    pub median: f64,
    pub p90: Option<f64>,
}

pub fn gate1_groups() -> Vec<Gate1> {
    vec![
        Gate1 {
            group: "wide",
            sets: wide_sets(),
            only: None,
            median: 1.10,
            p90: Some(1.35),
        },
        Gate1 {
            group: "two1",
            sets: vec!["2026-12-10-wide-two1".into()],
            only: None,
            median: 1.12,
            p90: Some(1.60),
        },
        Gate1 {
            group: "mixed-1, the two long builds",
            sets: vec!["2026-12-11-mixed-1".into()],
            only: Some(&["cockatrice", "rhystic-tracker"]),
            median: 1.10,
            p90: None,
        },
    ]
}

/// Each group's spread, and whether it is within its bounds.
pub fn check_gate1(credit: f64) -> Result<Vec<(Gate1, Spread, bool)>, String> {
    gate1_groups()
        .into_iter()
        .map(|g| {
            let sets = g
                .sets
                .iter()
                .map(|n| Set::load(n))
                .collect::<Result<Vec<_>, _>>()?;
            let (s, _) = gate1(&sets, g.only, credit);
            let ok = s.n > 0 && s.median <= g.median && g.p90.is_none_or(|p| s.p90 <= p);
            Ok((g, s, ok))
        })
        .collect()
}

/// Gate 2 for one set: each round replayed `seeds` times with the real
/// decisions (`closed::judge`).
pub struct Gate2 {
    pub set: String,
    pub judged: Vec<closed::Judged>,
    /// How far the median round's sim median may be from it.
    pub median_bound: f64,
    pub first: Option<closed::FirstRound>,
    /// Each round's first admission from its saved history, where the
    /// bench kept one: these must match their records exactly.
    pub saved_first: Vec<closed::FirstRound>,
}

/// A single round may be off by this much.
pub const ROUND_BOUND: f64 = 0.25;
/// This share of rounds falls within the sim's 5th to 95th percentile.
pub const WITHIN_SHARE: f64 = 0.8;
/// Builds per executor, either way.
pub const BUILDS_BOUND: f64 = 2.0;

/// The sets gate 2 uses, and the bound on each one's median round:
/// mixed-1's makespan is its two long builds, which gate 1 covers.
pub fn gate2_sets() -> Vec<(&'static str, f64)> {
    vec![
        ("2026-12-11-mixed-1", 0.05),
        ("2026-12-10-wide-two1", 0.10),
        ("2026-12-10-wide-full1", 0.10),
        ("2026-12-10-wide-full2", 0.10),
        ("2026-12-10-wide-three6", 0.10),
        // each round started from its own saved history
        ("2026-12-12-mixed-mixed2", 0.05),
        ("2026-12-12-wide-today1", 0.10),
    ]
}

impl Gate2 {
    pub fn run(name: &str, median_bound: f64, seeds: u64) -> Result<Gate2, String> {
        let set = Set::load(name)?;
        Ok(Gate2 {
            set: name.to_string(),
            judged: closed::judge(&set, seeds, closed::Decide::AsRan, Default::default()),
            median_bound,
            first: closed::warmup_first_round(&set),
            saved_first: set
                .rounds()
                .filter_map(|r| closed::first_round_saved(&set, r))
                .collect(),
        })
    }

    /// The round whose real makespan is the set's median.
    pub fn median_round(&self) -> &closed::Judged {
        let mut v: Vec<&closed::Judged> = self.judged.iter().collect();
        v.sort_by(|a, b| a.real.total_cmp(&b.real));
        v[(v.len() - 1) / 2]
    }

    /// Every saved round's first admission placed what its record did,
    /// where it did, with the same terms.
    pub fn saved_first_exact(&self) -> bool {
        self.saved_first
            .iter()
            .all(|f| f.differences.is_empty() && f.same_terms == f.placed)
    }

    pub fn median_ok(&self) -> bool {
        self.median_round().off() <= self.median_bound
    }

    pub fn worst(&self) -> f64 {
        self.judged
            .iter()
            .map(closed::Judged::off)
            .fold(0.0, f64::max)
    }

    pub fn within(&self) -> usize {
        self.judged.iter().filter(|j| j.within()).count()
    }

    /// Rounds whose every executor got within `BUILDS_BOUND` of its
    /// recorded builds.
    pub fn builds_ok(&self) -> usize {
        self.judged
            .iter()
            .filter(|j| {
                j.builds()
                    .iter()
                    .zip(&j.real_builds)
                    .all(|(s, &r)| (s - r as f64).abs() <= BUILDS_BOUND)
            })
            .count()
    }
}

/// Gate 2's last part: `two1` from an empty history, in order, with only
/// the history differing from round to round. The medians of rounds 1-2
/// and 4-5, simulated and real.
pub struct Trend {
    pub sim_early: f64,
    pub sim_late: f64,
    pub real_early: f64,
    pub real_late: f64,
    /// Of the seeds, the share whose rounds 4-5 were slower than 1-2.
    pub slower_share: f64,
}

pub fn trend(seeds: u64) -> Result<Trend, String> {
    let set = Set::load("2026-12-10-wide-two1")?;
    let t = closed::trend(&set, seeds);
    let at = |r: u32| &t.iter().find(|x| x.0 == Round::Nth(r)).expect("a round").1;
    let real = |r: u32| {
        set.runs
            .iter()
            .find(|x| x.round == Round::Nth(r))
            .expect("a round")
            .makespan
    };
    let mean2 = |a: &[f64], b: &[f64]| -> Vec<f64> {
        a.iter().zip(b).map(|(x, y)| (x + y) / 2.0).collect()
    };
    let early = mean2(at(1), at(2));
    let late = mean2(at(4), at(5));
    Ok(Trend {
        sim_early: super::truth::median(&early),
        sim_late: super::truth::median(&late),
        real_early: (real(1) + real(2)) / 2.0,
        real_late: (real(4) + real(5)) / 2.0,
        slower_share: early.iter().zip(&late).filter(|(e, l)| l > e).count() as f64
            / early.len().max(1) as f64,
    })
}

/// Gate 3: Nix on the same executor model.
pub struct Gate3 {
    /// The per-remote-build overhead fitted on `full1`.
    pub overhead: f64,
    /// (set, real mean wall of its steady Nix rounds, sim median, the sim
    /// with no noise).
    pub makespans: Vec<(String, f64, f64, f64)>,
    /// `full2` r1's first wave: builds, and how many the hook put where
    /// the log has them, fed the log's order and the simulated order.
    pub wave: usize,
    pub wave_hook: usize,
    pub wave_sim: usize,
    /// `three6`, whose Nix had the deployed machines file (Callisto at 2
    /// slots, saturn at 4), against `full1`'s, with every machine at its
    /// threads.
    pub deployed: f64,
    pub full: f64,
    /// (set, triskaidekaphile's median over its rounds, Nix's), simulated.
    pub versus: Vec<(String, f64, f64)>,
}

/// Nix's steady rounds: all but the warm-up, and two1's r5, which ran
/// 217.0 s against 190.6-191.7 for the rest.
fn steady_nix_wall(set: &Set) -> f64 {
    let xs: Vec<f64> = set
        .nix_runs
        .iter()
        .filter(|r| r.round != Round::Warmup)
        .filter(|r| !(set.name.ends_with("two1") && r.round == Round::Nth(5)))
        .map(|r| r.wall)
        .collect();
    xs.iter().sum::<f64>() / xs.len().max(1) as f64
}

pub fn gate3(seeds: u64) -> Result<Gate3, String> {
    use super::nix::{self, Pool, Variant};
    use super::truth::{Truth, noise};
    let load = |n: &str| -> Result<(Set, Truth, super::truth::Noise), String> {
        let s = Set::load(n)?;
        let t = s.truth(None, &s.siblings());
        let z = noise(&s);
        Ok((s, t, z))
    };
    let (full1, t1, z1) = load("2026-12-10-wide-full1")?;
    let pool1 = Pool::of(&full1, Variant::Full)?;
    let overhead = nix::calibrate(&full1, &pool1, &t1, &z1, seeds, steady_nix_wall(&full1));
    let mut makespans = Vec::new();
    let mut versus = Vec::new();
    for name in [
        "2026-12-10-wide-full1",
        "2026-12-10-wide-full2",
        "2026-12-10-wide-two1",
        "2026-12-11-mixed-1",
    ] {
        let (set, truth, z) = load(name)?;
        let pool = Pool::of(&set, Variant::Full)?;
        let sim = nix::median_makespan(&set, &pool, &truth, &z, seeds, overhead);
        let quiet = nix::run(
            &set.dag,
            &pool,
            &truth,
            &super::truth::Noise::none(),
            0,
            overhead,
        )
        .makespan;
        makespans.push((name.to_string(), steady_nix_wall(&set), sim, quiet));
        if name.ends_with("full2") || name.ends_with("two1") {
            let tk: Vec<f64> =
                closed::judge(&set, seeds, closed::Decide::AsRan, Default::default())
                    .iter()
                    .map(closed::Judged::median)
                    .collect();
            versus.push((name.to_string(), super::truth::median(&tk), sim));
        }
    }
    let (full2, t2, z2) = load("2026-12-10-wide-full2")?;
    let pool2 = Pool::of(&full2, Variant::Full)?;
    let log = &full2
        .nix_runs
        .iter()
        .find(|r| r.round == Round::Nth(1) && r.variant == "nix-pool-full")
        .ok_or("full2 has no nix-pool-full r1")?
        .builds;
    let sim_wave = nix::first_wave(&nix::run(&full2.dag, &pool2, &t2, &z2, 0, overhead), &pool2);
    let logged: Vec<&(String, Option<String>)> = log
        .iter()
        .filter(|(n, _)| sim_wave.contains_key(n))
        .collect();
    let order: Vec<String> = logged.iter().map(|(n, _)| n.clone()).collect();
    let hooked = nix::hook_in_order(&pool2, &order);
    let wave_hook = logged
        .iter()
        .zip(&hooked)
        .filter(|((_, m), h)| m == *h)
        .count();
    let wave_sim = logged
        .iter()
        .filter(|(n, m)| sim_wave.get(n) == Some(m))
        .count();
    let (three6, t6, z6) = load("2026-12-10-wide-three6")?;
    let deployed = Pool::of(&three6, Variant::Deployed)?;
    Ok(Gate3 {
        overhead,
        makespans,
        wave: sim_wave.len(),
        wave_hook,
        wave_sim,
        deployed: nix::median_makespan(&three6, &deployed, &t6, &z6, seeds, overhead),
        full: nix::median_makespan(&full1, &pool1, &t1, &z1, seeds, overhead),
        versus,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wide sets' 1,757 builds are the fit script's: the same rounds
    /// (warm-ups included) and the same filter.
    /// The real decisions replay mixed-1, two1 and full2 against the model
    /// and land within a quarter of every recorded round, and the wide
    /// sets' median rounds within gate 2's 10%: a change that breaks the
    /// seam between the decisions and a world (a launch lost, a clock that
    /// does not move, a cancel never handed back) fails here. Gate 2 as a
    /// whole does not hold on these version 1 sets (docs/research/
    /// simulator.md, "As built (step 5)"); `triskaidekaphile sim gates`
    /// prints it.
    #[test]
    fn replays_land_near_every_recorded_round() {
        for (name, median_bound) in [
            ("2026-12-11-mixed-1", ROUND_BOUND),
            ("2026-12-10-wide-two1", 0.10),
            ("2026-12-10-wide-full2", 0.10),
        ] {
            let g = Gate2::run(name, median_bound, 4).unwrap();
            for j in &g.judged {
                assert!(
                    j.off() <= ROUND_BOUND,
                    "{name} {}: real {:.1}, sim {:?}",
                    j.round.tag(),
                    j.real,
                    j.sims
                );
                let all: usize = j.real_builds.iter().sum();
                assert!(
                    j.sim_builds.iter().all(|b| b.iter().sum::<usize>() == all),
                    "{name} {}: a replay built {:?} of {all}",
                    j.round.tag(),
                    j.sim_builds
                );
            }
            assert!(
                g.median_ok(),
                "{name}: median round {:.1}% off",
                100.0 * g.median_round().off()
            );
        }
    }

    /// Nix's hook, fed `full2` r1 in the order its goals wake, puts each of
    /// the first wave's 19 builds where the log has them, and Nix on the
    /// model takes `full2` to within 5% of its 120.2 s.
    #[test]
    fn a_round_replayed_from_its_saved_history_decides_its_first_admission_as_it_did() {
        // 62 placements over 11 rounds of three sets, every term to 0.1%:
        // given what the round read, the decisions are the record's, so a
        // replay that differs from the round later differs in the model.
        // mixed-cold1's rounds started from empty histories, where every
        // build ties on rank and on most terms: they hold only with the
        // record's tie order and each `.drv`'s copy to Callisto costed
        for name in [
            "2026-12-12-mixed-mixed2",
            "2026-12-12-wide-today1",
            "2026-12-13-mixed-cold1",
        ] {
            let set = Set::load(name).unwrap();
            let firsts: Vec<_> = set
                .rounds()
                .map(|r| closed::first_round_saved(&set, r).expect("a saved history"))
                .collect();
            assert!(!firsts.is_empty());
            for f in firsts {
                assert!(
                    f.differences.is_empty() && f.same_terms == f.placed,
                    "{name}: {:?}",
                    f.differences
                );
            }
        }
    }

    #[test]
    fn mixed2_replayed_from_its_saved_histories_lands_within_its_bound() {
        // from an empty history the median round was 14.4% off and r2 40.5%
        let g = Gate2::run("2026-12-12-mixed-mixed2", 0.05, 8).unwrap();
        assert!(
            g.median_ok() && g.worst() <= ROUND_BOUND && g.builds_ok() == g.judged.len(),
            "{:?}",
            g.judged
                .iter()
                .map(|j| (j.real, j.median(), j.builds()))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn mixed2_r3_gives_cockatrice_luna_once_the_head_is_ordered() {
        // r3 ran in rank order: rhystic-tracker took luna, cockatrice went
        // to Callisto (1,079 s there against 781-870 on luna), the round
        // took 1,083.7 s
        use crate::policy::Policy;
        let set = Set::load("2026-12-12-mixed-mixed2").unwrap();
        let r3: Vec<_> = set.rounds().filter(|r| r.round == Round::Nth(3)).collect();
        let cockatrice_on = |p: Policy| {
            let j = &closed::judge_these_for_test(&set, &r3, 4, p)[0];
            let on: Vec<usize> = j
                .long_on
                .iter()
                .flatten()
                .filter(|(n, _)| n.starts_with("cockatrice"))
                .map(|&(_, on)| on)
                .collect();
            (on, j.median())
        };
        let (on, ranked) = cockatrice_on(Policy::with(["head_order=rank"]).unwrap());
        assert!(on.iter().all(|&e| e == 1), "{on:?}");
        let (on, ordered) = cockatrice_on(Policy::default());
        assert!(on.iter().all(|&e| e == 0), "{on:?}");
        assert!(ordered < ranked * 0.9, "{ordered} against {ranked}");
    }

    #[test]
    fn mixed3s_warm_up_builds_its_long_builds_once_each() {
        // from an empty history every build is the typical one: charged
        // that, all went to luna and were hedged onto Callisto, both long
        // builds on both machines (1,726.5 s for real)
        use crate::policy::Policy;
        let set = Set::load("2026-12-12-mixed-mixed3").unwrap();
        let world = super::super::world::Scenario::default();
        let runs = |p: Policy| closed::cold(&set, 12, p, world).unwrap();
        let median = |r: &[closed::Cold]| {
            super::super::truth::median(&r.iter().map(|c| c.empty).collect::<Vec<_>>())
        };
        let split = |r: &[closed::Cold]| r.iter().filter(|c| c.long.is_some_and(|a| a.won)).count();
        let charge = runs(Policy::with(["unknown_builds=charge"]).unwrap());
        let today = runs(Policy::default());
        assert_eq!(split(&charge), 0);
        // 6 or more of these 12 while the sim held every `.drv` everywhere;
        // costing its copy to Callisto, as the real placer does, puts the
        // biggest (rhystic-tracker's) on luna when every build ties
        assert!(split(&today) >= 4, "{}", split(&today));
        assert!(
            today.iter().map(|c| c.races).sum::<usize>() * 3
                < charge.iter().map(|c| c.races).sum::<usize>(),
        );
        // 50 seeds, paired: -10.8% [-13.8, -7.8] (-14.3% before the copy
        // was costed); these 12 are 3.7% apart on the median
        assert!(
            median(&today) < median(&charge) * 0.97,
            "{} against {}",
            median(&today),
            median(&charge)
        );
    }

    #[test]
    fn nix_on_the_model_builds_full2_as_logged() {
        use super::super::nix::{self, Pool, Variant};
        let set = Set::load("2026-12-10-wide-full2").unwrap();
        let truth = set.truth(None, &set.siblings());
        let pool = Pool::of(&set, Variant::Full).unwrap();
        let none = super::super::truth::Noise::none();
        let r = nix::run(&set.dag, &pool, &truth, &none, 0, 0.0);
        let wave = nix::first_wave(&r, &pool);
        let log = &set
            .nix_runs
            .iter()
            .find(|r| r.round == Round::Nth(1))
            .unwrap()
            .builds;
        assert_eq!(wave.len(), 19);
        for (n, m) in &wave {
            assert_eq!(log.iter().find(|l| &l.0 == n).map(|l| &l.1), Some(m), "{n}");
        }
        assert!((r.makespan - 120.2).abs() / 120.2 <= 0.05, "{}", r.makespan);
    }

    #[test]
    fn gate1_holds() {
        let groups = check_gate1(1.0).unwrap();
        // 1,757 when the gate was set; every wide set recorded since adds to it
        assert!(groups[0].1.n >= 1757, "{}", groups[0].1.n);
        for (g, s, ok) in groups {
            assert!(ok, "gate 1, {}: {s}", g.group);
        }
    }
}
