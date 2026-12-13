//! The real decisions against the model (gate 2). A round whose bench kept
//! the history it started from (`rN-*.history.json`, `mixed2` on) is
//! replayed from that file. For older rounds, which kept none, the history
//! is rebuilt: each round is replayed in order from an empty history, as
//! the set ran (the warm-up, then each round up to the one judged), each
//! learning into the history the next reads. The truth leaves the judged
//! round out either way.

use crate::history::History;
use crate::policy::Policy;
use crate::sched::ExecutorId;

use super::set::{Ended, RecordedRun, Round, Set, Start};
use super::truth::{Noise, Truth, median, noise};
use super::world::{Knobs, Replay, Scenario, replay};

/// One recorded round against its replays.
#[derive(Debug, Clone)]
pub struct Judged {
    pub round: Round,
    /// The policy the recorded round ran.
    pub ran: Policy,
    /// Its bench variant (`RecordedRun::variant`).
    pub variant: String,
    pub real: f64,
    /// One makespan per seed.
    pub sims: Vec<f64>,
    pub real_builds: Vec<usize>,
    /// Per seed, finished builds per executor.
    pub sim_builds: Vec<Vec<usize>>,
    pub real_first: Vec<(String, usize)>,
    /// Seed 0's.
    pub sim_first: Vec<(String, usize)>,
    /// The round's own schedule on the model, no noise (`open::follow`).
    pub followed: f64,
    /// Per seed: second runs started (races and hedges).
    pub races: Vec<usize>,
    /// Per seed: the cpu-seconds runs that lost to another copy of their
    /// job kept busy before they were stopped.
    pub wasted: Vec<f64>,
    /// Per seed: where each long build (over half the makespan) won,
    /// by executor.
    pub long_on: Vec<Vec<(String, usize)>>,
    /// Per seed: the fitted share of build seconds, and whether the build
    /// that ended last had a fitted time.
    pub fitted: Vec<(f64, bool)>,
}

pub fn quantile(xs: &[f64], q: f64) -> f64 {
    let mut v = xs.to_vec();
    v.sort_by(f64::total_cmp);
    if v.is_empty() {
        return f64::NAN;
    }
    let at = q * (v.len() - 1) as f64;
    let (lo, hi) = (at.floor() as usize, at.ceil() as usize);
    v[lo] + (v[hi] - v[lo]) * (at - lo as f64)
}

impl Judged {
    pub fn median(&self) -> f64 {
        median(&self.sims)
    }

    pub fn off(&self) -> f64 {
        (self.median() - self.real).abs() / self.real
    }

    pub fn within(&self) -> bool {
        (quantile(&self.sims, 0.05)..=quantile(&self.sims, 0.95)).contains(&self.real)
    }

    /// The median over seeds of each executor's builds.
    pub fn builds(&self) -> Vec<f64> {
        (0..self.real_builds.len())
            .map(|e| {
                median(
                    &self
                        .sim_builds
                        .iter()
                        .map(|b| b[e] as f64)
                        .collect::<Vec<_>>(),
                )
            })
            .collect()
    }
}

fn real_builds(r: &RecordedRun) -> Vec<usize> {
    let mut n = vec![0; r.profiles.len()];
    for j in r.jobs.iter().filter(|j| j.build && j.ended == Ended::Ok) {
        n[j.on] += 1;
    }
    n
}

/// A seed for one round of one sequence.
fn seed_of(seed: u64, round: Round) -> u64 {
    seed.wrapping_mul(1_000_003)
        ^ match round {
            Round::Warmup => 0,
            Round::Nth(n) => u64::from(n),
        }
}

/// The history a round started from: the one it really read, where the
/// bench kept it, and its replay's start.
pub fn saved(r: &RecordedRun) -> Option<(History, &Start)> {
    let s = r.start.as_ref()?;
    let b = std::fs::read(&s.history).ok()?;
    Some((History::from_bytes(&b, &s.history), s))
}

