//! `SimWorld`: a `drive::World` over the executor model and a virtual
//! clock, so the run's real decisions (`drive::run`) are made against
//! modelled machines. The clock moves only when the run waits, from one
//! event (a build ending, a staging ending, a sample) to the next.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::drive::{self, Done, Feed, Inputs, JobError, Launch, Published, Ran, Report, World};
use crate::executor::{Answer, Profile};
use crate::history::History;
use crate::load::Reading;
use crate::plan::{Class, Dep, Node, NodeId, Plan};
use crate::policy::{Factor, Policy};
use crate::sched::ExecutorId;
use crate::stage::{Holdings, Staged};
use crate::store::drv::{Derivation, Outputs};
use crate::store::path::{DrvPath, OutputName, StorePath};
use crate::store::shape::Shape;
use crate::worker::usage::{Reported, Usage};

use super::model::{Event as Step, Machine, Model};
use super::set::{DagNode, Start};
use super::truth::{Basis, Noise, Truth};

/// How often a watched machine's sampler reads (`load::Watch`).
const SAMPLE_EVERY: f64 = 5.0;

/// Readings `load::capacity` averages over (`load::WINDOW`).
const WINDOW: usize = 3;

/// No replayed set runs anywhere near this long: a clock past it means a
/// run was lost between the decisions and the world, and the decisions
/// would wait for it forever.
const HORIZON: f64 = 1e6;

/// splitmix64: a few lines, deterministic everywhere, and each draw keyed
/// by what it is for, so a run started later in one replay than another
/// leaves every other run's draw alone.
fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    })
}

/// The noise key of the `nth` run of job `name` on machine `machine`.
pub(super) fn noise_key(seed: u64, name: &str, machine: usize, nth: u64) -> u64 {
    mix(seed ^ mix(fnv(name) ^ mix(machine as u64 ^ (nth << 32))))
}

