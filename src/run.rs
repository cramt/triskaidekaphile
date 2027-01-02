//! Drives the scheduler against real executors: each admitted job stages its
//! inputs on its executor, then is one `BuildPathsWithResults` on a pooled
//! connection, on its own thread. The decisions are `crate::drive`'s; this
//! is the world they act on.
//!
//! The daemon is asked for one node at a time, and only once that node's
//! inputs are valid, so the ordering is triskaidekaphile's and the daemon never
//! discovers work on its own.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crate::cost::Estimate;
use crate::drive::{self, Done, Event, Feed, Inputs, JobError, Launch, Published, Ran};
use crate::executor::{Answer, Executor, Profile};
use crate::history::History;
use crate::load::Reading;
use crate::plan::{Class, Plan};
use crate::prefetch::{NarCache, NarInfo};
use crate::sched::ExecutorId;
use crate::stage::{self, Holdings, Sources, Staged};
use crate::store::drv::Derivation;
use crate::store::path::{DrvPath, StorePath};
use crate::stream::Growth;
use crate::worker::usage::{self, Usage};
use crate::worker::{self, DerivedPath, Options};

pub use crate::drive::{Report, TraceEntry};

/// Stops one run of a job from the driver's thread, whether the run is
/// still staging (it then never starts its build) or already building (its
/// connection is cut, and the daemon kills the build).
#[derive(Clone)]
struct Cancel(Arc<Mutex<Cut>>);

enum Cut {
    Staging,
    Building(worker::Canceller),
    /// The run is over; a late cancel must not cut a pooled connection.
    Ended,
    Cancelled,
}

impl Cancel {
    fn new() -> Cancel {
        Cancel(Arc::new(Mutex::new(Cut::Staging)))
    }

    fn fire(&self) {
        let mut cut = self.0.lock().expect("cancel");
        if let Cut::Building(c) = &*cut {
            c.cancel();
        }
        if !matches!(*cut, Cut::Ended) {
            *cut = Cut::Cancelled;
        }
    }

    /// False if the run was cancelled before its build began.
    fn arm(&self, c: worker::Canceller) -> bool {
        let mut cut = self.0.lock().expect("cancel");
        match *cut {
            Cut::Cancelled => false,
            _ => {
                *cut = Cut::Building(c);
                true
            }
        }
    }

    /// Ends the run; true if it had been cancelled.
    fn end(&self) -> bool {
        let mut cut = self.0.lock().expect("cancel");
        let was = matches!(*cut, Cut::Cancelled);
        *cut = Cut::Ended;
        was
    }
}

/// `published` hears each output the build publishes before it ends.
/// `fallback` is built when no substituter has what `req` substitutes.
fn build(
    exec: &Executor,
    opts: &Options,
    req: &[DerivedPath],
    fallback: Option<&DerivedPath>,
    cancel: &Cancel,
    published: &mut dyn FnMut(worker::Published),
) -> Result<Ran, JobError> {
    let mut c = exec
        .checkout_with(Some(opts))
        .map_err(|e| JobError::Lost(e.to_string()))?;
    // A daemon that does not trust us ignores `build-dir` with a warning
    // and builds on disk, and history would file that run under RAM. A
    // failure in RAM puts the build back on disk there instead.
    if opts.build_dir.is_some() && c.trusted != Some(true) {
        exec.give_back(c);
        return Err(JobError::Failed(format!(
            "{} does not trust this user, so it would not take a build dir",
            exec.profile.name
        )));
    }
    if !cancel.arm(c.canceller()) {
        exec.give_back(c);
        return Err(JobError::Cancelled);
    }
    let fallback = fallback.map(|f| (f, fallback_options(opts, &exec.profile)));
    let (r, reusable) = realise(&mut c, req, fallback, published);
    // ended before the connection goes back, so no late cancel cuts it in
    // the pool
    if cancel.end() {
        // whatever the cut connection made of it
        return Err(JobError::Cancelled);
    }
    if reusable {
        exec.give_back(c);
    }
    r
}

/// A substitute's fallback runs on its connection, which has one job and
/// no say over cores, but the daemon realises everything missing under
/// the derivation by itself, none of which the plan has as a node.
fn fallback_options(opts: &Options, p: &Profile) -> Options {
    Options {
        max_jobs: u64::from(p.physical_cores.max(1)),
        cores: 0,
        substitute: true,
        ..opts.clone()
    }
}