/// The set's plan as `r` had it: its ties in the order `r` broke them,
/// where its record says, and each `.drv` at the size `r` copied. A
/// round's salt is one string, so a `.drv` it did not copy is the set's
/// size moved by however much longer that round's salt was.
fn dag_of(set: &Set, r: &RecordedRun) -> Vec<super::set::DagNode> {
    let mut dag = match &r.start {
        Some(s) => super::world::as_recorded(&set.dag, s),
        None => set.dag.clone(),
    };
    let own: std::collections::BTreeMap<&str, u64> = r
        .jobs
        .iter()
        .filter_map(|j| Some((j.name.as_str(), j.drv_bytes?)))
        .collect();
    let longer: Vec<f64> = dag
        .iter()
        .filter_map(|n| Some(*own.get(n.name.as_str())? as f64 - n.drv_bytes? as f64))
        .collect();
    let longer = if longer.is_empty() {
        0.0
    } else {
        median(&longer)
    };
    for n in &mut dag {
        n.drv_bytes = own.get(n.name.as_str()).copied().or_else(|| {
            n.drv_bytes
                .map(|b| (b as f64 + longer).max(0.0).round() as u64)
        });
    }
    dag
}

/// Which decisions a replay makes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Decide {
    /// Each round's own: what a gate judges, since the real round made
    /// them (`RecordedRun::policy`).
    AsRan,
    /// Today's code with these constants, in every round: what a policy
    /// question asks.
    With(Policy),
}

impl Decide {
    pub fn of(self, r: &RecordedRun) -> Policy {
        match self {
            Decide::AsRan => r.policy,
            Decide::With(p) => p,
        }
    }
}

/// Replays `upto` from the history it started from (`history_before`).
fn sequence(
    set: &Set,
    upto: &RecordedRun,
    truth: &Truth,
    seed: u64,
    noise: &Noise,
    decide: Decide,
    world: Scenario,
) -> Replay {
    let (mut history, start) = history_before(set, upto, truth, seed, noise, decide);
    let knobs = Knobs {
        seed: seed_of(seed, upto.round),
        noise,
        policy: decide.of(upto),
        world,
        outage: None,
        start,
    };
    replay(
        &dag_of(set, upto),
        &upto.profiles,
        truth,
        &mut history,
        knobs,
    )
}

/// Every round but the warm-up, `seeds` times each. Where a round's
/// history is rebuilt, `decide` makes the rounds before it too: a bench set
/// of a variant runs it from its warm-up on, and what the warm-up learns
/// depends on where it put things.
pub fn judge(set: &Set, seeds: u64, decide: Decide, world: Scenario) -> Vec<Judged> {
    judge_these(set, set.rounds(), seeds, decide, world)
}

/// Which recorded rounds a set's replays start from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Starts {
    /// Today's policy's rounds: what gate 2 judges.
    #[default]
    Today,
    /// Every round that saved its history, whatever policy it ran: a set
    /// that ran two variants has twice the starting points for comparing
    /// policies paired. A round is then not a judge of the policy replayed
    /// from it, so its `real` is only what that round took.
    EverySaved,
    /// The warm-up, from an empty history, its ties in a fresh salt's order
    /// each seed (`world::salted`): a run of packages nothing has measured.
    Cold,
}

impl Starts {
    pub fn of(self, set: &Set) -> Vec<&RecordedRun> {
        match self {
            Starts::Today => set.rounds().collect(),
            Starts::EverySaved => set
                .all_runs()
                .filter(|r| r.round != Round::Warmup && r.start.is_some())
                .collect(),
            Starts::Cold => set
                .runs
                .iter()
                .filter(|r| r.round == Round::Warmup)
                .collect(),
        }
    }
}

/// `judge` from `starts`.
pub fn judge_from(
    set: &Set,
    starts: Starts,
    seeds: u64,
    decide: Decide,
    world: Scenario,
) -> Vec<Judged> {
    judge_these(set, starts.of(set).into_iter(), seeds, decide, world)
}

/// The set's rounds that really ran with `policy` other than today's
/// (`Set::others`), each replayed with it from its own saved history: what
/// gate 2 checks of today's policy, checked of a variant the bench ran.
pub fn judge_own(set: &Set, seeds: u64, policy: Policy, world: Scenario) -> Vec<Judged> {
    let own = set
        .others
        .iter()
        .filter(|r| r.round != Round::Warmup && r.policy == policy);
    judge_these(set, own, seeds, Decide::With(policy), world)
}

/// `judge_these` of some rounds with one policy, for tests.
#[cfg(test)]
pub fn judge_these_for_test(
    set: &Set,
    rounds: &[&RecordedRun],
    seeds: u64,
    policy: Policy,
) -> Vec<Judged> {
    judge_these(
        set,
        rounds.iter().copied(),
        seeds,
        Decide::With(policy),
        Scenario::default(),
    )
}

