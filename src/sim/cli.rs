//! `triskaidekaphile sim`: the simulator's gates, or one set's replays.

use std::io::Write;

use super::closed::{self, quantile};
use super::gates::{self, Gate2, ROUND_BOUND, WITHIN_SHARE};
use super::set::Set;
use crate::policy::Policy;

pub const USAGE: &str = "\
usage: triskaidekaphile sim gates [--seeds N] [-v]
       triskaidekaphile sim SET... [--seeds N] [--set KNOB=VALUE]... [-v]

gates: the simulator's checks against the recorded bench sets
(docs/research/simulator.md, Validation). SET: a bench/results directory
or its name; each round is replayed --seeds times (default 50) with the
real decisions, from the history it saved where the bench kept one, else
from the history the rounds before it would have left.
--lose E [--back S] takes executor E (1 is the first after home) away at
25, 50 and 75% of each round, for good or for S seconds, and prints
triskaidekaphile's makespans against no loss and against Nix losing it.
--cold replays the warm-up from an empty history and from one that knows
every build's true time, which bounds what a better cold-build prior can
gain; each seed orders the plan as a fresh salt would, since from an empty
history every build ties on rank. With --lose it loses the machine during
the warm-up instead of the later rounds.
--json PATH writes each round's replays seed by seed (with --cold, each
seed's makespans).
--as-ran replays each round with the policy that ran it (as the gates
do), not today's.
--every-start replays from every round that saved its history, whichever
policy ran it, not only today's policy's rounds: more starting points for
comparing variants paired, none of them a judge of the variant.
--core-credit X gives the model X cores of processor sharing per physical
core (1, as fitted, by default), to see whether a policy's gain rests on
the model's own assumption.
--set replays every round with one of the decisions' constants changed
(src/policy.rs): straggler_factor, straggler_min_over (seconds),
race_margin, idle_race_margin, hedge_share, hedge_margin,
full_speed_per_core, max_attempts, head_order (rank or soonest_end),
unknown_builds (charge, or the cores a build nothing has measured is taken
to use), staging_cost (per_path or learned); the margins and hedge_share
take off.
The decisions' own lines go to stderr only with -v.";

/// The decisions print as a real run does; a replay of hundreds of runs
/// would bury the result under them.
struct Quiet(Option<i32>);

unsafe extern "C" {
    fn dup(fd: i32) -> i32;
    fn dup2(from: i32, to: i32) -> i32;
}

impl Quiet {
    fn new(verbose: bool) -> Quiet {
        if verbose {
            return Quiet(None);
        }
        let Ok(null) = std::fs::OpenOptions::new().write(true).open("/dev/null") else {
            return Quiet(None);
        };
        let _ = std::io::stderr().flush();
        // SAFETY: fd 2 is the process's stderr and `null` is open; the
        // saved copy is restored on drop
        unsafe {
            let saved = dup(2);
            dup2(std::os::fd::AsRawFd::as_raw_fd(&null), 2);
            Quiet((saved >= 0).then_some(saved))
        }
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        if let Some(fd) = self.0 {
            // SAFETY: `fd` is the stderr saved in `new`
            unsafe {
                dup2(fd, 2);
            }
        }
    }
}

fn decided(d: closed::Decide) -> String {
    match d {
        closed::Decide::AsRan => "each round's own policy".into(),
        closed::Decide::With(p) => format!("{} policy", p.describe()),
    }
}

fn yes(ok: bool) -> &'static str {
    if ok { "ok" } else { "FAILS" }
}

fn print_rounds(judged: &[closed::Judged]) {
    for j in judged {
        println!(
            "  {:>6}{} real {:8.1}  sim median {:8.1} (p5 {:8.1}, p95 {:8.1})  {:+6.1}%  its own schedule {:+6.1}%  builds real {:?} sim {:?}",
            j.round.tag(),
            if j.variant.is_empty() { " " } else { "+" },
            j.real,
            j.median(),
            quantile(&j.sims, 0.05),
            quantile(&j.sims, 0.95),
            100.0 * (j.median() - j.real) / j.real,
            100.0 * (j.followed - j.real) / j.real,
            j.real_builds,
            j.builds()
                .iter()
                .map(|b| format!("{b:.1}"))
                .collect::<Vec<_>>(),
        );
    }
}