/// `req`, and `fallback` with its options on the same connection if the
/// daemon finds no substituter for it: a plan that took a cache's
/// remembered word for a path builds it, as Nix would, instead of failing
/// the run. The bool is whether the connection is fit for another op.
fn realise(
    c: &mut worker::Connection,
    req: &[DerivedPath],
    fallback: Option<(&DerivedPath, Options)>,
    published: &mut dyn FnMut(worker::Published),
) -> (Result<Ran, JobError>, bool) {
    let (why, (f, opts)) = match (build_on(c, req, published), fallback) {
        ((Ok(used), reusable), _) => return (Ok(Ran::Daemon(used)), reusable),
        ((Err(Failure::NoSubstituters(why)), true), Some(f)) => (why, f),
        ((Err(e), reusable), _) => return (Err(e.into()), reusable),
    };
    if let Err(e) = c.set_options(&opts) {
        return (
            Err(JobError::Lost(format!(
                "{why}; then setting options to build it: {e}"
            ))),
            false,
        );
    }
    match build_on(c, std::slice::from_ref(f), published) {
        (Ok(used), reusable) => (Ok(Ran::BuiltInstead(used)), reusable),
        (Err(e), reusable) => (Err(e.into()), reusable),
    }
}

/// How one `BuildPathsWithResults` went wrong.
enum Failure {
    /// A substitute the daemon found no substituter for.
    NoSubstituters(String),
    Job(JobError),
}

impl From<Failure> for JobError {
    fn from(f: Failure) -> JobError {
        match f {
            Failure::NoSubstituters(why) => JobError::Failed(why),
            Failure::Job(e) => e,
        }
    }
}

/// The build's result, and whether the connection is fit for another op.
fn build_on(
    c: &mut worker::Connection,
    req: &[DerivedPath],
    published: &mut dyn FnMut(worker::Published),
) -> (Result<Usage, Failure>, bool) {
    let mut run = |c: &mut worker::Connection| -> worker::Result<Result<Usage, Failure>> {
        let mark = c.usage_mark();
        let before = c.children_cpu();
        let results = c.build_paths_with(req, published)?;
        let used = mark.and_then(|m| c.usage_since(m));
        let reaped = match (before, c.children_cpu()) {
            (Some(b), Some(a)) => Some(a.saturating_sub(b)),
            _ => None,
        };
        let mut daemon = None;
        for r in &results {
            if !r.status.success() {
                let why = format!("{:?}: {}", r.status, r.msg);
                return Ok(Err(match r.status {
                    worker::BuildStatus::NoSubstituters => Failure::NoSubstituters(why),
                    _ => Failure::Job(JobError::Failed(why)),
                }));
            }
            daemon = r.reported.or(daemon);
        }
        Ok(Ok(usage::best(used, daemon, reaped)))
    };
    match run(c) {
        Ok(r) => (r, true),
        // a daemon-side error ends the op cleanly; an IO error may not have
        Err(e @ worker::Error::Daemon(_)) => {
            (Err(Failure::Job(JobError::Failed(e.to_string()))), true)
        }
        Err(e) => (Err(Failure::Job(JobError::Lost(e.to_string()))), false),
    }
}

/// The NAR cache and what can be fetched into it.
pub struct Prefetching<'a> {
    pub cache: &'a NarCache,
    pub infos: &'a BTreeMap<StorePath, NarInfo>,
    pub agent: &'a ureq::Agent,
}

pub struct Driver<'a> {
    /// Grows while the run goes when `feed` is given.
    pub plan: &'a mut Plan,
    pub drvs: &'a mut BTreeMap<DrvPath, Derivation>,
    /// The first is home: where the plan was made and the roots must end up.
    pub executors: &'a [Executor],
    /// The local daemon, where the `.drv` files are. Never given work.
    pub local: &'a Executor,
    pub history: &'a mut History,
    /// Per executor, per node. Worked out again as jobs finish, so a run
    /// learns from its own first builds.
    pub estimates: Vec<Vec<Estimate>>,
    /// Asked by staging which paths a remote executor could substitute.
    pub caches: &'a crate::prefetch::Caches<'a>,
    pub rank: Vec<Duration>,
    pub quiet: bool,
    pub prefetch: Option<Prefetching<'a>>,
    /// More of the plan, while an evaluator still hands derivations over
    /// (`crate::stream`). The run ends when the plan is done and the last
    /// growth came.
    pub feed: Option<mpsc::Receiver<Growth>>,
    /// The decision constants; `Policy::default()` but for an experiment.
    pub policy: crate::policy::Policy,
}