/// A standard normal draw for `key` (Box-Muller).
pub(super) fn normal(key: u64) -> f64 {
    let a = mix(key);
    let b = mix(a);
    let u1 = ((a >> 11) as f64 + 0.5) / (1u64 << 53) as f64;
    let u2 = (b >> 11) as f64 / (1u64 << 53) as f64;
    (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()
}

/// `dag` in the order a fresh salt would give its derivations: a plan's
/// nodes, and so the scheduler's ties on rank, go by drv path, whose hash
/// the bench's salt makes new each run, so a replay in one fixed order
/// (by name) judges a policy on one tie order out of many. From an empty
/// history every build ties, and which two land on one machine is decided
/// there. Dependencies still come first.
pub fn salted(dag: &[DagNode], salt: u64) -> Vec<DagNode> {
    ordered(dag, |n| mix(salt ^ fnv(&n.name)))
}

/// `dag` with its ties as a recorded round had them (`Start::order`), so a
/// replay of the round breaks them as the round did. Names the record
/// lacks go last, by name.
pub fn as_recorded(dag: &[DagNode], start: &Start) -> Vec<DagNode> {
    let at: BTreeMap<&str, usize> = start
        .order
        .iter()
        .enumerate()
        .map(|(i, n)| (n.as_str(), i))
        .collect();
    ordered(dag, |n| {
        at.get(n.name.as_str()).copied().unwrap_or(usize::MAX)
    })
}

/// `dag` topologically, the ready node with the least key first.
fn ordered<K: Ord>(dag: &[DagNode], key: impl Fn(&DagNode) -> K) -> Vec<DagNode> {
    let mut left: Vec<&DagNode> = dag.iter().collect();
    let mut done: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    let mut out = Vec::with_capacity(dag.len());
    while !left.is_empty() {
        let (i, _) = left
            .iter()
            .enumerate()
            .filter(|(_, n)| n.deps.iter().all(|d| done.contains(d.as_str())))
            .min_by_key(|(_, n)| key(n))
            .expect("a DAG has a node whose dependencies are done");
        let n = left.remove(i);
        done.insert(&n.name);
        out.push(n.clone());
    }
    out
}

fn store_path(i: usize, name: &str, what: char) -> String {
    format!("/nix/store/{:0>32}-{name}", format!("{i}{what}"))
}

/// The set's plan as `plan::plan` would have made it: every node a build
/// against a store that holds everything else. A node's shape is the
/// recorded one where `start` has it, so a history the round really read
/// knows the node as it did.
pub fn plan_of(dag: &[DagNode], start: Option<&Start>) -> (Plan, BTreeMap<DrvPath, Derivation>) {
    let index: BTreeMap<&str, usize> = dag
        .iter()
        .enumerate()
        .map(|(i, n)| (n.name.as_str(), i))
        .collect();
    let drv_path = |i: usize| {
        DrvPath::parse(&store_path(i, &format!("{}.drv", dag[i].name), '1')).expect("drv path")
    };
    let out_path =
        |i: usize| StorePath::parse(&store_path(i, &dag[i].name, '2')).expect("out path");
    let outputs = |i: usize| -> BTreeMap<OutputName, StorePath> {
        let mut m = BTreeMap::from([(OutputName::out(), out_path(i))]);
        for (k, o) in dag[i].outputs.iter().enumerate() {
            let name = OutputName::new(o).expect("an output name");
            let path = store_path(
                i,
                &format!("{}-{o}", dag[i].name),
                char::from(b'3' + k as u8),
            );
            m.insert(name, StorePath::parse(&path).expect("output path"));
        }
        m
    };
    // what node `i` reads of its dependency `d`: `out`, unless it says
    let reads = |i: usize, d: usize| -> BTreeSet<OutputName> {
        match dag[i].reads.get(&dag[d].name) {
            Some(outs) => outs
                .iter()
                .map(|o| OutputName::new(o).expect("an output name"))
                .collect(),
            None => BTreeSet::from([OutputName::out()]),
        }
    };
    let mut plan = Plan::default();
    let mut drvs = BTreeMap::new();
    for (i, n) in dag.iter().enumerate() {
        let deps: Vec<usize> = n.deps.iter().map(|d| index[d.as_str()]).collect();
        // the salt is no longer part of a shape, so one per name is what a
        // fresh salt gives
        let shape = start
            .and_then(|s| s.shapes.get(&n.name))
            .map_or_else(|| fnv(&n.name), |s| s.0);
        let d = Derivation {
            name: n.name.clone(),
            outputs: Outputs::InputAddressed(outputs(i)),
            input_drvs: deps.iter().map(|&d| (drv_path(d), reads(i, d))).collect(),
            input_srcs: BTreeSet::new(),
            system: "x86_64-linux".into(),
            pname: n.pname.clone(),
            role: None,
            parallel: n.parallel,
            prefer_local: n.prefer_local,
            allow_substitutes: true,
            required_features: n.features.iter().cloned().collect(),
            shape: Shape(shape),
            own_shape: shape,
        };
        let deps: Vec<Dep> = deps
            .iter()
            .map(|&d| Dep {
                node: NodeId(d as u32),
                reads: crate::pipeline::Reads::of(plan.nodes[d].outputs.as_ref(), &reads(i, d)),
            })
            .collect();
        let mut node = Node::run(
            Class::Build {
                drv: drv_path(i),
                wanted: d.outputs.names(),
            },
            &d,
            deps,
        );
        node.dependents = Vec::new();
        plan.append(node);
        drvs.insert(drv_path(i), d);
    }
    plan.root_outputs = (0..dag.len())
        .filter(|&i| !dag.iter().any(|n| n.deps.contains(&dag[i].name)))
        .map(out_path)
        .collect();
    (plan, drvs)
}

/// A run handed to the world and not yet handed back.
struct Going {
    node: NodeId,
    on: ExecutorId,
    crowd: f64,
    raced: bool,
    est: crate::cost::Estimate,
    started: f64,
    staged: Staged,
    cpu: f64,
    /// What each of its model run's marks publishes, in order.
    marks: Vec<(OutputName, StorePath)>,
}

/// A replay's knobs besides its inputs.
#[derive(Debug, Clone, Copy)]
pub struct Knobs<'a> {
    pub seed: u64,
    /// Each run's lognormal noise; `Noise::none()` replays the medians.
    pub noise: &'a Noise,
    /// The decisions' constants (`--set`).
    pub policy: Policy,
    /// The world's: see `Scenario`.
    pub world: Scenario,
    /// A machine that stops answering during this replay.
    pub outage: Option<Outage>,
    /// The recorded round this replays, where it kept what it started
    /// from: its owners' readings are the samplers'.
    pub start: Option<&'a Start>,
}

/// How long after a machine goes away a run on it ends lost: the
/// executors' ssh keeps the connection alive every 10 s and gives up after
/// 3 unanswered (`worker::SSH_OPTS`).
pub const BREAK_NOTICE: f64 = 30.0;

/// How long a run started on a machine that is away takes to fail: ssh's
/// `ConnectTimeout` (`worker::SSH_OPTS`).
pub const CONNECT_TIMEOUT: f64 = 10.0;

/// A machine other than home that stops answering at `from` (powered off,
/// or off the network: its runs end lost, and so does any run started there
/// before the run notices) and answers again at `until`, its store as it
/// was. Home is not one: without it there is no run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outage {
    on: ExecutorId,
    from: f64,
    until: Option<f64>,
}