/// Each round's replays, seed by seed, for comparing variants paired: the
/// noise is drawn per (seed, job, machine, copy), so the same seed under
/// two policies differs only where the decisions do.
fn write_json(
    path: &str,
    set: &str,
    decide: closed::Decide,
    world: &super::world::Scenario,
    judged: &[closed::Judged],
) -> Result<(), String> {
    let rounds: Vec<serde_json::Value> = judged
        .iter()
        .map(|j| {
            serde_json::json!({
                "round": j.round.tag(),
                "ran": j.ran.describe(),
                "variant": j.variant,
                "real": j.real,
                "makespans": j.sims,
                "second_runs": j.races,
                "wasted_cpu_s": j.wasted,
            })
        })
        .collect();
    let v = serde_json::json!({
        "set": set,
        "policy": decided(decide),
        "core_credit": world.core_credit.get(),
        "rounds": rounds,
    });
    std::fs::write(path, serde_json::to_vec_pretty(&v).expect("json"))
        .map_err(|e| format!("{path}: {e}"))
}

fn spread(xs: &[f64]) -> String {
    format!(
        "{:8.1} ({:8.1}-{:8.1})",
        quantile(xs, 0.5),
        quantile(xs, 0.05),
        quantile(xs, 0.95)
    )
}

/// The geometric mean of `xs[i] / base[i]`, as a change.
fn paired(xs: &[f64], base: &[f64]) -> String {
    let n = xs.len().max(1) as f64;
    let g = (xs.iter().zip(base).map(|(a, b)| (a / b).ln()).sum::<f64>() / n).exp();
    format!("{:+6.1}%", 100.0 * (g - 1.0))
}

fn print_lost(set: &Set, loss: &closed::Loss, l: &closed::Lost, decide: closed::Decide) {
    let name = &set.runs[0].profiles[loss.on.ix()].name;
    println!(
        "{}, {}: {name} goes at a share of each round's own makespan, {}; {} replays each",
        set.name,
        decided(decide),
        match loss.back_after {
            Some(b) => format!("back {b:.0} s later"),
            None => "not back".into(),
        },
        l.base.len()
    );
    println!(
        "  {:<14} {:>30} {:>8}  {:>30} {:>8}  {:>30} {:>8}",
        "", "triskaidekaphile", "", "Nix, its ssh", "", "Nix, ssh keepalive 30 s", ""
    );
    println!(
        "  {:<14} {} {:>8}  {} {:>8}",
        "no loss",
        spread(&l.base),
        "",
        spread(&l.nix_base),
        paired(&l.nix_base, &l.base),
    );
    println!(
        "  {:<14} {} {}  {} {}",
        format!("without {}", "it"),
        spread(&l.without),
        paired(&l.without, &l.base),
        spread(&l.nix_without),
        paired(&l.nix_without, &l.nix_base),
    );
    for (k, share) in loss.at.iter().enumerate() {
        let req: Vec<f64> = l.requeued[k].iter().map(|&x| x as f64).collect();
        let reo: Vec<f64> = l.reopened[k].iter().map(|&x| x as f64).collect();
        println!(
            "  {:<14} {} {}  {} {}  {} {}   requeued {}, reopened {} (medians), a job failed in {}",
            format!("lost at {:.0}%", 100.0 * share.get()),
            spread(&l.lost[k]),
            paired(&l.lost[k], &l.base),
            spread(&l.nix_lost[k]),
            paired(&l.nix_lost[k], &l.nix_base),
            spread(&l.nix_lost_keepalive[k]),
            paired(&l.nix_lost_keepalive[k], &l.nix_base),
            quantile(&req, 0.5),
            quantile(&reo, 0.5),
            l.failed[k],
        );
    }
}

/// Every round's seeds together: what a bench set of the same rounds
/// should land in.
/// Each round's first admission from what it really started from, against
/// its record (`closed::first_round_saved`).
fn print_first_rounds(set: &Set, verbose: bool) {
    for r in set.rounds() {
        let f = {
            let _q = Quiet::new(verbose);
            closed::first_round_saved(set, r)
        };
        let Some(f) = f else { continue };
        println!(
            "  {:>6} first admission from its saved history against its record: {} placed, {} on the same machine, {} with the same terms",
            r.round.tag(),
            f.placed,
            f.same_machine,
            f.same_terms
        );
        for d in &f.differences {
            println!("         {d}");
        }
    }
}