impl Driver<'_> {
    pub fn run(self) -> Report {
        let Driver {
            plan,
            drvs,
            executors,
            local,
            history,
            estimates,
            caches,
            rank,
            quiet,
            prefetch,
            feed,
            policy,
        } = self;
        let holdings = Mutex::new(Holdings::new(executors.len()));
        let sources = Sources {
            executors,
            local,
            caches: Some(caches),
        };
        let profiles: Vec<Profile> = executors.iter().map(|e| e.profile.clone()).collect();
        let inputs = Inputs {
            plan,
            drvs,
            profiles: &profiles,
            history,
            estimates,
            rank,
            quiet,
            nar_cache: prefetch.as_ref().map(|p| p.cache.url()),
            feeding: feed.is_some(),
            holdings: &holdings,
            policy,
        };
        thread::scope(|s| {
            let (tx, rx) = mpsc::channel();
            let mut world = RealWorld {
                s,
                executors,
                local,
                sources: &sources,
                holdings: &holdings,
                prefetch: prefetch.as_ref(),
                feed,
                t0: Instant::now(),
                tx,
                rx,
                cancels: BTreeMap::new(),
                threads: Vec::new(),
            };
            drive::run(inputs, &mut world)
        })
    }
}

/// The executors, a thread per run, and the channel the runs end on.
struct RealWorld<'scope, 'env> {
    s: &'scope thread::Scope<'scope, 'env>,
    executors: &'env [Executor],
    local: &'env Executor,
    sources: &'env Sources<'env>,
    holdings: &'env Mutex<Holdings>,
    prefetch: Option<&'env Prefetching<'env>>,
    feed: Option<mpsc::Receiver<Growth>>,
    t0: Instant,
    /// Each run's publications as they come, and its end.
    tx: mpsc::Sender<Event>,
    rx: mpsc::Receiver<Event>,
    /// Each run still going, by ticket.
    cancels: BTreeMap<u64, Cancel>,
    threads: Vec<thread::ScopedJoinHandle<'scope, ()>>,
}

impl drive::World for RealWorld<'_, '_> {
    fn start(&mut self) {
        self.t0 = Instant::now();
    }

    fn now(&self) -> Duration {
        self.t0.elapsed()
    }

    fn reached(&self, e: ExecutorId) -> bool {
        self.executors[e.ix()].reached
    }

    fn watched(&self, e: ExecutorId) -> bool {
        self.executors[e.ix()].watch.is_some()
    }

    fn answered(&mut self, e: ExecutorId) -> Option<Answer> {
        self.executors[e.ix()].answered()
    }

    fn look_for(&mut self, e: ExecutorId) {
        self.executors[e.ix()].look_for();
    }

    fn readings(&self, e: ExecutorId) -> Option<VecDeque<Reading>> {
        self.executors[e.ix()].watch.as_ref().map(|w| w.readings())
    }

    /// Every idle connection goes first: after one broke, the rest of a
    /// pool may be just as dead, and a stale one would fail the retry too.
    fn probe(&mut self, up: &[ExecutorId]) -> Vec<ExecutorId> {
        let executors = self.executors;
        for e in executors {
            e.forget_idle();
        }
        thread::scope(|s| {
            let probes: Vec<_> = up
                .iter()
                .map(|&e| (e, s.spawn(move || executors[e.ix()].probe())))
                .collect();
            probes
                .into_iter()
                .filter_map(|(e, p)| (!p.join().expect("probe")).then_some(e))
                .collect()
        })
    }

    fn survey(&mut self, on: &[ExecutorId], paths: BTreeSet<StorePath>) {
        survey(self.executors, on, self.local, self.holdings, paths);
    }

    fn went_away(&mut self, e: ExecutorId) {
        self.executors[e.ix()].went_away();
    }