impl Outage {
    pub fn new(on: ExecutorId, from: f64, until: Option<f64>) -> Result<Outage, String> {
        if on.ix() == 0 {
            return Err("home cannot go away: the run is there".into());
        }
        if !(from >= 0.0 && until.is_none_or(|u| u > from)) {
            return Err(format!("an outage from {from} s until {until:?} s"));
        }
        Ok(Outage { on, from, until })
    }

    pub fn on(&self) -> ExecutorId {
        self.on
    }

    fn away(&self, e: ExecutorId, t: f64) -> bool {
        e == self.on && t >= self.from && self.until.is_none_or(|u| t < u)
    }
}

/// What a replay varies in the world, as `Policy` does in the decisions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scenario {
    /// Cores of processor sharing the model gives each physical core, in
    /// the truth's fit and in its replay (`Truth::credit`). The model is
    /// fitted at 1 (gate 1), the same as a crowding knee of 1 charged core
    /// per physical core, so a policy that wins only there may be winning
    /// against the model's own assumption: a second thread does add some,
    /// which is why the placer's knee is 1.5.
    pub core_credit: Factor,
}

impl Default for Scenario {
    fn default() -> Scenario {
        Scenario {
            core_credit: Factor::new(1.0).expect("1 is a factor"),
        }
    }
}

pub struct SimWorld<'a> {
    model: Model,
    profiles: &'a [Profile],
    names: Vec<String>,
    truth: &'a Truth,
    holdings: &'a Mutex<Holdings>,
    /// What the plan makes: no store holds it before its build.
    made: BTreeSet<StorePath>,
    going: BTreeMap<u64, Going>,
    /// Cancelled runs, handed back on the next wait as the real world's
    /// threads do once their connection is cut.
    cut: VecDeque<Done>,
    readings: Vec<VecDeque<Reading>>,
    next_sample: f64,
    knobs: Knobs<'a>,
    /// Runs of a node already started on each executor, for noise keys.
    copies: BTreeMap<(NodeId, ExecutorId), u64>,
    /// Each winning or losing run's basis and build seconds, by ticket.
    pub bases: BTreeMap<u64, (NodeId, ExecutorId, Basis, f64)>,
    /// Runs on a machine that went away, and when each ends lost.
    lost: BTreeMap<u64, f64>,
    /// Whether the outage has begun: its runs taken off the model.
    gone: bool,
    /// What the plan made that each store really holds, which outlives
    /// the run's own record of it (`Holdings::forget`) when a machine goes
    /// away and comes back.
    held: Vec<BTreeSet<StorePath>>,
    /// Each node's outputs.
    outs: Vec<BTreeSet<StorePath>>,
    /// Per node, the outputs it publishes before it ends, at the share of
    /// its work history learned for each (`History::published_share`),
    /// earliest first.
    publishes: Vec<Vec<(f64, OutputName, StorePath)>>,
}

/// Whether `e`'s builds can be told from its owner's (`main.rs`'s
/// `watched`): the system daemon, or a host over plain ssh.
fn watched(p: &Profile) -> bool {
    matches!(p.name.as_str(), "daemon" | "local")
        || p.name.starts_with("ssh-ng://")
        || p.name.starts_with("ssh://")
}