fn judge_these<'s>(
    set: &'s Set,
    rounds: impl Iterator<Item = &'s RecordedRun>,
    seeds: u64,
    decide: Decide,
    world: Scenario,
) -> Vec<Judged> {
    let noise = noise(set);
    let siblings = set.siblings();
    rounds
        .map(|r| {
            let truth = set.truth_with(Some(r.round), &siblings, world.core_credit.get());
            let mut j = Judged {
                round: r.round,
                ran: r.policy,
                variant: r.variant.clone(),
                real: r.makespan,
                sims: Vec::new(),
                real_builds: real_builds(r),
                sim_builds: Vec::new(),
                real_first: r.first_round.clone(),
                sim_first: Vec::new(),
                fitted: Vec::new(),
                followed: super::open::follow(set, r, &truth),
                races: Vec::new(),
                wasted: Vec::new(),
                long_on: Vec::new(),
            };
            for seed in 0..seeds {
                let rep = sequence(set, r, &truth, seed, &noise, decide, world);
                j.sims.push(rep.makespan());
                j.sim_builds.push(rep.builds_on(r.profiles.len()));
                j.fitted.push(rep.fitted());
                j.races.push(rep.report.races);
                j.wasted.push(rep.wasted(&truth));
                let span = rep.makespan();
                j.long_on.push(
                    rep.report
                        .trace
                        .iter()
                        .filter(|t| t.ok && !t.cancelled && t.end_s - t.start_s > span / 2.0)
                        .map(|t| (t.name.clone(), t.on))
                        .collect(),
                );
                if seed == 0 {
                    j.sim_first = rep.first_round();
                }
            }
            j
        })
        .collect()
}

/// The warm-up's first round, which started from an empty history for
/// real too, against the log's, job by job: the order among jobs tied on
/// rank is the drv paths', which a fresh salt reshuffles.
#[derive(Debug, Clone)]
pub struct FirstRound {
    pub placed: usize,
    /// Placed by both on the same machine.
    pub same_machine: usize,
    /// Placed by both with every machine's `run` term the same, to the
    /// rounding of the speed the log's header printed (two decimals).
    pub same_terms: usize,
    pub differences: Vec<String>,
}

pub fn warmup_first_round(set: &Set) -> Option<FirstRound> {
    let w = set.runs.iter().find(|r| r.round == Round::Warmup)?;
    if w.first_places.is_empty() {
        return None;
    }
    let truth = set.truth(None, &set.siblings());
    let noise = Noise::none();
    let rep = replay(
        &set.dag,
        &w.profiles,
        &truth,
        &mut History::default(),
        Knobs {
            seed: 0,
            noise: &noise,
            policy: w.policy,
            world: Scenario::default(),
            outage: None,
            start: None,
        },
    );
    let sim = rep.first_places();
    let mut out = FirstRound {
        placed: w.first_places.len(),
        same_machine: 0,
        same_terms: 0,
        differences: Vec::new(),
    };
    for p in &w.first_places {
        let Some(s) = sim.iter().find(|s| s.name == p.name) else {
            out.differences
                .push(format!("{}: not placed in the sim's first round", p.name));
            continue;
        };
        out.same_machine += usize::from(s.on == p.on);
        let close = p.runs.len() == s.runs.len()
            && p.runs.iter().zip(&s.runs).all(|(a, b)| {
                let speed = w.profiles[a.0].speed;
                a.0 == b.0 && (a.1 - b.1).abs() <= a.1 * 0.005 / speed + 0.05
            });
        out.same_terms += usize::from(close);
        if s.on != p.on || !close {
            out.differences.push(format!(
                "{}: log on {} {:?}, sim on {} {:?}",
                p.name, p.on, p.runs, s.on, s.runs
            ));
        }
    }
    Some(out)
}