    fn launch(&mut self, l: Launch) {
        let cancel = Cancel::new();
        self.cancels.insert(l.ticket, cancel.clone());
        let (tx, holdings, sources, prefetch, t0) = (
            self.tx.clone(),
            self.holdings,
            self.sources,
            self.prefetch,
            self.t0,
        );
        let exec = &self.executors[l.on.ix()];
        self.threads.retain(|t| !t.is_finished());
        self.threads.push(self.s.spawn(move || {
            let Launch {
                node,
                on,
                ticket,
                crowd,
                raced,
                est,
                class,
                opts,
                need,
                request: req,
                fallback,
                substitutable,
            } = l;
            let started = t0.elapsed();
            let (staged, result) = if let Class::Prefetch { path, .. } = &class {
                let p = prefetch.expect("a prefetch node means prefetching is on");
                let r = p
                    .cache
                    .fetch(path, &p.infos[path], p.agent)
                    .map(|bytes| Ran::Prefetched { bytes })
                    .map_err(|e| JobError::Failed(format!("prefetch: {e}")));
                (Staged::default(), r)
            } else {
                // the job's own outputs only: the daemon builds nothing
                // else in its op, whose inputs were staged
                let own = class.drv().cloned();
                let tx = tx.clone();
                let mut published = |p: worker::Published| {
                    if own.as_ref() == Some(&p.drv) {
                        let _ = tx.send(Event::Published(Published {
                            node,
                            on,
                            ticket,
                            output: p.output,
                            path: p.path,
                            at: t0.elapsed(),
                        }));
                    }
                };
                let t = std::time::Instant::now();
                match stage::stage(sources, on, &need, &substitutable, holdings) {
                    Ok(st) => (
                        st,
                        build(
                            exec,
                            &opts,
                            &req,
                            fallback.as_ref(),
                            &cancel,
                            &mut published,
                        ),
                    ),
                    // what it did is lost with the error, but not how long
                    // it took to fail
                    Err(e) => (
                        Staged {
                            took: t.elapsed(),
                            ..Staged::default()
                        },
                        Err(JobError::Lost(format!("staging inputs: {e}"))),
                    ),
                }
            };
            let _ = tx.send(Event::Done(Done {
                node,
                on,
                ticket,
                crowd,
                raced,
                est,
                started,
                ended: t0.elapsed(),
                staged,
                result,
            }));
        }));
    }

    fn cancel(&mut self, ticket: u64) {
        if let Some(c) = self.cancels.remove(&ticket) {
            c.fire();
        }
    }

    fn copy_home(&mut self, outs: BTreeSet<StorePath>, substitutable: Arc<BTreeSet<StorePath>>) {
        let (holdings, sources) = (self.holdings, self.sources);
        let home = ExecutorId::from_ix(0);
        self.threads.push(self.s.spawn(move || {
            if let Err(e) = stage::stage(sources, home, &outs, &substitutable, holdings) {
                // the consumer's own staging tries again
                eprintln!("triskaidekaphile: copying outputs home early: {e}");
            }
        }));
    }

    fn copy_roots_home(
        &mut self,
        roots: &BTreeSet<StorePath>,
        substitutable: &BTreeSet<StorePath>,
    ) -> Result<Staged, String> {
        stage::stage(
            self.sources,
            ExecutorId::from_ix(0),
            roots,
            substitutable,
            self.holdings,
        )
    }

    /// The receiver goes once the feed is over, as the run asks no more.
    fn feed(&mut self) -> Feed {
        let Some(rx) = &self.feed else {
            return Feed::Ended;
        };
        match rx.try_recv() {
            Ok(g) => {
                if g.last.is_some() {
                    self.feed = None;
                }
                Feed::Growth(g)
            }
            Err(mpsc::TryRecvError::Empty) => Feed::Empty,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.feed = None;
                Feed::Ended
            }
        }
    }

    fn next(&mut self, tick: Duration) -> Option<Event> {
        match self.rx.recv_timeout(tick) {
            Ok(Event::Done(d)) => {
                self.cancels.remove(&d.ticket);
                Some(Event::Done(d))
            }
            Ok(p @ Event::Published(_)) => Some(p),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(e) => panic!("job threads gone: {e}"),
        }
    }

    fn settle(&mut self) {
        for t in self.threads.drain(..) {
            if let Err(p) = t.join() {
                std::panic::resume_unwind(p);
            }
        }
    }
}