impl<'a> SimWorld<'a> {
    /// `history` is read for when each build publishes its outputs: the
    /// model's runs publish them at the shares it learned.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        plan: &Plan,
        drvs: &BTreeMap<DrvPath, Derivation>,
        history: &History,
        profiles: &'a [Profile],
        truth: &'a Truth,
        holdings: &'a Mutex<Holdings>,
        knobs: Knobs<'a>,
        drv_bytes: &BTreeMap<&str, u64>,
    ) -> SimWorld<'a> {
        let made: BTreeSet<StorePath> = plan
            .nodes
            .iter()
            .filter_map(|n| n.class.drv())
            .flat_map(|d| {
                let outs = &drvs[d].outputs;
                outs.names()
                    .iter()
                    .filter_map(|o| outs.path(o).cloned())
                    .collect::<Vec<_>>()
            })
            .collect();
        // The bench salts every build, so its `.drv` is new to every store
        // but home's, where it was written, and a remote's `ship` term
        // costs it as the real placer did, from its size in home's store.
        let drv_paths: Vec<StorePath> = plan
            .nodes
            .iter()
            .filter_map(|n| n.class.drv().map(|d| d.path().clone()))
            .collect();
        {
            let mut h = holdings.lock().expect("holdings");
            for n in &plan.nodes {
                if let (Some(d), Some(b)) = (n.class.drv(), drv_bytes.get(n.class.name())) {
                    h.learn(
                        d.path().clone(),
                        crate::worker::PathInfo {
                            deriver: String::new(),
                            nar_hash: String::new(),
                            references: Vec::new(),
                            registration_time: 0,
                            nar_size: *b,
                            ultimate: false,
                            sigs: Vec::new(),
                            ca: String::new(),
                        },
                    );
                }
            }
        }
        let made = made.into_iter().chain(drv_paths.iter().cloned()).collect();
        let mut held = vec![BTreeSet::new(); profiles.len()];
        held[0] = drv_paths.into_iter().collect();
        let machines = profiles
            .iter()
            .map(|p| Machine::new(f64::from(p.physical_cores) * truth.credit, 0.0))
            .collect();
        let publishes = plan
            .nodes
            .iter()
            .map(|n| {
                let (Some(declared), Some(drv)) = (&n.outputs, n.class.drv()) else {
                    return Vec::new();
                };
                let subject = crate::cost::subject(n, crate::history::JobKind::Build);
                let mut v: Vec<(f64, OutputName, StorePath)> = declared
                    .each()
                    .filter_map(|(o, _)| {
                        let share = history.published_share(&subject, o)?;
                        let path = drvs[drv].outputs.path(o)?.clone();
                        Some((share, o.clone(), path))
                    })
                    .filter(|(share, _, _)| *share < 1.0)
                    .collect();
                v.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                v
            })
            .collect();
        SimWorld {
            publishes,
            model: Model::new(machines),
            profiles,
            names: plan
                .nodes
                .iter()
                .map(|n| n.class.name().to_string())
                .collect(),
            truth,
            holdings,
            made,
            going: BTreeMap::new(),
            cut: VecDeque::new(),
            readings: vec![VecDeque::new(); profiles.len()],
            next_sample: 0.0,
            knobs,
            copies: BTreeMap::new(),
            bases: BTreeMap::new(),
            lost: BTreeMap::new(),
            gone: false,
            held,
            outs: plan
                .nodes
                .iter()
                .map(|n| match n.class.drv() {
                    Some(d) => {
                        let o = &drvs[d].outputs;
                        o.names()
                            .iter()
                            .filter_map(|x| o.path(x).cloned())
                            .collect()
                    }
                    None => BTreeSet::new(),
                })
                .collect(),
        }
    }

    fn secs(&self) -> f64 {
        self.model.now()
    }

    fn away(&self, e: ExecutorId) -> bool {
        self.knobs.outage.is_some_and(|o| o.away(e, self.secs()))
    }

    /// The machine goes: what runs there stops, and ends lost once the
    /// connection gives up.
    fn go_away(&mut self, o: Outage) {
        self.gone = true;
        let there: Vec<u64> = self
            .going
            .iter()
            .filter(|(t, g)| g.on == o.on && !self.lost.contains_key(t))
            .map(|(&t, _)| t)
            .collect();
        for t in there {
            self.model.stop(t);
            self.lost.insert(t, o.from + BREAK_NOTICE);
        }
    }

    fn sample(&mut self) {
        for (i, p) in self.profiles.iter().enumerate() {
            if !watched(p) {
                continue;
            }
            let m = &self.model.machines[i];
            let threads = f64::from(p.cap.cpu_milli) / 1000.0;
            // the owner's use is folded into the truth's solo times, so it
            // stays out of the model, but the room the decisions see is
            // what the round's sampler read
            // what the round's sampler read last by now; at zero, its first
            // reading, which it took during planning and logged as the run
            // started
            let owner = self
                .knobs
                .start
                .and_then(|s| {
                    let mine = || s.owner.iter().filter(|(_, host, _)| *host == p.host);
                    mine()
                        .take_while(|(t, _, _)| *t <= self.next_sample + 1e-9)
                        .last()
                        .or_else(|| mine().next())
                })
                .map_or((m.owner * 1000.0) as u32, |r| r.2);
            let q = &mut self.readings[i];
            q.push_back(Reading {
                owner_cpu_milli: owner,
                build_cpu_milli: (m.busy().min(threads) * 1000.0) as u32,
                build_mem_mb: p.cap.mem_mb,
                nah: false,
            });
            while q.len() > WINDOW {
                q.pop_front();
            }
        }
        self.next_sample = self.sample_after(self.next_sample);
    }

    /// When the sampler reads next after `t`. A round's record logs a
    /// reading at the first decision that saw it, so where the record has
    /// readings, they come when the round's decisions first had them:
    /// mixed-cold1 r2's sampler read luna's owner down from 1.9 to 0.4
    /// cores by 3.9 s, where a grid from zero has it at 5 s, and the build
    /// that went to luna at 3.9 s for real waited. Past the record, every
    /// `SAMPLE_EVERY`.
    fn sample_after(&self, t: f64) -> f64 {
        // each machine's reading of one sample is logged microseconds
        // apart; the sampler reads every 5 s, so a second is one sample
        const SAME_SAMPLE: f64 = 1.0;
        self.knobs
            .start
            .and_then(|s| {
                s.owner
                    .iter()
                    .map(|&(at, _, _)| at)
                    .find(|&at| at > t + SAME_SAMPLE)
            })
            .unwrap_or(t + SAMPLE_EVERY)
    }

    fn done(&mut self, ticket: u64, result: Result<Ran, JobError>) -> Done {
        let g = self.going.remove(&ticket).expect("a run going");
        Done {
            node: g.node,
            on: g.on,
            ticket,
            crowd: g.crowd,
            raced: g.raced,
            est: g.est,
            started: Duration::from_secs_f64(g.started),
            ended: Duration::from_secs_f64(self.secs()),
            staged: g.staged,
            result,
        }
    }
}