/// A round's first admission replayed from what it really started from
/// (its saved history, shapes, executors and readings) against its record,
/// decision for decision: gate 2's "first round, exactly". This needs no
/// model, since nothing has run yet, so a difference is in the seam or in
/// what the replay is given.
pub fn first_round_saved(set: &Set, r: &RecordedRun) -> Option<FirstRound> {
    let (mut history, start) = saved(r)?;
    let truth = set.truth(None, &set.siblings());
    let noise = Noise::none();
    let rep = replay(
        &dag_of(set, r),
        &r.profiles,
        &truth,
        &mut history,
        Knobs {
            seed: 0,
            noise: &noise,
            policy: r.policy,
            world: Scenario::default(),
            outage: None,
            start: Some(start),
        },
    );
    let sim = rep.first_terms();
    let mut out = FirstRound {
        placed: start.places.len(),
        same_machine: 0,
        same_terms: 0,
        differences: Vec::new(),
    };
    // the record prints to the nanosecond; 1 ms is the clock's own wander
    // between a real run's decisions in one admission
    let near = |a: f64, b: f64| (a - b).abs() <= 1e-3 * a.abs().max(1.0);
    for (i, p) in start.places.iter().enumerate() {
        let Some(s) = sim.get(i).filter(|s| s.name == p.name) else {
            out.differences.push(format!(
                "{}: placed {}th in the record {:?}, the sim placed {:?} there",
                p.name,
                i + 1,
                p.terms,
                sim.get(i).map(|s| (&s.name, &s.terms))
            ));
            continue;
        };
        out.same_machine += usize::from(s.on == p.on);
        let same = p.terms.len() == s.terms.len()
            && p.terms.iter().zip(&s.terms).all(|(a, b)| {
                a.on == b.on
                    && a.fits == b.fits
                    && match (a.wait, b.wait) {
                        (Some(x), Some(y)) => near(x, y),
                        (x, y) => x == y,
                    }
                    && near(a.ship, b.ship)
                    && near(a.run, b.run)
                    && near(a.harm, b.harm)
                    && near(a.risk, b.risk)
            });
        out.same_terms += usize::from(same);
        if s.on != p.on || !same {
            out.differences.push(format!(
                "{}: record on {} {:?}, sim on {} {:?}",
                p.name, p.on, p.terms, s.on, s.terms
            ));
        }
    }
    if sim.len() != start.places.len() {
        out.differences.push(format!(
            "the record placed {} at its first admission, the sim {}",
            start.places.len(),
            sim.len()
        ));
    }
    Some(out)
}

/// A whole set in order from an empty history, with one truth (every
/// round) and one set of executors (the first round's), so only what the
/// history learned differs from round to round: each round's makespans,
/// one per seed.
pub fn trend(set: &Set, seeds: u64) -> Vec<(Round, Vec<f64>)> {
    let noise = noise(set);
    let truth = set.truth(None, &set.siblings());
    let profiles = &set.rounds().next().expect("a round").profiles;
    let mut out: Vec<(Round, Vec<f64>)> = set.runs.iter().map(|r| (r.round, Vec::new())).collect();
    for seed in 0..seeds {
        let mut history = History::default();
        for (i, r) in set.runs.iter().enumerate() {
            let knobs = Knobs {
                seed: seed_of(seed, r.round),
                noise: &noise,
                policy: r.policy,
                world: Scenario::default(),
                outage: None,
                start: None,
            };
            out[i]
                .1
                .push(replay(&set.dag, profiles, &truth, &mut history, knobs).makespan());
        }
    }
    out
}

/// A machine going away during each round (question 3): where it goes, at
/// which shares of the round's own makespan without the loss, and how long
/// after it answers again, if it does.
#[derive(Debug, Clone)]
pub struct Loss {
    pub on: ExecutorId,
    pub at: Vec<crate::policy::Share>,
    pub back_after: Option<f64>,
}

/// Per round and seed, triskaidekaphile's and Nix's makespans: with no
/// loss, without the machine from the start, and with it lost at each of
/// `Loss::at`.
#[derive(Debug, Clone, Default)]
pub struct Lost {
    pub base: Vec<f64>,
    pub without: Vec<f64>,
    /// One per share in `Loss::at`.
    pub lost: Vec<Vec<f64>>,
    /// Jobs placed again after their connection broke, per share.
    pub requeued: Vec<Vec<usize>>,
    /// Finished jobs run again because only the lost machine held their
    /// outputs, per share.
    pub reopened: Vec<Vec<usize>>,
    /// Replays where a job failed for good (lost `max_attempts` times),
    /// per share.
    pub failed: Vec<usize>,
    pub nix_base: Vec<f64>,
    pub nix_without: Vec<f64>,
    /// Nix noticing at `nix::TCP_KEEPALIVE_NOTICE`, as its ssh is set up.
    pub nix_lost: Vec<Vec<f64>>,
    /// Nix noticing as triskaidekaphile's ssh does (`BREAK_NOTICE`).
    pub nix_lost_keepalive: Vec<Vec<f64>>,
}