/// What each store already holds of `paths`, and how big each is, so the
/// first placements cost real shipping and not a guess. The sizes come
/// from the local daemon, where the `.drv` files and sources are: an
/// unknown size is a 20 MiB guess, and a few hundred sources guessed that
/// way swamp the estimate.
fn survey(
    executors: &[Executor],
    which: &[ExecutorId],
    local: &Executor,
    holdings: &Mutex<Holdings>,
    paths: BTreeSet<StorePath>,
) {
    let all: Vec<StorePath> = paths.into_iter().collect();
    if all.is_empty() {
        return;
    }
    // Each store is asked on a thread of its own: the local daemon's path
    // infos and every machine's valid paths, about the same ~25,000 paths
    // on a deploy, had each waited for the one before, between the
    // evaluation's end and the first job.
    std::thread::scope(|s| {
        s.spawn(|| {
            let infos = local.checkout().and_then(|mut c| {
                let v = c.query_path_infos(&all);
                local.give_back(c);
                v
            });
            match infos {
                Ok(v) => {
                    let mut h = holdings.lock().expect("holdings");
                    for (p, info) in all.iter().zip(v) {
                        if let Some(info) = info {
                            h.learn(p.clone(), info);
                        }
                    }
                }
                Err(err) => {
                    eprintln!("triskaidekaphile: asking the local daemon for path sizes: {err}")
                }
            }
        });
        for &id in which {
            let (e, all) = (&executors[id.ix()], &all);
            s.spawn(move || {
                let valid = e.checkout().and_then(|mut c| {
                    let v = c.query_valid_paths(all, false);
                    e.give_back(c);
                    v
                });
                match valid {
                    Ok(v) => holdings.lock().expect("holdings").mark(id, v),
                    Err(err) => eprintln!(
                        "triskaidekaphile: asking {} what it holds: {err}",
                        e.profile.name
                    ),
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::path::OutputName;
    use crate::worker::wire::{write_bytes, write_u64};

    const OUT: &str = "/nix/store/0123456789abcdfghijklmnpqrsvwxyz-gone-1.0";
    const DRV: &str = "/nix/store/1123456789abcdfghijklmnpqrsvwxyz-gone-1.0.drv";

    /// A daemon's reply to one `BuildPathsWithResults` at protocol 1.38.
    fn result(w: &mut Vec<u8>, answers: &str, status: u64, msg: &str) {
        write_u64(w, worker::STDERR_LAST).unwrap();
        write_u64(w, 1).unwrap();
        write_bytes(w, answers.as_bytes()).unwrap();
        write_u64(w, status).unwrap();
        write_bytes(w, msg.as_bytes()).unwrap();
        // times built, non-deterministic, start, stop, two empty cpu
        // optionals, no realisations
        for n in [1, 0, 0, 0, 0, 0, 0] {
            write_u64(w, n).unwrap();
        }
    }

    fn substitute() -> Vec<DerivedPath> {
        vec![DerivedPath::Opaque(StorePath::parse(OUT).unwrap())]
    }

    fn producer() -> DerivedPath {
        DerivedPath::Built {
            drv: DrvPath::parse(DRV).unwrap(),
            outputs: [OutputName::new("out").unwrap()].into(),
        }
    }

    const NO_SUBSTITUTERS: u64 = 14;
    const PERMANENT_FAILURE: u64 = 3;
    const NONE_HAS_IT: &str = "path is required, but there is no substituter that can build it";

    // saturn's pnpm-12.26.0 on 2026-12-28 and luna's 246 on 2026-12-29:
    // planned as substitutes on hits remembered from weeks before, failed,
    // and took the whole deploy over to nix
    #[test]
    fn a_substitute_no_substituter_has_is_built_instead() {
        let mut reply = Vec::new();
        result(&mut reply, OUT, NO_SUBSTITUTERS, NONE_HAS_IT);
        // SetOptions, then the build
        write_u64(&mut reply, worker::STDERR_LAST).unwrap();
        result(&mut reply, &format!("{DRV}!out"), 0, "");
        let mut c = worker::scripted(reply, 38);
        let opts = Options {
            max_jobs: 8,
            ..Options::default()
        };
        let (r, reusable) = realise(
            &mut c,
            &substitute(),
            Some((&producer(), opts.clone())),
            &mut |_| {},
        );
        assert!(matches!(r, Ok(Ran::BuiltInstead(_))), "{r:?}");
        assert!(reusable);
        assert_eq!(c.options(), Some(&opts));
    }

    #[test]
    fn without_a_producer_no_substituter_fails_the_substitute() {
        let mut reply = Vec::new();
        result(&mut reply, OUT, NO_SUBSTITUTERS, NONE_HAS_IT);
        let mut c = worker::scripted(reply, 38);
        let (r, _) = realise(&mut c, &substitute(), None, &mut |_| {});
        let Err(JobError::Failed(why)) = r else {
            panic!("{r:?}")
        };
        assert!(why.starts_with("NoSubstituters: "), "{why}");
    }

    // a substitute that failed some other way (a bad NAR, a signature) is
    // the cache's to fix, not hidden under a build
    #[test]
    fn only_no_substituter_falls_back() {
        let mut reply = Vec::new();
        result(&mut reply, OUT, PERMANENT_FAILURE, "hash mismatch");
        let mut c = worker::scripted(reply, 38);
        let (r, _) = realise(
            &mut c,
            &substitute(),
            Some((&producer(), Options::default())),
            &mut |_| {},
        );
        let Err(JobError::Failed(why)) = r else {
            panic!("{r:?}")
        };
        assert!(why.starts_with("PermanentFailure: "), "{why}");
    }
}