impl World for SimWorld<'_> {
    fn start(&mut self) {
        // the samplers ran through planning: one idle reading at zero
        self.sample();
    }

    fn now(&self) -> Duration {
        Duration::from_secs_f64(self.secs())
    }

    fn reached(&self, _: ExecutorId) -> bool {
        true
    }

    fn watched(&self, e: ExecutorId) -> bool {
        watched(&self.profiles[e.ix()])
    }

    /// Asked only of a machine the run took for away: one that went and
    /// has come back.
    fn answered(&mut self, e: ExecutorId) -> Option<Answer> {
        let o = self.knobs.outage?;
        (o.on == e && o.until.is_some_and(|u| self.secs() >= u)).then(|| Answer {
            hello: String::new(),
            came_back: true,
        })
    }

    fn look_for(&mut self, _: ExecutorId) {}

    fn readings(&self, e: ExecutorId) -> Option<VecDeque<Reading>> {
        watched(&self.profiles[e.ix()]).then(|| self.readings[e.ix()].clone())
    }

    fn probe(&mut self, up: &[ExecutorId]) -> Vec<ExecutorId> {
        up.iter().copied().filter(|&e| self.away(e)).collect()
    }

    /// The pool sets ran after a warm-up that made everything but the
    /// salted builds valid on every machine.
    fn survey(&mut self, on: &[ExecutorId], paths: BTreeSet<StorePath>) {
        let mut h = self.holdings.lock().expect("holdings");
        for &e in on {
            h.mark(
                e,
                paths
                    .iter()
                    .filter(|p| !self.made.contains(*p) || self.held[e.ix()].contains(*p))
                    .cloned(),
            );
        }
    }

    fn went_away(&mut self, _: ExecutorId) {}

    fn launch(&mut self, l: Launch) {
        let name = &self.names[l.node.ix()];
        let host = &self.profiles[l.on.ix()].host;
        let solo = self
            .truth
            .work(name, host)
            .unwrap_or_else(|| panic!("no recorded time of {name} anywhere"));
        let nth = self.copies.entry((l.node, l.on)).or_default();
        *nth += 1;
        let key = noise_key(self.knobs.seed, name, l.on.ix(), *nth);
        let work = solo.secs * (self.knobs.noise.sigma(name) * normal(key)).exp();
        let par = self.truth.par(name);
        let stage = self.truth.stage(name, host);
        let copied = l.need.iter().filter(|p| self.made.contains(*p)).count();
        if self.away(l.on) {
            self.lost.insert(l.ticket, self.secs() + CONNECT_TIMEOUT);
        } else {
            self.holdings
                .lock()
                .expect("holdings")
                .mark(l.on, l.need.iter().cloned());
            self.held[l.on.ix()].extend(l.need.iter().filter(|p| self.made.contains(*p)).cloned());
            let shares = self.publishes[l.node.ix()].iter().map(|p| p.0).collect();
            self.model
                .start_marked(l.ticket, l.on.ix(), stage, work, par, shares);
            self.bases
                .insert(l.ticket, (l.node, l.on, solo.basis, work));
        }
        self.going.insert(
            l.ticket,
            Going {
                node: l.node,
                on: l.on,
                crowd: l.crowd,
                raced: l.raced,
                est: l.est,
                started: self.secs(),
                staged: Staged {
                    copied,
                    took: Duration::from_secs_f64(stage),
                    copy_took: Duration::from_secs_f64(stage),
                    ..Staged::default()
                },
                cpu: work * par,
                marks: self.publishes[l.node.ix()]
                    .iter()
                    .map(|(_, o, p)| (o.clone(), p.clone()))
                    .collect(),
            },
        );
    }

    fn cancel(&mut self, ticket: u64) {
        // cut on a machine that went away: it ends lost all the same
        if self.lost.contains_key(&ticket) {
            return;
        }
        if self.model.stop(ticket) {
            let d = self.done(ticket, Err(JobError::Cancelled));
            self.cut.push_back(d);
        }
    }

    fn copy_home(&mut self, outs: BTreeSet<StorePath>, _: Arc<BTreeSet<StorePath>>) {
        self.held[0].extend(outs.iter().cloned());
        self.holdings
            .lock()
            .expect("holdings")
            .mark(ExecutorId::from_ix(0), outs);
    }

    /// The bench's roots are built at home (`preferLocalBuild`), so this
    /// copies nothing there; elsewhere it is counted, not timed.
    fn copy_roots_home(
        &mut self,
        roots: &BTreeSet<StorePath>,
        _: &BTreeSet<StorePath>,
    ) -> Result<Staged, String> {
        let mut h = self.holdings.lock().expect("holdings");
        let home = ExecutorId::from_ix(0);
        let copied = roots.iter().filter(|p| !h.holds(home, p)).count();
        h.mark(home, roots.iter().cloned());
        Ok(Staged {
            copied,
            ..Staged::default()
        })
    }

    fn feed(&mut self) -> Feed {
        Feed::Ended
    }

    fn next(&mut self, tick: Duration) -> Option<drive::Event> {
        if let Some(d) = self.cut.pop_front() {
            return Some(drive::Event::Done(d));
        }
        let deadline = self.secs() + tick.as_secs_f64();
        assert!(
            deadline < HORIZON,
            "the replay passed {HORIZON} s with {} runs going",
            self.going.len()
        );
        loop {
            if let Some((&ticket, _)) = self
                .lost
                .iter()
                .filter(|&(_, &t)| t <= self.secs() + 1e-9)
                .min_by(|a, b| a.1.total_cmp(b.1).then(a.0.cmp(b.0)))
            {
                self.lost.remove(&ticket);
                let on = &self.profiles[self.going[&ticket].on.ix()].name;
                let why = format!("{on} stopped answering");
                return Some(drive::Event::Done(
                    self.done(ticket, Err(JobError::Lost(why))),
                ));
            }
            if let Some(o) = self.knobs.outage
                && !self.gone
                && self.secs() >= o.from - 1e-9
            {
                self.go_away(o);
                continue;
            }
            let mut limit = deadline.min(self.next_sample);
            if let Some(&t) = self.lost.values().min_by(|a, b| a.total_cmp(b)) {
                limit = limit.min(t);
            }
            if let Some(o) = self.knobs.outage
                && !self.gone
            {
                limit = limit.min(o.from);
            }
            match self.model.step(limit) {
                Some((_, Step::Built(ticket))) => {
                    let g = &self.going[&ticket];
                    let (on, node) = (g.on, g.node);
                    let outs = self.outs[node.ix()].clone();
                    self.held[on.ix()].extend(outs);
                    let cpu = self.going[&ticket].cpu;
                    let used = Usage::Daemon(Reported::cpu_only(Duration::from_secs_f64(cpu)));
                    return Some(drive::Event::Done(self.done(ticket, Ok(Ran::Daemon(used)))));
                }
                Some((t, Step::Marked(ticket, k))) => {
                    let g = &self.going[&ticket];
                    let (output, path) = g.marks[k].clone();
                    self.held[g.on.ix()].insert(path.clone());
                    return Some(drive::Event::Published(Published {
                        node: g.node,
                        on: g.on,
                        ticket,
                        output,
                        path,
                        at: Duration::from_secs_f64(t),
                    }));
                }
                Some((_, Step::Staged(_))) => {}
                None => {
                    if self.secs() >= self.next_sample - 1e-9 {
                        self.sample();
                    }
                    if self.secs() >= deadline - 1e-9 {
                        return None;
                    }
                }
            }
        }
    }

    fn settle(&mut self) {}
}