fn print_pooled(judged: &[closed::Judged]) {
    let all: Vec<f64> = judged.iter().flat_map(|j| j.sims.iter().copied()).collect();
    let races: Vec<f64> = judged
        .iter()
        .flat_map(|j| j.races.iter().map(|&r| r as f64))
        .collect();
    let wasted: Vec<f64> = judged
        .iter()
        .flat_map(|j| j.wasted.iter().copied())
        .collect();
    let real: Vec<f64> = judged.iter().map(|j| j.real).collect();
    // each long build won on a machine of its own
    let long: Vec<&Vec<(String, usize)>> = judged
        .iter()
        .flat_map(|j| &j.long_on)
        .filter(|l| l.len() > 1)
        .collect();
    let split = long
        .iter()
        .filter(|l| {
            let on: std::collections::BTreeSet<usize> = l.iter().map(|x| x.1).collect();
            on.len() == l.len()
        })
        .count();
    println!(
        "  pooled  sim median {:8.1} (p5 {:8.1}, p95 {:8.1}) over {} replays; real median {:.1}; second runs median {}, p95 {}; cpu-seconds of stopped copies median {:.0}, p95 {:.0}; long builds each on a machine of its own in {split} of {}",
        quantile(&all, 0.5),
        quantile(&all, 0.05),
        quantile(&all, 0.95),
        all.len(),
        quantile(&real, 0.5),
        quantile(&races, 0.5),
        quantile(&races, 0.95),
        quantile(&wasted, 0.5),
        quantile(&wasted, 0.95),
        long.len(),
    );
}

fn gates(seeds: u64, verbose: bool, credit: f64) -> Result<bool, String> {
    let mut all = true;
    println!(
        "gate 1: the executor model, placements forced, each round held out, {credit} cores per physical core"
    );
    for (g, s, ok) in gates::check_gate1(credit)? {
        all &= ok;
        println!(
            "  {:<32} {s}  (bound median x{:.2}{})  {}",
            g.group,
            g.median,
            g.p90.map_or(String::new(), |p| format!(", p90 x{p:.2}")),
            yes(ok)
        );
    }
    if credit != 1.0 {
        // gates 2 and 3 are judged on the model as fitted
        return Ok(all);
    }
    println!("gate 2: the real decisions, {seeds} seeds a round");
    let (mut within, mut rounds) = (0, 0);
    for (name, bound) in gates::gate2_sets() {
        let g = {
            let _q = Quiet::new(verbose);
            Gate2::run(name, bound, seeds)?
        };
        println!("{name}");
        print_rounds(&g.judged);
        let m = g.median_round();
        println!(
            "  median round {}: {:.1}% off (bound {:.0}%) {}; worst round {:.1}% (bound {:.0}%) {}; real within p5-p95 in {}/{}; builds within ±2 in {}/{}",
            m.round.tag(),
            100.0 * m.off(),
            100.0 * bound,
            yes(g.median_ok()),
            100.0 * g.worst(),
            100.0 * ROUND_BOUND,
            yes(g.worst() <= ROUND_BOUND),
            g.within(),
            g.judged.len(),
            g.builds_ok(),
            g.judged.len(),
        );
        if let Some(f) = &g.first {
            println!(
                "  warm-up's first round against its log: {} placed, {} on the same machine, {} with the same run terms",
                f.placed, f.same_machine, f.same_terms
            );
        }
        if !g.saved_first.is_empty() {
            let placed: usize = g.saved_first.iter().map(|f| f.placed).sum();
            let same: usize = g.saved_first.iter().map(|f| f.same_terms).sum();
            println!(
                "  first admissions from each round's saved history against its record: {same} of {placed} placements the same, terms and all {}",
                yes(g.saved_first_exact())
            );
        }
        all &= g.median_ok()
            && g.worst() <= ROUND_BOUND
            && g.builds_ok() == g.judged.len()
            && g.saved_first_exact();
        within += g.within();
        rounds += g.judged.len();
    }
    let share = within as f64 / rounds.max(1) as f64;
    all &= share >= WITHIN_SHARE;
    println!(
        "  real within the sim's p5-p95: {within} of {rounds} rounds ({:.0}%, bound {:.0}%) {}",
        100.0 * share,
        100.0 * WITHIN_SHARE,
        yes(share >= WITHIN_SHARE)
    );
    let t = {
        let _q = Quiet::new(verbose);
        gates::trend(seeds)?
    };
    let ok = t.sim_late > t.sim_early;
    all &= ok;
    println!(
        "  two1 in order, only history differing: r1-r2 {:.1} s, r4-r5 {:.1} s (real {:.1}, {:.1}); r4-r5 slower in {:.0}% of seeds {}",
        t.sim_early,
        t.sim_late,
        t.real_early,
        t.real_late,
        100.0 * t.slower_share,
        yes(ok)
    );
    let g3 = {
        let _q = Quiet::new(verbose);
        gates::gate3(seeds)?
    };
    println!(
        "gate 3: Nix on the same model, {:.2} s a remote build besides the build (fitted on full1)",
        g3.overhead
    );
    for (name, real, sim, quiet) in &g3.makespans {
        let off = (sim - real) / real;
        let ok = off.abs() <= 0.05;
        all &= ok;
        println!(
            "  {name:<24} real {real:7.1}  sim {sim:7.1}  {:+5.1}% (bound 5%) {}; with no noise {quiet:7.1} ({:+.1}%)",
            100.0 * off,
            yes(ok),
            100.0 * (quiet - real) / real
        );
    }
    let ok = g3.wave_sim == g3.wave;
    all &= ok;
    println!(
        "  full2 r1's first wave: {} builds; the hook puts {} where the log has them in the log's order, {} in the simulated order {}",
        g3.wave,
        g3.wave_hook,
        g3.wave_sim,
        yes(ok)
    );
    let ok = g3.deployed >= 1.25 * g3.full;
    all &= ok;
    println!(
        "  three6's deployed pool (Callisto 2, saturn 4): {:.1} s against full1's {:.1} s ({:+.0}%, bound +25%; real 180.3 against 120.3) {}",
        g3.deployed,
        g3.full,
        100.0 * (g3.deployed / g3.full - 1.0),
        yes(ok)
    );
    for (name, tk, nix) in &g3.versus {
        let faster = 1.0 - tk / nix;
        let ok = if name.ends_with("full2") {
            (0.08..=0.22).contains(&faster)
        } else {
            faster.abs() <= 0.15
        };
        all &= ok;
        println!(
            "  {name:<24} triskaidekaphile {tk:7.1}  Nix {nix:7.1}: {:.0}% faster (bound {}) {}",
            100.0 * faster,
            if name.ends_with("full2") {
                "8-22%"
            } else {
                "within 15% either way"
            },
            yes(ok)
        );
    }
    Ok(all)
}

