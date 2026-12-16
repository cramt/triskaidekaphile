//! Choosing an executor for a ready job.
//!
//! The cost of running node n on executor e, in seconds:
//!
//! ```text
//! wait(e)   until e has room for n's charge, from its running jobs' expected ends
//! + ship(e) for each input e lacks: a per-path cost plus bytes over e's link
//! + run(e)  n's expected duration times e's probed speed
//! ```
//!
//! The cheapest executor wins. If it has no room now, the job waits for it
//! rather than going somewhere worse; that is how a node stays where its
//! inputs already are. iets' executors proposal argues for placing whole
//! subtrees to cut fewer edges. This greedy rule is per node, so each choice
//! can be read and checked, and the proposal's subtree rule is what replaces
//! it once traces show the cuts it makes.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::cost::{Estimate, Resources, Source};
use crate::executor::Profile;
use crate::history::History;
use crate::plan::{Class, NodeId, Plan};
use crate::policy::{Factor, StagingCost, Unknown};
use crate::sched::{CRITICAL_SHARE, ExecutorId, ExecutorView, Health, Placement};
use crate::stage::Holdings;
use crate::store::path::StorePath;

/// The fixed cost of moving one path into a store: a round trip and the
/// daemon's registration. iets measured about 0.5 ms per path on a unix
/// socket; over ssh it is a network round trip.
pub fn per_path(e: &Profile) -> Duration {
    if e.host == "local" {
        Duration::from_micros(500)
    } else {
        Duration::from_millis(5)
    }
}

/// What staging a job on `e` costs before any bytes move, when no staging
/// there was measured. Over the v2 records, stagings that moved under a
/// MiB took a median 0.20 s into Callisto (214 of them, p90 1.09 s) and
/// 0.76 s into luna from saturn (32), and 0.10 s into a store on the same
/// machine, where the model had about 5 ms: a path's round trip. With
/// that, a 0.3 s job looked as cheap on a remote machine as at home, and
/// saturn's deploys sent trivial jobs to luna and Callisto that spent
/// longer staging than building.
pub fn staging_prior(e: &Profile) -> f64 {
    if e.host == "local" { 0.1 } else { 0.2 }
}

/// Bytes per second into `e` when nothing is measured: loopback for this
/// machine, a modest tailnet link otherwise.
pub fn link_prior(e: &Profile) -> f64 {
    if e.host == "local" { 500e6 } else { 20e6 }
}

/// A guess at a path's NAR size when no store has said: a `.drv` is a few
/// KiB, a build output not yet built is anyone's guess.
fn size_hint(p: &StorePath) -> u64 {
    if p.name().ends_with(".drv") {
        4 << 10
    } else {
        20 << 20
    }
}

/// A build that asks for more cores than a spare machine has free gets the
/// free whole cores instead, and its expected time stretched to match: a
/// parallel build's request is every core of the machine it was estimated
/// for, which a spare machine, with one core always left to its owner,
/// never has. The build is then told to use only those cores
/// (`crate::run`), so it does not spill onto the owner's.
pub fn shrink_to_room(mut est: Estimate, free: Resources) -> Estimate {
    let cores = free.cpu_milli / 1000 * 1000;
    if est.charge.cpu_milli > cores && cores > 0 {
        let k = f64::from(est.charge.cpu_milli) / f64::from(cores);
        est.charge.cpu_milli = cores;
        est.duration = est.duration.mul_f64(k);
    }
    est
}

/// How much slower each build on `e` runs with `used_cpu_milli` charged
/// there: 1 up to `full_speed_per_core` charged cores per physical core
/// (`Policy::full_speed_per_core`), then in
/// proportion, since cpu is shared by time. Admission overcommits cpu
/// (`load::CPU_OVERCOMMIT`), which keeps cores busy through builds' serial
/// phases, but a build placed into that overcommit does not get its
/// charge. Without this the placer took a machine that looked fast to be as
/// fast with 11 builds as with 1: a Callisto (8 threads) that history rated
/// well got every big build at once, each took twice its estimate, and luna
/// idled (bench set `peer1`).
///
/// Counting threads read saturn's times with 19 builds on its 8 cores as
/// hardly crowded, so they were compared against luna's quiet ones as if
/// saturn were slow (three2 r2), and crowding moved to physical cores.
pub fn crowding(e: &Profile, used_cpu_milli: u32, full_speed_per_core: Factor) -> f64 {
    let threads = f64::from(e.cap.cpu_milli.max(1000));
    let full_speed =
        (f64::from(e.physical_cores.max(1) * 1000) * full_speed_per_core.get()).min(threads);
    (f64::from(used_cpu_milli) / full_speed).max(1.0)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Terms {
    pub wait: Duration,
    pub ship: Duration,
    pub run: Duration,
    pub fits: bool,
    pub est: Estimate,
    /// How much later the job could finish without the run finishing later.
    pub slack: Duration,
    /// How much it would hold up the critical jobs already running there.
    pub harm: Duration,
    /// How many times `run` it may take (`History::overrun`).
    pub overrun: f64,
}

impl Terms {
    pub fn total(&self) -> Duration {
        self.wait + self.ship + self.run
    }

    /// What putting the job here costs the run as a whole: how far past its
    /// slack it would finish, and how much it slows the critical jobs
    /// already running here.
    ///
    /// Each job used to go where it finished first, slack or not. On three
    /// machines that piled 19-22 builds on saturn's 8 cores while Callisto
    /// ran 0-2, and ncurses, at the head of the critical path, took 72-93 s
    /// there among them where alone it takes 38 s (`three3`). A leaf that
    /// finishes at 80 s on Callisto instead of 40 s on saturn costs the run
    /// nothing; every leaf beside ncurses costs it seconds.
    ///
    /// The run is counted at what it may take (`Terms::risk`), not its
    /// estimate: slack spent on a machine whose builds often run long is
    /// slack that is not there (`three5` r2, where three leaves sent to luna
    /// within their slack took 2-3x and ended the run 70 s late). With no
    /// slack the risk counts only against the other candidates' (`least`,
    /// the lowest of theirs): a factor they all share changes nothing,
    /// where scaling every run by it would tip the balance against waiting
    /// or shipping.
    pub fn cost(&self, least: f64) -> Duration {
        let cost = if self.slack.is_zero() {
            self.wait + self.ship + self.run.mul_f64(self.risk() / least)
        } else {
            (self.wait + self.ship + self.run.mul_f64(self.risk())).saturating_sub(self.slack)
        };
        cost + self.harm
    }

    /// How many times its estimate the run may take here: the host's own
    /// overrun (`History::overrun`) times the doubt in the kind of estimate
    /// (`Source::doubt`).
    pub fn risk(&self) -> f64 {
        self.overrun * self.est.source.doubt()
    }
}

/// An executor a job could go to, with what it would cost there.
type Candidate = (ExecutorId, Terms);

/// Which run of a job is costed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nth {
    /// Where it goes: a build nothing has measured is taken at its size
    /// (`Placer::crowds`).
    First,
    /// A race or hedge, at its charge. The size is a guess for spreading
    /// first runs; a second run off a machine slower than it looked is a
    /// rescue it would hold back. In the critical-path scenario
    /// (src/drive/tests.rs) it held `c` on a machine 4x slower than its
    /// speed until 146 s instead of 36 s.
    Second,
}