/// The history `upto` started from: the one it saved, else what the rounds
/// before it leave, in order from empty.
fn history_before<'s>(
    set: &Set,
    upto: &'s RecordedRun,
    truth: &Truth,
    seed: u64,
    noise: &Noise,
    decide: Decide,
) -> (History, Option<&'s Start>) {
    if let Some((h, start)) = saved(upto) {
        return (h, Some(start));
    }
    let mut history = History::default();
    for r in set.runs.iter().filter(|r| r.round < upto.round) {
        let knobs = Knobs {
            seed: seed_of(seed, r.round),
            noise,
            policy: decide.of(r),
            world: Scenario::default(),
            outage: None,
            start: None,
        };
        replay(&set.dag, &r.profiles, truth, &mut history, knobs);
    }
    (history, None)
}

pub fn lose(
    set: &Set,
    starts: Starts,
    seeds: u64,
    decide: Decide,
    loss: &Loss,
) -> Result<Lost, String> {
    use super::nix::{self, Down, Pool, Variant};
    let noise = noise(set);
    let siblings = set.siblings();
    let pool = Pool::of(set, Variant::Full)?;
    let mut out = Lost {
        lost: vec![Vec::new(); loss.at.len()],
        requeued: vec![Vec::new(); loss.at.len()],
        reopened: vec![Vec::new(); loss.at.len()],
        failed: vec![0; loss.at.len()],
        nix_lost: vec![Vec::new(); loss.at.len()],
        nix_lost_keepalive: vec![Vec::new(); loss.at.len()],
        ..Lost::default()
    };
    for r in starts.of(set) {
        let host = &r
            .profiles
            .get(loss.on.ix())
            .ok_or_else(|| format!("{}: no executor {}", r.round.tag(), loss.on.ix()))?
            .host;
        let remote = pool
            .remotes
            .iter()
            .position(|m| &m.host == host)
            .ok_or_else(|| format!("Nix's machines have no {host}"))?;
        let mut alone = pool.clone();
        alone.remotes[remote].max_jobs = 0;
        // a cold start is `cold`'s, so its no-loss replays are the same
        let truth = match starts {
            Starts::Cold => set.truth(None, &siblings),
            Starts::Today | Starts::EverySaved => set.truth(Some(r.round), &siblings),
        };
        for seed in 0..seeds {
            let (history, start) = history_before(set, r, &truth, seed, &noise, decide);
            let dag = match starts {
                Starts::Cold => super::world::salted(&set.dag, seed),
                Starts::Today | Starts::EverySaved => dag_of(set, r),
            };
            let knobs = |outage| Knobs {
                seed: seed_of(seed, r.round),
                noise: &noise,
                policy: decide.of(r),
                world: Scenario::default(),
                outage,
                start,
            };
            let base =
                replay(&dag, &r.profiles, &truth, &mut history.clone(), knobs(None)).makespan();
            out.base.push(base);
            let others: Vec<_> = r
                .profiles
                .iter()
                .enumerate()
                .filter(|&(i, _)| i != loss.on.ix())
                .map(|(_, p)| p.clone())
                .collect();
            out.without
                .push(replay(&dag, &others, &truth, &mut history.clone(), knobs(None)).makespan());
            let nix_base = nix::run(&set.dag, &pool, &truth, &noise, seed, 0.0).makespan;
            out.nix_base.push(nix_base);
            out.nix_without
                .push(nix::run(&set.dag, &alone, &truth, &noise, seed, 0.0).makespan);
            for (k, share) in loss.at.iter().enumerate() {
                let from = base * share.get();
                let outage =
                    super::world::Outage::new(loss.on, from, loss.back_after.map(|b| from + b))?;
                let rep = replay(
                    &dag,
                    &r.profiles,
                    &truth,
                    &mut history.clone(),
                    knobs(Some(outage)),
                );
                out.lost[k].push(rep.makespan());
                out.requeued[k].push(rep.report.requeued);
                out.failed[k] += usize::from(!rep.report.failed.is_empty());
                out.reopened[k].push(
                    rep.report
                        .events
                        .iter()
                        .map(|e| match &e.what {
                            crate::record::What::Lose { reopened, .. } => reopened.len(),
                            _ => 0,
                        })
                        .sum(),
                );
                let from = nix_base * share.get();
                for (notice, into) in [
                    (nix::TCP_KEEPALIVE_NOTICE, &mut out.nix_lost[k]),
                    (super::world::BREAK_NOTICE, &mut out.nix_lost_keepalive[k]),
                ] {
                    let down = Down {
                        remote,
                        from,
                        until: loss.back_after.map(|b| from + b),
                        notice,
                    };
                    into.push(nix::run_losing(
                        &set.dag, &pool, &truth, &noise, seed, 0.0, down,
                    ));
                }
            }
        }
    }
    Ok(out)
}