/// One replay's result.
pub struct Replay {
    pub report: Report,
    pub bases: BTreeMap<u64, (NodeId, ExecutorId, Basis, f64)>,
    pub names: Vec<String>,
}

impl Replay {
    pub fn makespan(&self) -> f64 {
        self.report.wall.as_secs_f64()
    }

    /// Finished builds per executor: the runs that completed their job.
    pub fn builds_on(&self, executors: usize) -> Vec<usize> {
        let mut n = vec![0; executors];
        for t in self.report.trace.iter().filter(|t| t.ok && !t.cancelled) {
            n[t.on] += 1;
        }
        n
    }

    /// What started at once, before anything ended: (job, executor).
    pub fn first_round(&self) -> Vec<(String, usize)> {
        self.report
            .events
            .iter()
            .take_while(|e| e.t == 0.0)
            .filter_map(|e| match e.what {
                crate::record::What::Start {
                    node,
                    on,
                    raced: false,
                    ..
                } => Some((self.names[node as usize].clone(), on)),
                _ => None,
            })
            .collect()
    }

    /// The first round's placements, as the log prints them.
    pub fn first_places(&self) -> Vec<super::set::Placed> {
        self.report
            .events
            .iter()
            .take_while(|e| e.t == 0.0)
            .filter_map(|e| match &e.what {
                crate::record::What::Place { node, on, terms } if !terms.is_empty() => {
                    Some(super::set::Placed {
                        name: self.names[*node as usize].clone(),
                        on: *on,
                        // printed to 0.1 s
                        runs: terms
                            .iter()
                            .map(|t| (t.on, (t.run * 10.0).round() / 10.0))
                            .collect(),
                    })
                }
                _ => None,
            })
            .collect()
    }