/// A job running on an executor, as the placer sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Running {
    pub end: Duration,
    pub charge: Resources,
    /// The cpu it is taken to use when crowding is worked out
    /// (`Placer::crowds`).
    pub crowds: u32,
    pub rank: Duration,
}

/// `Placer::crowds`, for the driver, which keeps what runs where.
pub fn crowds(unknown: Unknown, plan: &Plan, node: NodeId, est: &Estimate, e: &Profile) -> u32 {
    match unknown {
        Unknown::Big(cores) if unmeasured_build(plan, node, est) => {
            cores.milli().min(e.cap.cpu_milli).max(est.charge.cpu_milli)
        }
        Unknown::Big(_) | Unknown::Charge => est.charge.cpu_milli,
    }
}

/// Whether `est` of `node` is a guess at a build nothing has measured: the
/// typical build, or a prior. A `preferLocalBuild` one is declared tiny.
pub fn unmeasured_build(plan: &Plan, node: NodeId, est: &Estimate) -> bool {
    let n = plan.node(node);
    matches!(n.class, Class::Build { .. })
        && !n.prefer_local
        && matches!(est.source, Source::Typical | Source::Prior)
}

/// What the placer needs to know about one ready node.
pub struct NodeInputs {
    /// The paths a build on another store would have to receive: its `.drv`
    /// closure and the outputs it reads.
    pub paths: Arc<BTreeSet<StorePath>>,
}

pub struct Placer<'a> {
    pub plan: &'a Plan,
    pub executors: &'a [Profile],
    pub history: &'a History,
    pub estimate: &'a dyn Fn(NodeId, ExecutorId) -> Estimate,
    pub inputs: &'a dyn Fn(NodeId) -> NodeInputs,
    pub holdings: &'a Mutex<Holdings>,
    /// Download bytes of every path a substituter has. An executor that
    /// lacks one fetches it over its own link instead of receiving a copy.
    pub substitutable: &'a BTreeMap<StorePath, u64>,
    /// The running jobs per executor, including those this placer admitted
    /// in the current pass.
    pub running: RefCell<Vec<Vec<Running>>>,
    /// Every node's rank (`cost::ranks`), in speed-1.0 seconds.
    pub rank: &'a dyn Fn(NodeId) -> Duration,
    /// The highest rank among jobs ready or running: how long the run still
    /// has to go at the least, in speed-1.0 seconds. Zero: unknown, and no
    /// job has slack or counts as critical.
    pub critical: Duration,
    /// `Policy::full_speed_per_core`.
    pub full_speed_per_core: Factor,
    /// `Policy::unknown`.
    pub unknown: Unknown,
    /// `Policy::staging_cost`.
    pub staging_cost: StagingCost,
    pub now: Duration,
    pub log: bool,
    /// Where each placement that runs is logged, with its terms.
    pub events: Option<&'a RefCell<crate::record::Log>>,
    /// The executors each job was lost on this run, which it avoids while
    /// another can build it.
    pub failed_on: &'a BTreeMap<NodeId, BTreeSet<ExecutorId>>,
}