pub fn main(args: &[String]) -> Result<bool, String> {
    let mut seeds = 50;
    let mut verbose = false;
    let mut sets = Vec::new();
    let mut policy = Policy::default();
    let mut world = super::world::Scenario::default();
    let mut json: Option<String> = None;
    let mut lose: Option<usize> = None;
    let mut back: Option<f64> = None;
    let mut cold = false;
    let mut starts = closed::Starts::Today;
    let mut as_ran = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--seeds" => {
                seeds = it
                    .next()
                    .and_then(|n| n.parse().ok())
                    .ok_or("--seeds takes a number")?
            }
            "-v" => verbose = true,
            "--every-start" => starts = closed::Starts::EverySaved,
            "--as-ran" => as_ran = true,
            "--lose" => {
                lose = Some(
                    it.next()
                        .and_then(|n| n.parse().ok())
                        .filter(|&n: &usize| n > 0)
                        .ok_or("--lose takes an executor's index, 1 or more (0 is home)")?,
                )
            }
            "--back" => {
                back = Some(
                    it.next()
                        .and_then(|n| n.parse().ok())
                        .filter(|&s: &f64| s > 0.0)
                        .ok_or("--back takes seconds")?,
                )
            }
            "--cold" => cold = true,
            "--json" => json = Some(it.next().ok_or("--json takes a path")?.clone()),
            "--set" => policy.set(it.next().ok_or("--set takes KNOB=VALUE")?)?,
            "--core-credit" => {
                world.core_credit = crate::policy::Factor::new(
                    it.next()
                        .and_then(|n| n.parse().ok())
                        .ok_or("--core-credit takes a number")?,
                )?
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(true);
            }
            s if s.starts_with('-') => return Err(USAGE.into()),
            s => sets.push(s.to_string()),
        }
    }
    if as_ran && policy != Policy::default() {
        return Err("--as-ran replays what each round ran; --set changes it".into());
    }
    let decide = if as_ran {
        closed::Decide::AsRan
    } else {
        closed::Decide::With(policy)
    };
    match sets.first().map(String::as_str) {
        None => Err(USAGE.into()),
        Some("gates") if policy != Policy::default() => {
            Err("the gates replay what each round ran; --set is for a set's replays".into())
        }
        Some("gates") => gates(seeds, verbose, world.core_credit.get()),
        Some(_) if cold && lose.is_none() => {
            for name in &sets {
                let set = Set::load(name)?;
                let runs = {
                    let _q = Quiet::new(verbose);
                    closed::cold(&set, seeds, policy, world)?
                };
                let empty: Vec<f64> = runs.iter().map(|r| r.empty).collect();
                let known: Vec<f64> = runs.iter().map(|r| r.known).collect();
                let races: Vec<f64> = runs.iter().map(|r| r.races as f64).collect();
                let wasted: Vec<f64> = runs.iter().map(|r| r.wasted).collect();
                let long = runs.iter().filter(|r| r.long.is_some()).count();
                let split = runs
                    .iter()
                    .filter(|r| r.long.is_some_and(|a| a.won))
                    .count();
                let started = runs
                    .iter()
                    .filter(|r| r.long.is_some_and(|a| a.started))
                    .count();
                println!(
                    "{}, {} policy: the warm-up from an empty history {}, from one that knows every build {} {}; from empty: second runs median {}, cpu-seconds of stopped copies median {:.0}, long builds each on a machine of its own in {split} of {long} where they won, {started} where they started",
                    set.name,
                    policy.describe(),
                    spread(&empty),
                    spread(&known),
                    paired(&known, &empty),
                    quantile(&races, 0.5),
                    quantile(&wasted, 0.5),
                );
                if let Some(path) = &json {
                    let v = serde_json::json!({
                        "set": set.name,
                        "policy": policy.describe(),
                        "empty": empty,
                        "known": known,
                    });
                    std::fs::write(path, serde_json::to_vec_pretty(&v).expect("json"))
                        .map_err(|e| format!("{path}: {e}"))?;
                }
            }
            Ok(true)
        }
        Some(_) if lose.is_some() || back.is_some() => {
            let on = lose.ok_or("--back needs --lose")?;
            for name in &sets {
                let set = Set::load(name)?;
                let loss = closed::Loss {
                    on: crate::sched::ExecutorId::from_ix(on),
                    at: [0.25, 0.5, 0.75]
                        .into_iter()
                        .map(crate::policy::Share::new)
                        .collect::<Result<_, _>>()?,
                    back_after: back,
                };
                let starts = if cold { closed::Starts::Cold } else { starts };
                let l = {
                    let _q = Quiet::new(verbose);
                    closed::lose(&set, starts, seeds, decide, &loss)?
                };
                print_lost(&set, &loss, &l, decide);
            }
            Ok(true)
        }
        Some(_) => {
            for name in &sets {
                let set = Set::load(name)?;
                let judged = {
                    let _q = Quiet::new(verbose);
                    closed::judge_from(&set, starts, seeds, decide, world)
                };
                println!(
                    "{}, {}, {} model cores per physical core",
                    set.name,
                    decided(decide),
                    world.core_credit.get()
                );
                print_rounds(&judged);
                print_pooled(&judged);
                if let Some(path) = &json {
                    write_json(path, &set.name, decide, &world, &judged)?;
                }
                for j in &judged {
                    let n = j.fitted.len().max(1) as f64;
                    let mut placements: std::collections::BTreeMap<String, usize> =
                        std::collections::BTreeMap::new();
                    for l in &j.long_on {
                        let mut v: Vec<String> =
                            l.iter().map(|(name, on)| format!("{name}@{on}")).collect();
                        v.sort();
                        *placements.entry(v.join(" ")).or_default() += 1;
                    }
                    // on a set of many similar builds nearly every seed places
                    // them differently, so the whole map is only worth
                    // printing when asked; mixed-1's two long builds read
                    // fine from the most common placement alone
                    let commonest = placements
                        .iter()
                        .max_by_key(|&(_, &k)| k)
                        .map(|(p, &k)| format!("{p} ({k} of {} seeds)", j.long_on.len()))
                        .unwrap_or_default();
                    println!(
                        "  {:>6} fitted share of build seconds {:.0}%, last build fitted in {:.0}% of seeds, second runs median {}; {} placements of the long builds, commonest: {commonest}",
                        j.round.tag(),
                        100.0 * j.fitted.iter().map(|f| f.0).sum::<f64>() / n,
                        100.0 * j.fitted.iter().filter(|f| f.1).count() as f64 / n,
                        closed::quantile(
                            &j.races.iter().map(|&r| r as f64).collect::<Vec<_>>(),
                            0.5
                        ),
                        placements.len(),
                    );
                    if verbose {
                        println!("         long builds won on: {placements:?}");
                    }
                }
                if as_ran && starts == closed::Starts::Today {
                    print_first_rounds(&set, verbose);
                }
                let own = {
                    let _q = Quiet::new(verbose);
                    closed::judge_own(&set, seeds, policy, world)
                };
                if !own.is_empty() {
                    println!(
                        "  the rounds the bench ran with this policy, each from its own saved history:"
                    );
                    print_rounds(&own);
                }
            }
            Ok(true)
        }
    }
}