    /// The first admission's placements with every machine's terms, as a
    /// version 2 record has them.
    pub fn first_terms(&self) -> Vec<super::set::PlacedTerms> {
        let first_start = self
            .report
            .events
            .iter()
            .find(|e| matches!(e.what, crate::record::What::Start { .. }))
            .map_or(0.0, |e| e.t);
        self.report
            .events
            .iter()
            .take_while(|e| e.t <= first_start)
            .filter_map(|e| match &e.what {
                crate::record::What::Place { node, on, terms } if !terms.is_empty() => {
                    Some(super::set::PlacedTerms {
                        name: self.names[*node as usize].clone(),
                        on: *on,
                        terms: terms
                            .iter()
                            .map(|t| super::set::Term {
                                on: t.on,
                                wait: t.wait,
                                ship: t.ship,
                                run: t.run,
                                harm: t.harm,
                                risk: t.risk,
                                fits: t.fits,
                            })
                            .collect(),
                    })
                }
                _ => None,
            })
            .collect()
    }

    /// The cpu-seconds of the runs stopped because another copy of their
    /// job finished first: their walls (staging aside) times the cores
    /// each keeps busy.
    pub fn wasted(&self, truth: &Truth) -> f64 {
        self.report
            .trace
            .iter()
            .filter(|t| t.cancelled)
            .map(|t| (t.end_s - t.start_s - t.stage_s).max(0.0) * truth.par(&t.name))
            .sum()
    }

    /// Of the winning runs' build seconds, the share from fitted solo
    /// times; and whether the last build to end had a fitted time.
    pub fn fitted(&self) -> (f64, bool) {
        let won: Vec<&crate::drive::TraceEntry> = self
            .report
            .trace
            .iter()
            .filter(|t| t.ok && !t.cancelled)
            .collect();
        let (mut all, mut fit) = (0.0, 0.0);
        for t in &won {
            if let Some((_, _, b, secs)) = self.bases.get(&t.ticket) {
                all += secs;
                if *b == Basis::Fitted {
                    fit += secs;
                }
            }
        }
        // the root ends last and takes no time: the last that does
        let last = won
            .iter()
            .filter(|t| {
                self.bases
                    .get(&t.ticket)
                    .is_some_and(|b| b.2 != Basis::Untimed)
            })
            .max_by(|a, b| a.end_s.total_cmp(&b.end_s))
            .and_then(|t| self.bases.get(&t.ticket))
            .is_some_and(|b| b.2 == Basis::Fitted);
        (if all > 0.0 { fit / all } else { 0.0 }, last)
    }
}