impl Placer<'_> {
    /// The cpu `node` is taken to use on `e` when crowding is worked out:
    /// its charge, or for a build nothing has measured as much as a big
    /// build uses (`Policy::unknown`). Its charge stays what admits it, so
    /// a cold run still starts as many builds at once; only where they go
    /// changes.
    pub fn crowds(&self, node: NodeId, est: &Estimate, e: &Profile) -> u32 {
        crowds(self.unknown, self.plan, node, est, e)
    }

    pub fn terms(&self, node: NodeId, view: &ExecutorView, nth: Nth) -> Terms {
        let e = &self.executors[view.id.ix()];
        let mut est = (self.estimate)(node, view.id);
        if e.is_spare() {
            est = shrink_to_room(est, view.free());
        }
        // what the build will use: on a dedicated machine it gets every
        // thread (`cores`), whatever it is charged
        let uses_cpu = match nth {
            Nth::First => self.crowds(node, &est, e),
            Nth::Second => est.charge.cpu_milli,
        };
        let mut fits = est.charge.fits(view.used, view.cap);
        if !fits && !e.is_spare() {
            // Cpu is shared by time, so a build short of cpu starts now,
            // charged what is free, and runs crowded (the run below is
            // costed at its full use), where waiting for its whole charge
            // could take until the longest build there ends. A big parallel
            // build at the head of the critical path waited that way: moby
            // was charged all 8 of luna's cores, started at 115-123 s behind
            // bind where Nix started it at 38 s, and a NixOS rebuild on luna
            // alone took 287-331 s against Nix's 266-269
            // (docs/research/evaluator-protocol.md). Memory, network and
            // disk still have to fit, and at least one core must be free.
            let free = view.free().cpu_milli / 1000 * 1000;
            let mut now = est;
            now.charge.cpu_milli = free;
            if free >= 1000 && now.charge.fits(view.used, view.cap) {
                est = now;
                fits = true;
            }
        }
        let wait = if fits {
            Duration::ZERO
        } else {
            self.time_until_room(view, est.charge)
        };
        let ship = {
            let h = self.holdings.lock().expect("holdings");
            let ins = (self.inputs)(node);
            let (mut copies, mut copy_bytes, mut sub_bytes) = (0u32, 0u64, 0u64);
            for p in ins.paths.iter().filter(|p| !h.holds(view.id, p)) {
                match self.substitutable.get(p) {
                    Some(b) => sub_bytes += b,
                    None => {
                        copies += 1;
                        copy_bytes += h.nar_size(p).unwrap_or_else(|| size_hint(p));
                    }
                }
            }
            let copy_bps = self
                .history
                .link(&format!("copy:{}", e.host))
                .map_or(link_prior(e), |l| l.bytes_per_s);
            let sub_bps = self
                .history
                .link(&e.host)
                .map_or(crate::cost::prior::LINK_BYTES_PER_S, |l| l.bytes_per_s);
            let fixed =
                if self.staging_cost == StagingCost::Learned && (copies > 0 || sub_bytes > 0) {
                    self.history
                        .staging(&e.host)
                        .unwrap_or_else(|| staging_prior(e))
                } else {
                    0.0
                };
            per_path(e) * copies
                + Duration::from_secs_f64(
                    fixed + copy_bytes as f64 / copy_bps + sub_bytes as f64 / sub_bps,
                )
        };
        let speed = e.speed;
        // once it can start: with what runs there then, or now
        let beyond: u32 = self.running.borrow()[view.id.ix()]
            .iter()
            .map(|r| r.crowds.saturating_sub(r.charge.cpu_milli))
            .sum();
        let used = view.used.cpu_milli.min(view.cap.cpu_milli) + beyond;
        let knee = self.full_speed_per_core;
        let (before, after) = (crowding(e, used, knee), crowding(e, used + uses_cpu, knee));
        let run = est.duration.mul_f64(speed * after);
        // ranks are speed-1.0 seconds; what is left of the critical path
        // runs, at best, on the fastest machine
        let slack = if self.critical.is_zero() {
            Duration::ZERO
        } else {
            self.critical
                .saturating_sub((self.rank)(node))
                .mul_f64(self.fastest())
        };
        let harm = if fits && after > before && !self.critical.is_zero() {
            let line = self.critical.mul_f64(CRITICAL_SHARE);
            self.running.borrow()[view.id.ix()]
                .iter()
                .filter(|r| r.rank >= line)
                // slower by after/before for as long as both run
                .map(|r| {
                    r.end
                        .saturating_sub(self.now)
                        .min(run)
                        .mul_f64(after / before - 1.0)
                })
                .sum()
        } else {
            Duration::ZERO
        };
        Terms {
            wait,
            ship,
            run,
            fits,
            est,
            slack,
            harm,
            overrun: self.history.overrun(&e.host),
        }
    }

    /// The speed of the run's fastest machine: lowest is fastest.
    fn fastest(&self) -> f64 {
        self.executors
            .iter()
            .map(|e| e.speed)
            .fold(f64::INFINITY, f64::min)
            .min(1e6)
    }

    /// The cheapest dedicated executor, unless it cannot start the job now
    /// and a spare one can, sooner. A job never waits for a spare machine
    /// (its room is its owner's to take back) unless only spare machines
    /// can build it.
    fn choose(
        &self,
        all: &[(ExecutorId, Terms)],
        views: &[ExecutorView],
    ) -> Option<(ExecutorId, Terms)> {
        // on equal cost, the machine with more cpu free: ties went to home,
        // which piled every job on luna while Callisto idled
        let least = all
            .iter()
            .map(|(_, t)| t.risk())
            .fold(f64::INFINITY, f64::min)
            .max(1e-9);
        let cheapest = |spare: bool, fits_only: bool| {
            all.iter()
                .filter(|(id, t)| {
                    self.executors[id.ix()].is_spare() == spare && (t.fits || !fits_only)
                })
                .min_by_key(|(id, t)| {
                    (
                        t.cost(least),
                        t.total(),
                        std::cmp::Reverse(views[id.ix()].free().cpu_milli),
                    )
                })
                .copied()
        };
        match (cheapest(false, false), cheapest(true, true)) {
            (Some(d), _) if d.1.fits => Some(d),
            (Some(d), Some(s)) if s.1.total() < d.1.total() => Some(s),
            (Some(d), _) => Some(d),
            (None, Some(s)) => Some(s),
            (None, None) => cheapest(true, false),
        }
    }

    /// When enough running jobs on `view` will have ended for `charge` to fit.
    fn time_until_room(&self, view: &ExecutorView, charge: Resources) -> Duration {
        let mut ends = self.running.borrow()[view.id.ix()].clone();
        ends.sort_by_key(|r| r.end);
        let mut used = view.used;
        for r in ends {
            used = used.saturating_sub(r.charge);
            if charge.fits(used, view.cap) {
                return r.end.saturating_sub(self.now);
            }
        }
        Duration::MAX / 4
    }

    fn logged(&self, node: NodeId, on: ExecutorId, terms: Vec<crate::record::Term>) {
        if let Some(log) = self.events {
            log.borrow_mut().push(
                self.now,
                crate::record::What::Place {
                    node: node.0,
                    on: on.ix(),
                    terms,
                },
            );
        }
    }

    /// The executors that can build `node` and are up, with their terms,
    /// and the one `choose` takes.
    fn weigh(&self, node: NodeId, views: &[ExecutorView]) -> (Vec<Candidate>, Option<Candidate>) {
        let n = self.plan.node(node);
        let all: Vec<Candidate> = views
            .iter()
            .filter(|v| {
                v.health == Health::Up
                    && self.executors[v.id.ix()]
                        .platform
                        .can_build(&n.system, &n.features)
            })
            .map(|v| (v.id, self.terms(node, v, Nth::First)))
            .collect();
        let all = match self.failed_on.get(&node) {
            Some(lost) if all.iter().any(|(id, _)| !lost.contains(id)) => all
                .into_iter()
                .filter(|(id, _)| !lost.contains(id))
                .collect(),
            _ => all,
        };
        let best = self.choose(&all, views);
        (all, best)
    }

    /// Orders the head (`Scheduler::admit_ordering`) so that, each
    /// placed greedily in turn, the last of them is expected to end
    /// soonest. In rank order, the first long build takes its best machine
    /// even when another needs that machine more: in mixed2 r1 and r3,
    /// rhystic-tracker (about 850 s on either machine) took luna, and
    /// cockatrice (781-870 s on luna, 1,060-1,079 s on Callisto) went to
    /// Callisto and ended the run. Each order is tried through `weigh`
    /// itself, so it is costed as the placer will place it. An end is
    /// `wait + ship + run × risk + harm`, since what the run waits on is
    /// what the job may take, and what it slows. Ties keep rank order.
    pub fn order_head(&self, head: &mut [NodeId], views: &[ExecutorView]) {
        // 4! orders, each a handful of `terms`: the head is the few jobs
        // near the top rank, and beyond 4 they are many similar builds,
        // where order matters little
        const MOST: usize = 4;
        let k = head.len().min(MOST);
        if k < 2 || views.iter().filter(|v| v.health == Health::Up).count() < 2 {
            return;
        }
        let saved = self.running.borrow().clone();
        let mut best: Option<((Duration, Duration), Vec<NodeId>)> = None;
        let mut order: Vec<NodeId> = head[..k].to_vec();
        let mut try_one = |order: &[NodeId]| {
            *self.running.borrow_mut() = saved.clone();
            let mut v = views.to_vec();
            let (mut last, mut sum) = (Duration::ZERO, Duration::ZERO);
            for &node in order {
                let Some((on, t)) = self.weigh(node, &v).1 else {
                    continue;
                };
                let end = t.wait + t.ship + t.run.mul_f64(t.risk()) + t.harm;
                last = last.max(end);
                sum += end;
                if t.fits {
                    let e = &mut v[on.ix()];
                    e.used = e.used + t.est.charge;
                    e.running += 1;
                    let crowds = self.crowds(node, &t.est, &self.executors[on.ix()]);
                    self.running.borrow_mut()[on.ix()].push(Running {
                        end: self.now + t.run,
                        charge: t.est.charge,
                        crowds,
                        rank: (self.rank)(node),
                    });
                }
            }
            if best.as_ref().is_none_or(|(b, _)| (last, sum) < *b) {
                best = Some(((last, sum), order.to_vec()));
            }
        };
        // Heap's algorithm; the identity, rank order, comes first, so a
        // tie keeps it
        let mut c = vec![0usize; k];
        try_one(&order);
        let mut i = 0;
        while i < k {
            if c[i] < i {
                order.swap(if i % 2 == 0 { 0 } else { c[i] }, i);
                try_one(&order);
                c[i] += 1;
                i = 0;
            } else {
                c[i] = 0;
                i += 1;
            }
        }
        *self.running.borrow_mut() = saved;
        if let Some((_, o)) = best {
            head[..k].copy_from_slice(&o);
        }
    }

    pub fn place(&self, node: NodeId, views: &[ExecutorView]) -> Placement {
        // network work has no inputs to ship and fills the home store, which
        // is where the next consumer most likely runs
        if matches!(
            self.plan.node(node).class,
            Class::Substitute { .. } | Class::Prefetch { .. }
        ) {
            let home = &views[0];
            let est = (self.estimate)(node, home.id);
            return if est.charge.fits(home.used, home.cap) {
                self.logged(node, home.id, Vec::new());
                Placement::Run { on: home.id, est }
            } else {
                Placement::wait(&est, home)
            };
        }
        let (all, chosen) = self.weigh(node, views);
        let Some((best, t)) = chosen else {
            return Placement::Nowhere;
        };
        if self.log && all.len() > 1 && t.fits {
            let mut line = format!("place {}:", self.plan.node(node).class.name());
            for (id, t) in &all {
                // no running job's end makes room: a spare machine whose
                // owner has it
                let wait = if t.wait >= Duration::MAX / 8 {
                    "never".to_string()
                } else {
                    format!("{:.1}", t.wait.as_secs_f64())
                };
                line.push_str(&format!(
                    " {}{}=wait {wait}+ship {:.1}+run {:.1}",
                    if *id == best { "*" } else { "" },
                    self.executors[id.ix()].host,
                    t.ship.as_secs_f64(),
                    t.run.as_secs_f64()
                ));
                if !t.harm.is_zero() {
                    line.push_str(&format!("+harm {:.1}", t.harm.as_secs_f64()));
                }
            }
            if !t.slack.is_zero() {
                line.push_str(&format!(" (slack {:.0})", t.slack.as_secs_f64()));
            }
            eprintln!("{line}");
        }
        if t.fits {
            self.logged(
                node,
                best,
                all.iter()
                    .map(|(id, t)| crate::record::Term::of(*id, t))
                    .collect(),
            );
            let crowds = self.crowds(node, &t.est, &self.executors[best.ix()]);
            self.running.borrow_mut()[best.ix()].push(Running {
                end: self.now + t.run,
                charge: t.est.charge,
                crowds,
                rank: (self.rank)(node),
            });
            Placement::Run {
                on: best,
                est: t.est,
            }
        } else {
            Placement::wait(&t.est, &views[best.ix()])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cost::{Lane, Source};
    use crate::plan::Node;
    use crate::policy::{Policy, Unknown};
    use crate::sched::ExecutorView;
    use crate::store::path::DrvPath;

    const CAP: Resources = Resources {
        cpu_milli: 8000,
        mem_mb: 16000,
        net_slots: 8,
        disk_iops: 100_000,
    };

    fn sp(name: &str) -> StorePath {
        StorePath::parse(&format!("/nix/store/{}-{name}", "a".repeat(32))).unwrap()
    }

    fn one_build() -> Plan {
        let drv = DrvPath::parse(&format!("/nix/store/{}-app.drv", "b".repeat(32))).unwrap();
        Plan {
            nodes: vec![Node {
                class: Class::Build {
                    drv,
                    wanted: Default::default(),
                },
                pname: "app".into(),
                role: None,
                shape: None,
                system: "x86_64-linux".into(),
                features: Default::default(),
                parallel: false,
                prefer_local: false,
                outputs: None,
                deps: vec![],
                dependents: vec![],
            }],
            ..Plan::default()
        }
    }

    fn executors() -> Vec<Profile> {
        ["daemon", "ssh-ng://far.example"]
            .iter()
            .map(|u| {
                Profile::new(
                    u.to_string(),
                    CAP,
                    crate::executor::Platform::new(&["x86_64-linux"], &[]),
                )
            })
            .collect()
    }

    fn views(used_home: u32) -> Vec<ExecutorView> {
        (0..2)
            .map(|i| ExecutorView {
                id: ExecutorId::from_ix(i),
                cap: CAP,
                used: Resources {
                    cpu_milli: if i == 0 { used_home } else { 0 },
                    ..Resources::default()
                },
                running: 0,
                health: crate::sched::Health::Up,
            })
            .collect()
    }

    fn est(_: NodeId, _: ExecutorId) -> Estimate {
        Estimate {
            lane: Lane::Cpu,
            charge: Resources {
                cpu_milli: 4000,
                mem_mb: 100,
                net_slots: 0,
                disk_iops: 0,
            },
            duration: Duration::from_secs(60),
            source: Source::Prior,
        }
    }

    fn placer<'a>(
        plan: &'a Plan,
        execs: &'a [Profile],
        history: &'a History,
        holdings: &'a Mutex<Holdings>,
        subs: &'a BTreeMap<StorePath, u64>,
        inputs: &'a dyn Fn(NodeId) -> NodeInputs,
        running: Vec<Vec<(Duration, Resources)>>,
    ) -> Placer<'a> {
        let running = running
            .into_iter()
            .map(|v| {
                v.into_iter()
                    .map(|(end, charge): (Duration, Resources)| Running {
                        end,
                        charge,
                        crowds: charge.cpu_milli,
                        rank: Duration::ZERO,
                    })
                    .collect()
            })
            .collect();
        Placer {
            plan,
            executors: execs,
            history,
            estimate: &est,
            inputs,
            holdings,
            substitutable: subs,
            running: RefCell::new(running),
            rank: &|_| Duration::ZERO,
            critical: Duration::ZERO,
            full_speed_per_core: Policy::default().full_speed_per_core,
            unknown: Policy::default().unknown,
            staging_cost: Policy::default().staging_cost,
            now: Duration::ZERO,
            log: false,
            events: None,
            failed_on: &NOT_LOST,
        }
    }

    static NOT_LOST: BTreeMap<NodeId, BTreeSet<ExecutorId>> = BTreeMap::new();

    #[test]
    fn a_core_and_its_second_thread_take_one_and_a_half_cores_of_charge() {
        // luna and Callisto: 8 threads on 4 cores. mixed-1's two long
        // builds, cockatrice (3.92) and rhystic-tracker (1.96), together
        let knee = Policy::default().full_speed_per_core;
        let mut e = executors().remove(0);
        e.physical_cores = 4;
        assert_eq!(crowding(&e, 5880, knee), 1.0);
        assert!((crowding(&e, 8000, knee) - 8.0 / 6.0).abs() < 1e-9);
        // a machine whose topology is not known counts its threads
        e.physical_cores = 8;
        assert_eq!(crowding(&e, 8000, knee), 1.0);
        assert_eq!(crowding(&e, 12000, knee), 1.5);
    }

    #[test]
    fn a_job_lost_on_a_machine_tries_another_before_it_again() {
        // as in a_node_goes_where_its_inputs_are the far executor wins, but
        // the job was lost there: Callisto dropped its connection while
        // copying inputs three times in a row, and the job failed where
        // luna would have built it
        let (plan, execs, history) = (one_build(), executors(), History::default());
        let big = sp("big-input");
        let holdings = Mutex::new(Holdings::new(2));
        holdings
            .lock()
            .unwrap()
            .mark(ExecutorId::from_ix(1), [big.clone()]);
        let paths = Arc::new(BTreeSet::from([big]));
        let inputs = move |_| NodeInputs {
            paths: paths.clone(),
        };
        let subs = BTreeMap::new();
        let place_after = |lost: &[usize]| {
            let failed_on = BTreeMap::from([(
                NodeId(0),
                lost.iter().map(|&i| ExecutorId::from_ix(i)).collect(),
            )]);
            let p = Placer {
                failed_on: &failed_on,
                ..placer(
                    &plan,
                    &execs,
                    &history,
                    &holdings,
                    &subs,
                    &inputs,
                    vec![vec![], vec![]],
                )
            };
            match p.place(NodeId(0), &views(0)) {
                Placement::Run { on, .. } => on.ix(),
                other => panic!("not placed: {other:?}"),
            }
        };
        assert_eq!(place_after(&[]), 1);
        assert_eq!(place_after(&[1]), 0);
        // lost everywhere: back to the best of them
        assert_eq!(place_after(&[0, 1]), 1);
    }

    #[test]
    fn a_node_goes_where_its_inputs_are() {
        // the far executor built the input and home lacks it: home would
        // ship it (20 MiB, the guess for an unmeasured output), the far
        // executor ships nothing, so the far one wins at equal load
        let (plan, execs, history) = (one_build(), executors(), History::default());
        let big = sp("big-input");
        let holdings = Mutex::new(Holdings::new(2));
        holdings
            .lock()
            .unwrap()
            .mark(ExecutorId::from_ix(1), [big.clone()]);
        let paths = Arc::new(BTreeSet::from([big]));
        let inputs = move |_| NodeInputs {
            paths: paths.clone(),
        };
        let subs = BTreeMap::new();
        let p = placer(
            &plan,
            &execs,
            &history,
            &holdings,
            &subs,
            &inputs,
            vec![vec![], vec![]],
        );
        assert!(matches!(
            p.place(NodeId(0), &views(0)),
            Placement::Run { on, .. } if on == ExecutorId::from_ix(1)
        ));
    }

    #[test]
    fn a_faster_machine_already_full_loses_to_an_idle_slower_one() {
        // home probes faster (0.7) and has room in its overcommit (12 of
        // 8 cores' worth), but 8 cores are already charged there: a 4-core
        // build would run at 1.5x, 63 s against the idle machine's 60
        let (plan, mut execs, history) = (one_build(), executors(), History::default());
        execs[0].speed = 0.7;
        let holdings = Mutex::new(Holdings::new(2));
        let paths = Arc::new(BTreeSet::new());
        let inputs = move |_| NodeInputs {
            paths: paths.clone(),
        };
        let subs = BTreeMap::new();
        let p = placer(
            &plan,
            &execs,
            &history,
            &holdings,
            &subs,
            &inputs,
            vec![vec![], vec![]],
        );
        let mut v = views(8000);
        v[0].cap.cpu_milli = 12_000;
        v[1].cap.cpu_milli = 12_000;
        assert!(matches!(
            p.place(NodeId(0), &v),
            Placement::Run { on, .. } if on == ExecutorId::from_ix(1)
        ));
        // with only 2 cores charged it has its 4 to itself, and is faster
        let mut v = views(2000);
        v[0].cap.cpu_milli = 12_000;
        assert!(matches!(
            p.place(NodeId(0), &v),
            Placement::Run { on, .. } if on == ExecutorId::from_ix(0)
        ));
    }

    #[test]
    fn a_job_with_slack_stays_off_the_machine_running_the_critical_path() {
        // home is twice as fast, but its 8 cores are taken by the job at the
        // head of the critical path (rank 400 s, ending at 100 s). The leaf
        // would run there in 45 s (60 s at speed 0.5, 1.5x crowded) against
        // 60 s on the idle far machine, and slow the critical job by half
        // for those 45 s. Even at the 3x a prior estimate may take on a new
        // machine (180 s far), its 190 s of slack cover it: finishing later
        // costs nothing, so it goes far.
        let (plan, mut execs, history) = (one_build(), executors(), History::default());
        execs[0].speed = 0.5;
        let holdings = Mutex::new(Holdings::new(2));
        let paths = Arc::new(BTreeSet::new());
        let inputs = move |_| NodeInputs {
            paths: paths.clone(),
        };
        let subs = BTreeMap::new();
        let leaf_rank = |_| Duration::from_secs(20);
        let mut p = placer(
            &plan,
            &execs,
            &history,
            &holdings,
            &subs,
            &inputs,
            vec![vec![], vec![]],
        );
        p.rank = &leaf_rank;
        p.critical = Duration::from_secs(400);
        p.running.borrow_mut()[0].push(Running {
            end: Duration::from_secs(100),
            charge: Resources {
                cpu_milli: 8000,
                ..Resources::default()
            },
            crowds: 8000,
            rank: Duration::from_secs(400),
        });
        let mut v = views(8000);
        v[0].cap.cpu_milli = 12_000;
        assert!(matches!(
            p.place(NodeId(0), &v),
            Placement::Run { on, .. } if on == ExecutorId::from_ix(1)
        ));
        // a job on the critical path itself has no slack to spend: on a far
        // machine four times slower (120 s) it would hold up the run more
        // than slowing its neighbour does
        execs[1].speed = 2.0;
        let critical_rank = |_| Duration::from_secs(400);
        let mut p = placer(
            &plan,
            &execs,
            &history,
            &holdings,
            &subs,
            &inputs,
            vec![vec![], vec![]],
        );
        p.rank = &critical_rank;
        p.critical = Duration::from_secs(400);
        assert!(matches!(
            p.place(NodeId(0), &v),
            Placement::Run { on, .. } if on == ExecutorId::from_ix(0)
        ));
    }

    #[test]
    fn a_build_short_of_cpu_starts_now_on_what_is_free() {
        // both machines have 2 of 8 cores' charge free and the build wants
        // 4: it starts now, charged the 2, instead of waiting for a whole 4
        let (plan, execs, history) = (one_build(), executors(), History::default());
        let holdings = Mutex::new(Holdings::new(2));
        let paths = Arc::new(BTreeSet::new());
        let inputs = move |_| NodeInputs {
            paths: paths.clone(),
        };
        let subs = BTreeMap::new();
        let p = placer(
            &plan,
            &execs,
            &history,
            &holdings,
            &subs,
            &inputs,
            vec![vec![], vec![]],
        );
        let mut v = views(6000);
        v[1].used.cpu_milli = 6000;
        let Placement::Run { est, .. } = p.place(NodeId(0), &v) else {
            panic!("waited for cpu with cores free")
        };
        assert_eq!(est.charge.cpu_milli, 2000);
        // with less than a core free it waits: the machine is already
        // overcommitted past its share
        let mut v = views(7500);
        v[1].used.cpu_milli = 7500;
        assert!(matches!(p.place(NodeId(0), &v), Placement::Wait { .. }));
    }

    #[test]
    fn a_machine_that_built_it_beats_a_guess_that_is_a_little_quicker() {
        // three5 r5: ncurses had saturn's own record (63.7 s) and Callisto's
        // guess from the shared record (60.0 s), went to Callisto, took 136
        let (plan, execs, history) = (one_build(), executors(), History::default());
        let holdings = Mutex::new(Holdings::new(2));
        let paths = Arc::new(BTreeSet::new());
        let inputs = move |_| NodeInputs {
            paths: paths.clone(),
        };
        let subs = BTreeMap::new();
        let own_or_guess = |n: NodeId, e: ExecutorId| {
            let mut x = est(n, e);
            (x.duration, x.source) = if e == ExecutorId::from_ix(0) {
                (
                    Duration::from_secs(63),
                    Source::OnHost(crate::history::Tier::Pname),
                )
            } else {
                (
                    Duration::from_secs(60),
                    Source::Learned(crate::history::Tier::Pname),
                )
            };
            x
        };
        let mut p = placer(
            &plan,
            &execs,
            &history,
            &holdings,
            &subs,
            &inputs,
            vec![vec![], vec![]],
        );
        p.estimate = &own_or_guess;
        assert!(matches!(
            p.place(NodeId(0), &views(0)),
            Placement::Run { on, .. } if on == ExecutorId::from_ix(0)
        ));
    }

    #[test]
    fn a_busy_home_sends_work_away_and_an_idle_one_keeps_it() {
        let (plan, execs, history) = (one_build(), executors(), History::default());
        let holdings = Mutex::new(Holdings::new(2));
        let paths = Arc::new(BTreeSet::new());
        let inputs = move |_| NodeInputs {
            paths: paths.clone(),
        };
        let subs = BTreeMap::new();
        let busy = Resources {
            cpu_milli: 8000,
            ..Resources::default()
        };
        let p = placer(
            &plan,
            &execs,
            &history,
            &holdings,
            &subs,
            &inputs,
            vec![vec![(Duration::from_secs(100), busy)], vec![]],
        );
        assert!(matches!(
            p.place(NodeId(0), &views(8000)),
            Placement::Run { on, .. } if on == ExecutorId::from_ix(1)
        ));
        let p = placer(
            &plan,
            &execs,
            &history,
            &holdings,
            &subs,
            &inputs,
            vec![vec![], vec![]],
        );
        // a tie goes to the first executor, home
        assert!(matches!(
            p.place(NodeId(0), &views(0)),
            Placement::Run { on, .. } if on == ExecutorId::from_ix(0)
        ));
    }

    #[test]
    fn only_a_machine_that_can_build_it_and_is_up_gets_it() {
        let (mut plan, mut execs, history) = (one_build(), executors(), History::default());
        execs[0].platform = crate::executor::Platform::new(&["aarch64-linux"], &[]);
        let holdings = Mutex::new(Holdings::new(2));
        let paths = Arc::new(BTreeSet::new());
        let inputs = move |_| NodeInputs {
            paths: paths.clone(),
        };
        let subs = BTreeMap::new();
        let mut v = views(0);
        {
            let p = placer(
                &plan,
                &execs,
                &history,
                &holdings,
                &subs,
                &inputs,
                vec![vec![], vec![]],
            );
            // home is idle but builds for another system
            assert!(matches!(
                p.place(NodeId(0), &v),
                Placement::Run { on, .. } if on == ExecutorId::from_ix(1)
            ));
            v[1].health = Health::Away;
            assert_eq!(p.place(NodeId(0), &v), Placement::Nowhere);
        }
        // a required feature no machine offers
        v[1].health = Health::Up;
        plan.nodes[0].features.insert("kvm".into());
        let p = placer(
            &plan,
            &execs,
            &history,
            &holdings,
            &subs,
            &inputs,
            vec![vec![], vec![]],
        );
        assert_eq!(p.place(NodeId(0), &v), Placement::Nowhere);
    }

    #[test]
    fn a_pipelined_build_goes_only_where_the_daemon_takes_builder_rpc() {
        // The native pipelined backend requires `builder-rpc-v0`, which a
        // daemon offers in its `system-features` (the pipelining contract);
        // home's daemon is as bound by it as any other.
        let (mut plan, mut execs, history) = (one_build(), executors(), History::default());
        plan.nodes[0].features.insert("builder-rpc-v0".into());
        execs[1].platform =
            crate::executor::Platform::new(&["x86_64-linux"], &["builder-rpc-v0", "kvm"]);
        let holdings = Mutex::new(Holdings::new(2));
        let paths = Arc::new(BTreeSet::new());
        let inputs = move |_| NodeInputs {
            paths: paths.clone(),
        };
        let subs = BTreeMap::new();
        let mut v = views(0);
        let p = placer(
            &plan,
            &execs,
            &history,
            &holdings,
            &subs,
            &inputs,
            vec![vec![], vec![]],
        );
        // home is idle and first, which wins a tie, but its daemon is stock
        assert!(matches!(
            p.place(NodeId(0), &v),
            Placement::Run { on, .. } if on == ExecutorId::from_ix(1)
        ));
        v[1].health = Health::Away;
        assert_eq!(p.place(NodeId(0), &v), Placement::Nowhere);
    }

    /// Home, a dedicated machine and a desktop lending its spare room.
    fn with_spare() -> Vec<Profile> {
        let mut e = executors();
        let mut desk = Profile::new(
            "ssh-ng://desk.example".into(),
            CAP,
            crate::executor::Platform::new(&["x86_64-linux"], &[]),
        );
        desk.role = crate::executor::Role::Spare;
        e.push(desk);
        e
    }

    fn view(i: usize, used_cpu: u32) -> ExecutorView {
        ExecutorView {
            id: ExecutorId::from_ix(i),
            cap: CAP,
            used: Resources {
                cpu_milli: used_cpu,
                ..Resources::default()
            },
            running: 0,
            health: crate::sched::Health::Up,
        }
    }

    #[test]
    fn a_spare_machine_only_gets_what_the_build_machines_cannot_start() {
        let (plan, execs, history) = (one_build(), with_spare(), History::default());
        let holdings = Mutex::new(Holdings::new(3));
        let paths = Arc::new(BTreeSet::new());
        let inputs = move |_| NodeInputs {
            paths: paths.clone(),
        };
        let subs = BTreeMap::new();
        let busy = Resources {
            cpu_milli: 8000,
            ..Resources::default()
        };
        let ends = |a: u64, b: u64| {
            vec![
                vec![(Duration::from_secs(a), busy)],
                vec![(Duration::from_secs(b), busy)],
                vec![],
            ]
        };
        // home is full, the dedicated machine is free: it goes there, though
        // the desktop is free too
        let mut free_1 = ends(100, 0);
        free_1[1].clear();
        let p = placer(&plan, &execs, &history, &holdings, &subs, &inputs, free_1);
        let v = [view(0, 8000), view(1, 0), view(2, 0)];
        assert!(matches!(
            p.place(NodeId(0), &v),
            Placement::Run { on, .. } if on == ExecutorId::from_ix(1)
        ));
        // both build machines are full for a while: the desktop takes it
        let p = placer(
            &plan,
            &execs,
            &history,
            &holdings,
            &subs,
            &inputs,
            ends(100, 100),
        );
        let v = [view(0, 8000), view(1, 8000), view(2, 0)];
        assert!(matches!(
            p.place(NodeId(0), &v),
            Placement::Run { on, .. } if on == ExecutorId::from_ix(2)
        ));
        // the desktop's owner is busy (no room): wait for a build machine,
        // never for the desktop
        let p = placer(
            &plan,
            &execs,
            &history,
            &holdings,
            &subs,
            &inputs,
            ends(100, 100),
        );
        let mut v = v;
        v[2].cap.cpu_milli = 1000;
        assert!(matches!(
            p.place(NodeId(0), &v),
            Placement::Wait { on, .. } if on != ExecutorId::from_ix(2)
        ));
    }

    #[test]
    fn a_parallel_build_takes_the_cores_a_desktop_has_free() {
        let est = Estimate {
            charge: Resources {
                cpu_milli: 8000,
                ..est(NodeId(0), ExecutorId::from_ix(0)).charge
            },
            ..est(NodeId(0), ExecutorId::from_ix(0))
        };
        let free = Resources {
            cpu_milli: 6500,
            ..CAP
        };
        let s = shrink_to_room(est, free);
        assert_eq!(s.charge.cpu_milli, 6000);
        assert_eq!(s.duration, Duration::from_secs(80));
        // nothing free: unchanged, and it does not fit
        let none = shrink_to_room(est, Resources::default());
        assert_eq!(none, est);
    }

    #[test]
    fn the_long_build_that_needs_a_machine_more_gets_it_first() {
        // mixed2 r3: rhystic-tracker ranks first and runs alike on both
        // machines; cockatrice runs 1.4x as long on the far one. In rank
        // order rhystic-tracker takes home, and cockatrice goes far
        let mut plan = one_build();
        plan.nodes.push(plan.nodes[0].clone());
        let (execs, history) = (executors(), History::default());
        let holdings = Mutex::new(Holdings::new(2));
        let paths = Arc::new(BTreeSet::new());
        let inputs = move |_| NodeInputs {
            paths: paths.clone(),
        };
        let subs = BTreeMap::new();
        let (alike, needs_home) = (NodeId(0), NodeId(1));
        let secs = |n: NodeId, e: ExecutorId| match (n == alike, e.ix()) {
            (true, 0) => 800,
            (true, _) => 850,
            (false, 0) => 780,
            (false, _) => 1080,
        };
        let est_of = |n: NodeId, e: ExecutorId| Estimate {
            charge: Resources {
                cpu_milli: 6000,
                ..est(n, e).charge
            },
            duration: Duration::from_secs(secs(n, e)),
            ..est(n, e)
        };
        let rank = |n: NodeId| Duration::from_secs(if n == alike { 1000 } else { 950 });
        let mut p = placer(
            &plan,
            &execs,
            &history,
            &holdings,
            &subs,
            &inputs,
            vec![vec![], vec![]],
        );
        p.estimate = &est_of;
        p.rank = &rank;
        p.critical = Duration::from_secs(1000);
        let v = views(0);
        let mut head = vec![alike, needs_home];
        p.order_head(&mut head, &v);
        assert_eq!(head, vec![needs_home, alike]);
        // trying orders leaves nothing placed
        assert!(p.running.borrow().iter().all(Vec::is_empty));
        assert!(matches!(
            p.place(needs_home, &v),
            Placement::Run { on, .. } if on == ExecutorId::from_ix(0)
        ));
        // where the first is also the one that needs home, rank order stands
        let mut head = vec![needs_home, alike];
        let p = placer(
            &plan,
            &execs,
            &history,
            &holdings,
            &subs,
            &inputs,
            vec![vec![], vec![]],
        );
        let p = Placer {
            estimate: &est_of,
            rank: &rank,
            critical: Duration::from_secs(1000),
            ..p
        };
        p.order_head(&mut head, &v);
        assert_eq!(head, vec![needs_home, alike]);
    }

    #[test]
    fn builds_nothing_has_measured_spread_before_they_crowd() {
        // mixed3's warm-up: luna probes 1.6x Callisto's speed, and every
        // build is the typical one at a core, so luna looked uncrowded with
        // six of them; taken at 4 cores each, its third goes to Callisto
        let mut plan = one_build();
        for _ in 0..3 {
            plan.nodes.push(plan.nodes[0].clone());
        }
        let mut execs = executors();
        execs[0].speed = 0.59;
        execs[1].speed = 0.94;
        for e in &mut execs {
            e.physical_cores = 4;
        }
        let history = History::default();
        let holdings = Mutex::new(Holdings::new(2));
        let paths = Arc::new(BTreeSet::new());
        let inputs = move |_| NodeInputs {
            paths: paths.clone(),
        };
        let subs = BTreeMap::new();
        let typical = |n: NodeId, e: ExecutorId| Estimate {
            charge: Resources {
                cpu_milli: 1000,
                ..est(n, e).charge
            },
            source: Source::Typical,
            ..est(n, e)
        };
        let places = |unknown: Unknown| {
            let mut p = placer(
                &plan,
                &execs,
                &history,
                &holdings,
                &subs,
                &inputs,
                vec![vec![], vec![]],
            );
            p.estimate = &typical;
            p.unknown = unknown;
            let mut v = views(0);
            (0..4)
                .map(|i| match p.place(NodeId(i), &v) {
                    Placement::Run { on, est } => {
                        v[on.ix()].used = v[on.ix()].used + est.charge;
                        on.ix()
                    }
                    other => panic!("{other:?}"),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(places(Unknown::Charge), [0, 0, 0, 0]);
        assert_eq!(places(Policy::default().unknown), [0, 0, 1, 0]);
        // a measured build is its charge, whatever the policy
        let measured = |n: NodeId, e: ExecutorId| Estimate {
            source: Source::OnHost(crate::history::Tier::Exact),
            ..typical(n, e)
        };
        let p = Placer {
            estimate: &measured,
            ..placer(
                &plan,
                &execs,
                &history,
                &holdings,
                &subs,
                &inputs,
                vec![vec![], vec![]],
            )
        };
        let e = measured(NodeId(0), ExecutorId::from_ix(0));
        assert_eq!(p.crowds(NodeId(0), &e, &execs[0]), 1000);
    }

    #[test]
    fn shipping_a_big_input_outweighs_a_short_wait() {
        let (plan, execs, history) = (one_build(), executors(), History::default());
        let big = sp("big-input");
        let holdings = Mutex::new(Holdings::new(2));
        holdings
            .lock()
            .unwrap()
            .mark(ExecutorId::from_ix(0), [big.clone()]);
        // 2 GiB the far executor would have to fetch at 25 MB/s: ~86 s
        let subs = BTreeMap::from([(big.clone(), 2u64 << 30)]);
        let paths = Arc::new(BTreeSet::from([big]));
        let inputs = move |_| NodeInputs {
            paths: paths.clone(),
        };
        let busy = Resources {
            cpu_milli: 8000,
            ..Resources::default()
        };
        // home frees up in 10 s
        let p = placer(
            &plan,
            &execs,
            &history,
            &holdings,
            &subs,
            &inputs,
            vec![vec![(Duration::from_secs(10), busy)], vec![]],
        );
        assert_eq!(
            p.place(NodeId(0), &views(8000)),
            Placement::Wait {
                on: ExecutorId::from_ix(0),
                short: crate::sched::Short::Cpu,
            }
        );
    }
}