/// The cold-build prior's bound (question 5): the warm-up, which starts
/// from an empty history, replayed from one too, and from a history that
/// knows every build as well as a prior learned from other packages ever
/// could: its true solo time and parallelism on home, under its pname, so
/// the estimates read it as learned elsewhere (`Source::Learned`, doubted
/// 2x), not as home's own. Per seed, (empty, oracle) makespans. Each seed
/// orders the plan as a fresh salt would (`world::salted`): from an empty
/// history every build ties on rank.
/// One seed of `cold`.
#[derive(Debug, Clone)]
pub struct Cold {
    /// From an empty history.
    pub empty: f64,
    /// From the oracle's.
    pub known: f64,
    /// Second runs the empty-history replay started.
    pub races: usize,
    /// The cpu-seconds its stopped copies kept busy (`Replay::wasted`).
    pub wasted: f64,
    /// Where its long builds (over half the makespan) went; `None` with
    /// fewer than two.
    pub long: Option<Apart>,
}

/// Whether a replay's long builds each had a machine of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Apart {
    /// Where each won.
    pub won: bool,
    /// Where each first ran. mixed-cold1's r2 and r3 won apart, but both
    /// started on luna, and cockatrice's run there shared it with
    /// rhystic-tracker for 1,073 and 1,292 s before its hedge on Callisto
    /// won.
    pub started: bool,
}

pub fn cold(set: &Set, seeds: u64, policy: Policy, world: Scenario) -> Result<Vec<Cold>, String> {
    use crate::history::{JobKind, Measured};
    use crate::worker::usage::{Reported, Usage};
    let w = set
        .runs
        .iter()
        .find(|r| r.round == Round::Warmup)
        .ok_or_else(|| format!("{}: no warm-up", set.name))?;
    let truth = set.truth_with(None, &set.siblings(), world.core_credit.get());
    let noise = noise(set);
    let home = &w.profiles[0];
    let (plan, _) = super::world::plan_of(&set.dag, None);
    let mut oracle = History::default();
    for n in &plan.nodes {
        let name = n.class.name();
        let Some(solo) = truth.work(name, &home.host) else {
            continue;
        };
        let cpu = std::time::Duration::from_secs_f64(solo.secs * truth.par(name));
        oracle.record_job(
            &crate::cost::subject(n, JobKind::Build),
            &Measured {
                wall: std::time::Duration::from_secs_f64(solo.secs / home.speed),
                usage: Usage::Daemon(Reported::cpu_only(cpu)).per_speed(home.speed),
                scratch: crate::scratch::Scratch::Disk,
            },
        );
    }
    Ok((0..seeds)
        .map(|seed| {
            let knobs = Knobs {
                seed: seed_of(seed, Round::Warmup),
                noise: &noise,
                policy,
                world,
                outage: None,
                start: None,
            };
            let dag = super::world::salted(&set.dag, seed);
            let empty = replay(&dag, &w.profiles, &truth, &mut History::default(), knobs);
            let known = replay(&dag, &w.profiles, &truth, &mut oracle.clone(), knobs);
            let span = empty.makespan();
            let trace = &empty.report.trace;
            let won: Vec<(&str, usize)> = trace
                .iter()
                .filter(|t| t.ok && !t.cancelled && t.end_s - t.start_s > span / 2.0)
                .map(|t| (t.name.as_str(), t.on))
                .collect();
            let first = |name: &str| {
                trace
                    .iter()
                    .filter(|t| t.name == name)
                    .min_by(|a, b| a.start_s.total_cmp(&b.start_s))
                    .map(|t| t.on)
            };
            let apart = |on: &[usize]| {
                on.iter().collect::<std::collections::BTreeSet<_>>().len() == on.len()
            };
            Cold {
                empty: span,
                known: known.makespan(),
                races: empty.report.races,
                wasted: empty.wasted(&truth),
                long: (won.len() > 1).then(|| Apart {
                    won: apart(&won.iter().map(|w| w.1).collect::<Vec<_>>()),
                    started: apart(&won.iter().filter_map(|w| first(w.0)).collect::<Vec<_>>()),
                }),
            }
        })
        .collect())
}