/// One replay of `dag` on `profiles`, learning into `history` as a real
/// run does.
pub fn replay(
    dag: &[DagNode],
    profiles: &[Profile],
    truth: &Truth,
    history: &mut History,
    knobs: Knobs<'_>,
) -> Replay {
    let (mut plan, mut drvs) = plan_of(dag, knobs.start);
    let seats: Vec<crate::cost::Seat> = profiles.iter().map(Profile::seat).collect();
    let estimates = crate::cost::estimate_all(&plan, history, &seats);
    let rank = crate::cost::ranks(
        &plan,
        |n| estimates[0][n.ix()].duration,
        &crate::cost::Publishing::of(&plan, history),
    );
    let holdings = Mutex::new(Holdings::new(profiles.len()));
    let drv_bytes: BTreeMap<&str, u64> = dag
        .iter()
        .filter_map(|n| Some((n.name.as_str(), n.drv_bytes?)))
        .collect();
    let mut world = SimWorld::new(
        &plan, &drvs, history, profiles, truth, &holdings, knobs, &drv_bytes,
    );
    let names = world.names.clone();
    let report = drive::run(
        Inputs {
            plan: &mut plan,
            drvs: &mut drvs,
            profiles,
            history,
            estimates,
            rank,
            // `sim` sends stderr to /dev/null but with -v
            quiet: false,
            nar_cache: None,
            feeding: false,
            holdings: &holdings,
            policy: knobs.policy,
        },
        &mut world,
    );
    Replay {
        report,
        bases: world.bases,
        names,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dag_node(name: &str, deps: &[&str], outputs: &[&str], reads_meta: &[&str]) -> DagNode {
        DagNode {
            name: name.into(),
            pname: name.into(),
            deps: deps.iter().map(|d| d.to_string()).collect(),
            prefer_local: false,
            parallel: false,
            features: Vec::new(),
            nix: None,
            drv_bytes: None,
            outputs: outputs.iter().map(|o| o.to_string()).collect(),
            reads: reads_meta
                .iter()
                .map(|d| (d.to_string(), vec!["meta".to_string()]))
                .collect(),
        }
    }

    #[test]
    fn a_pipelined_crate_chain_is_predicted_from_when_each_crate_publishes() {
        // c0 <- c1 <- c2, 100 s each on one core, each compile reading its
        // dependency's metadata; bin links all three in 10 s
        let dag = vec![
            dag_node("c0", &[], &["meta"], &[]),
            dag_node("c1", &["c0"], &["meta"], &["c0"]),
            dag_node("c2", &["c1"], &["meta"], &["c1"]),
            dag_node("bin", &["c0", "c1", "c2"], &[], &[]),
        ];
        let mut p = Profile::new(
            "daemon".into(),
            crate::cost::Resources {
                cpu_milli: 8000,
                mem_mb: 16000,
                net_slots: 4,
                disk_iops: 100_000,
            },
            crate::executor::Platform::new(&["x86_64-linux"], &[]),
        );
        p.physical_cores = 8;
        let profiles = vec![p];
        let host = profiles[0].host.as_str();
        let truth = Truth::given(
            &[
                ("c0", 100.0, 1.0),
                ("c1", 100.0, 1.0),
                ("c2", 100.0, 1.0),
                ("bin", 10.0, 1.0),
            ],
            &[host],
        );
        let noise = Noise::none();
        let knobs = Knobs {
            seed: 1,
            noise: &noise,
            policy: Policy::default(),
            world: Scenario::default(),
            outage: None,
            start: None,
        };
        // measured before, on one core, so none is charged the machine
        let mut known = History::default();
        let subject = |name: &'static str| crate::history::Subject {
            kind: crate::history::JobKind::Build,
            system: "x86_64-linux",
            pname: name,
            role: None,
            shape: None,
        };
        for (name, secs) in [("c0", 100), ("c1", 100), ("c2", 100), ("bin", 10)] {
            known.record_job(
                &subject(name),
                &crate::history::Measured {
                    wall: Duration::from_secs(secs),
                    usage: Usage::daemon_cpu(Duration::from_secs(secs)),
                    scratch: crate::scratch::Scratch::Disk,
                },
            );
        }
        // no crate has published early: one after another, then bin
        let whole = replay(&dag, &profiles, &truth, &mut known.clone(), knobs);
        assert!(
            (whole.makespan() - 310.0).abs() < 1.0,
            "{}",
            whole.makespan()
        );
        // each publishes its metadata 40% in: c1 starts at 40 s, c2 at
        // 80 s and ends at 180 s, then bin
        let meta = OutputName::new("meta").unwrap();
        for name in ["c0", "c1", "c2"] {
            known.record_published(&subject(name), &meta, 0.4);
        }
        let mut learned = known.clone();
        let piped = replay(&dag, &profiles, &truth, &mut learned, knobs);
        assert!(
            (piped.makespan() - 190.0).abs() < 1.0,
            "{}",
            piped.makespan()
        );
        let publishes = piped
            .report
            .events
            .iter()
            .filter(|e| matches!(e.what, crate::record::What::Publish { first: true, .. }))
            .count();
        assert_eq!(publishes, 3);
        // and the run learned the shares it saw again
        let share = learned.published_share(&subject("c1"), &meta).unwrap();
        assert!((share - 0.4).abs() < 1e-6, "{share}");
    }

    #[test]
    fn a_salt_reorders_ties_but_never_puts_a_build_before_its_inputs() {
        let set = super::super::set::Set::load("2026-12-10-wide-two1").unwrap();
        let orders: Vec<Vec<String>> = (0..8)
            .map(|seed| {
                let dag = salted(&set.dag, seed);
                let at: BTreeMap<&str, usize> = dag
                    .iter()
                    .enumerate()
                    .map(|(i, n)| (n.name.as_str(), i))
                    .collect();
                for (i, n) in dag.iter().enumerate() {
                    assert!(n.deps.iter().all(|d| at[d.as_str()] < i), "{}", n.name);
                }
                dag.into_iter().map(|n| n.name).collect()
            })
            .collect();
        let distinct: std::collections::BTreeSet<_> = orders.iter().collect();
        assert!(distinct.len() > 4, "{} orders of 8", distinct.len());
    }
}
