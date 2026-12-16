//! The decision constants a run can be told to use in place of its own:
//! the simulator asks policy questions with them (`triskaidekaphile sim SET
//! --set hedge_share=0.5`, docs/research/simulator.md, step 7), and a real
//! run keeps `Policy::default()`, which is what each constant's comment
//! argues for.
//!
//! A knob is named by `Knob`, so a misspelt one is a parse error and not a
//! setting that silently changes nothing.

use std::fmt;
use std::str::FromStr;
use std::time::Duration;

/// A share of something, in (0, 1].
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Share(f64);

impl Share {
    pub fn new(x: f64) -> Result<Share, String> {
        if x > 0.0 && x <= 1.0 {
            Ok(Share(x))
        } else {
            Err(format!("{x} is not a share in (0, 1]"))
        }
    }

    pub fn get(self) -> f64 {
        self.0
    }
}

/// A finite multiplier above zero.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Factor(f64);

impl Factor {
    pub fn new(x: f64) -> Result<Factor, String> {
        if x > 0.0 && x.is_finite() {
            Ok(Factor(x))
        } else {
            Err(format!("{x} is not a factor above 0"))
        }
    }

    pub fn get(self) -> f64 {
        self.0
    }
}

/// Hedging the head of the critical path: see `Policy::hedge`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hedge {
    /// Jobs ranked within this share of the top rank are its head.
    pub share: Share,
    /// A second run starts only where it is expected to take at most this
    /// many times what the first still needs.
    pub margin: Factor,
}

/// The order the head (`sched::ORDERED_SHARE`) is placed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadOrder {
    /// Highest rank first, each job to its best machine as it comes.
    Rank,
    /// Each order tried, the one whose last job is expected to end soonest
    /// (`place::Placer::order_head`).
    SoonestEnd,
}

/// A number of cores above zero.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Cores(f64);

impl Cores {
    pub fn new(x: f64) -> Result<Cores, String> {
        if x > 0.0 && x.is_finite() {
            Ok(Cores(x))
        } else {
            Err(format!("{x} is not a number of cores above 0"))
        }
    }

    pub fn get(self) -> f64 {
        self.0
    }

    pub fn milli(self) -> u32 {
        (self.0 * 1000.0) as u32
    }
}

/// How the decisions treat a build nothing has measured: one costed as
/// the typical build of the history (`cost::Source::Typical`) or a prior,
/// so that every such build looks the same size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Unknown {
    /// As any other build: crowding counts its charge, and a second run
    /// may go anywhere.
    Charge,
    /// It may be a big build. The placer takes it to use this many cores
    /// (at most its machine's) when it works out where it goes
    /// (`place::Placer::crowds`), and it is not hedged onto a machine
    /// running another such build.
    Big(Cores),
}

/// What staging a job on a machine is costed at (`place::Placer`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StagingCost {
    /// A round trip per path copied, and the bytes over the link.
    PerPath,
    /// That, and what a staging there costs before any bytes move, learned
    /// per host (`History::staging`, `place::staging_prior`).
    Learned,
}

/// Every decision constant a run reads from here.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Policy {
    /// A build is a straggler once it has run this many times its expected
    /// time on its machine...
    pub straggler_factor: Factor,
    /// ...and this much longer than expected: short jobs' estimates are
    /// rough, and a race costs a staging.
    pub straggler_min_over: Duration,
    /// Another run starts only if it would finish within this share of the
    /// time its best run is expected to still need. A straggler that ran t
    /// is expected to need about t more, a weak guess for a job just past
    /// its estimate: with a margin of 1, the bench's ordinary misestimates
    /// (up to 1.8x) started 19 second runs in one set, and every first run
    /// finished first, typically seconds later. `None`: no races, bar the
    /// idle ones below.
    pub race_margin: Option<Factor>,
    /// The same for a machine with nothing running while nothing is ready:
    /// its time is free, and the run measures how the build fares there.
    /// `None`: an idle machine races like any other.
    pub idle_race_margin: Option<Factor>,
    /// The job at the head of the critical path is hedged: a second run
    /// starts at once on the next-best machine that has room. The whole run
    /// waits on this job, and its estimate on a machine that never built it
    /// can be far off: ncurses went to luna at 57 s, 63 s and 56 s predicted
    /// and took 182, 128 and 91 s (`three1` r2, `three2` r2, `three4` r2)
    /// while saturn, which took 70-80 s, had room. luna's builds overran
    /// their estimates by 3.1x at the 90th percentile, saturn's by 2.2x.
    /// `None`: no hedges.
    pub hedge: Option<Hedge>,
    /// How much charged cpu a physical core takes before its builds slow
    /// down (`place::crowding`). Charges are average parallelism, and
    /// builds' serial phases leave room in each other's, and a core's
    /// second thread does add some.
    ///
    /// Fitted by predicting one round's build time from another's, same
    /// build and machine, over the bench traces (builds of 30 s or more:
    /// luna 1,845 pairs, Callisto 913, saturn 1,227). Crowding from
    /// physical cores was off by 1.248x, 1.188x and 1.109x on average; from
    /// 1.5 per core 1.235x, 1.178x and 1.097x, better on each machine
    /// (paired bootstrap over packages, 95%: luna 0.3-1.8%, Callisto
    /// 0.03-1.8%, saturn 0.0-2.0%). Threads (2 per core) were no better
    /// than 1.5 on luna and saturn and worse on Callisto. On builds of
    /// 120 s or more, physical cores fitted worst on both machines with
    /// such builds. The charges then were low on ssh hosts (one core for a
    /// build whose cpu was not measured), which pulls the fit towards
    /// crowding early, so 1.5 is the cautious end.
    pub full_speed_per_core: Factor,
    /// Attempts at one job before a broken connection counts as its
    /// failure: enough to ride out one lost machine and a stale connection
    /// to another.
    pub max_attempts: u32,
    /// In rank order, the first long build takes its best machine even
    /// where another long build needs it more: in mixed2 r1 and r3,
    /// rhystic-tracker (about 850 s on either machine) took luna, and
    /// cockatrice (781-870 s on luna, 1,060-1,079 s on Callisto) went to
    /// Callisto and ended the run.
    pub head_order: HeadOrder,
    /// A build nothing has measured may be the longest of the run, and its
    /// charge is a median that says nothing of that. From an empty history
    /// mixed3's warm-up put rhystic-tracker, cockatrice and pi-coding-agent
    /// on luna within 22 s, each charged a core and costed 60 s, then
    /// hedged a copy of each onto Callisto, and both machines built the two
    /// long builds for 1,450-1,720 s (1,726.5 s in all; mixed2's warm-up
    /// 1,436.6 s, Nix 1,248.6).
    ///
    /// Big at 4 cores: the long builds of the bench's histories ran at
    /// 3.5-6.7 cores (cockatrice, rhystic-tracker, caddy-cloudflare), the
    /// wide set's at up to 2.2. A size and not a share of the machine, so
    /// a 16-thread saturn takes three before it crowds and luna one; the
    /// whole machine spreads by probed speed alone, and sent full2's cold
    /// configure builds to luna's disk (115.6 s against 109.0). Replayed
    /// from an empty history, ties ordered as a fresh salt orders them,
    /// against `charge`: mixed2 -23.4%, mixed3 -14.3%, mixed-1 -7.6%,
    /// wide-today1 -2.6%, two1 -7.9%, full2 -7.7%; three5 +11.5% and set2
    /// +17.8%, where luna was slower than its probe
    /// (docs/research/simulator.md, "Builds nothing has measured"). The
    /// size alone moves mixed by about 1% and is wide's gain; the hedge
    /// limit alone is most of mixed's (-15.9%, -8.3%) and costs two1 13%.
    pub unknown: Unknown,
    /// A staging costs a connection and the round trips that find what a
    /// machine lacks and who holds it, whatever it moves: over the v2
    /// records, a median 0.20 s into Callisto and 0.76 s into luna from
    /// saturn for stagings of under a MiB, where a path's round trip
    /// costed them at 5 ms. A job of a second looked as cheap remote as at
    /// home.
    pub staging_cost: StagingCost,
}

impl Default for Policy {
    fn default() -> Policy {
        Policy {
            straggler_factor: Factor(2.0),
            straggler_min_over: Duration::from_secs(30),
            race_margin: Some(Factor(0.5)),
            idle_race_margin: Some(Factor(1.0)),
            hedge: Some(Hedge {
                share: Share(0.97),
                margin: Factor(1.5),
            }),
            full_speed_per_core: Factor(1.5),
            max_attempts: 3,
            head_order: HeadOrder::SoonestEnd,
            unknown: Unknown::Big(Cores(4.0)),
            staging_cost: StagingCost::Learned,
        }
    }
}

/// A constant of `Policy`, by the name `--set` takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Knob {
    StragglerFactor,
    StragglerMinOver,
    RaceMargin,
    IdleRaceMargin,
    HedgeShare,
    HedgeMargin,
    FullSpeedPerCore,
    MaxAttempts,
    HeadOrder,
    UnknownBuilds,
    StagingCost,
}

impl Knob {
    pub const ALL: [Knob; 11] = [
        Knob::StragglerFactor,
        Knob::StragglerMinOver,
        Knob::RaceMargin,
        Knob::IdleRaceMargin,
        Knob::HedgeShare,
        Knob::HedgeMargin,
        Knob::FullSpeedPerCore,
        Knob::MaxAttempts,
        Knob::HeadOrder,
        Knob::UnknownBuilds,
        Knob::StagingCost,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Knob::StragglerFactor => "straggler_factor",
            Knob::StragglerMinOver => "straggler_min_over",
            Knob::RaceMargin => "race_margin",
            Knob::IdleRaceMargin => "idle_race_margin",
            Knob::HedgeShare => "hedge_share",
            Knob::HedgeMargin => "hedge_margin",
            Knob::FullSpeedPerCore => "full_speed_per_core",
            Knob::MaxAttempts => "max_attempts",
            Knob::HeadOrder => "head_order",
            Knob::UnknownBuilds => "unknown_builds",
            Knob::StagingCost => "staging_cost",
        }
    }
}

impl fmt::Display for Knob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for Knob {
    type Err = String;

    fn from_str(s: &str) -> Result<Knob, String> {
        Knob::ALL
            .into_iter()
            .find(|k| k.name() == s)
            .ok_or_else(|| {
                format!(
                    "no knob {s}; there are {}",
                    Knob::ALL.map(Knob::name).join(", ")
                )
            })
    }
}

fn number(v: &str) -> Result<f64, String> {
    v.parse::<f64>().map_err(|_| format!("{v} is not a number"))
}

/// `off`, or a factor.
fn maybe(v: &str) -> Result<Option<Factor>, String> {
    match v {
        "off" => Ok(None),
        v => Factor::new(number(v)?).map(Some),
    }
}

impl Policy {
    /// Applies one `knob=value`.
    pub fn set(&mut self, setting: &str) -> Result<(), String> {
        let (k, v) = setting
            .split_once('=')
            .ok_or_else(|| format!("{setting}: a setting is knob=value"))?;
        let knob: Knob = k.trim().parse()?;
        let v = v.trim();
        let err = |e: String| format!("{knob}: {e}");
        match knob {
            Knob::StragglerFactor => {
                let f = Factor::new(number(v).map_err(err)?).map_err(err)?;
                if f.get() < 1.0 {
                    return Err(err(format!("{v} would call a build on time a straggler")));
                }
                self.straggler_factor = f;
            }
            Knob::StragglerMinOver => {
                let s = number(v).map_err(err)?;
                self.straggler_min_over = Duration::try_from_secs_f64(s)
                    .map_err(|_| err(format!("{v} is not a number of seconds")))?;
            }
            Knob::RaceMargin => self.race_margin = maybe(v).map_err(err)?,
            Knob::IdleRaceMargin => self.idle_race_margin = maybe(v).map_err(err)?,
            Knob::HedgeShare => {
                self.hedge = match v {
                    "off" => None,
                    v => Some(Hedge {
                        share: Share::new(number(v).map_err(err)?).map_err(err)?,
                        margin: self
                            .hedge
                            .map_or(Policy::default_hedge().margin, |h| h.margin),
                    }),
                }
            }
            Knob::HedgeMargin => {
                let margin = Factor::new(number(v).map_err(err)?).map_err(err)?;
                match &mut self.hedge {
                    Some(h) => h.margin = margin,
                    None => return Err(err("hedging is off (hedge_share=off)".into())),
                }
            }
            Knob::FullSpeedPerCore => {
                self.full_speed_per_core = Factor::new(number(v).map_err(err)?).map_err(err)?
            }
            Knob::MaxAttempts => {
                self.max_attempts = v
                    .parse::<u32>()
                    .ok()
                    .filter(|&n| n >= 1)
                    .ok_or_else(|| err(format!("{v} is not a count of 1 or more")))?
            }
            Knob::HeadOrder => {
                self.head_order = match v {
                    "rank" => HeadOrder::Rank,
                    "soonest_end" => HeadOrder::SoonestEnd,
                    v => return Err(err(format!("{v} is not rank or soonest_end"))),
                }
            }
            Knob::UnknownBuilds => {
                self.unknown =
                    match v {
                        "charge" => Unknown::Charge,
                        v => Unknown::Big(
                            Cores::new(number(v).map_err(|_| {
                                err(format!("{v} is not charge or a number of cores"))
                            })?)
                            .map_err(err)?,
                        ),
                    }
            }
            Knob::StagingCost => {
                self.staging_cost = match v {
                    "per_path" => StagingCost::PerPath,
                    "learned" => StagingCost::Learned,
                    v => return Err(err(format!("{v} is not per_path or learned"))),
                }
            }
        }
        Ok(())
    }

    fn default_hedge() -> Hedge {
        Policy::default().hedge.expect("hedging is on by default")
    }

    /// Today's policy with `settings` applied in order.
    pub fn with<'s>(settings: impl IntoIterator<Item = &'s str>) -> Result<Policy, String> {
        let mut p = Policy::default();
        for s in settings {
            p.set(s)?;
        }
        Ok(p)
    }

    /// One knob as `--set` takes it.
    fn setting(&self, k: Knob) -> String {
        let f = |x: Option<Factor>| x.map_or("off".to_string(), |x| x.get().to_string());
        let v = match k {
            Knob::StragglerFactor => self.straggler_factor.get().to_string(),
            Knob::StragglerMinOver => self.straggler_min_over.as_secs_f64().to_string(),
            Knob::RaceMargin => f(self.race_margin),
            Knob::IdleRaceMargin => f(self.idle_race_margin),
            Knob::HedgeShare => self
                .hedge
                .map_or("off".to_string(), |h| h.share.get().to_string()),
            // with hedging off there is no margin to set
            Knob::HedgeMargin => match self.hedge {
                Some(h) => h.margin.get().to_string(),
                None => return String::new(),
            },
            Knob::FullSpeedPerCore => self.full_speed_per_core.get().to_string(),
            Knob::MaxAttempts => self.max_attempts.to_string(),
            Knob::HeadOrder => match self.head_order {
                HeadOrder::Rank => "rank".into(),
                HeadOrder::SoonestEnd => "soonest_end".into(),
            },
            Knob::UnknownBuilds => match self.unknown {
                Unknown::Charge => "charge".into(),
                Unknown::Big(c) => c.get().to_string(),
            },
            Knob::StagingCost => match self.staging_cost {
                StagingCost::PerPath => "per_path".into(),
                StagingCost::Learned => "learned".into(),
            },
        };
        format!("{k}={v}")
    }

    /// Every knob as `--set` takes it, so a record says what ran even
    /// after the defaults move; `Policy::with` of them gives this policy
    /// back.
    pub fn settings(&self) -> Vec<String> {
        Knob::ALL
            .into_iter()
            .map(|k| self.setting(k))
            .filter(|s| !s.is_empty())
            .collect()
    }

    /// What a record that lists every knob of its day (`settings`) ran:
    /// those, on the earlier behaviour of every knob added since.
    pub fn of_settings_record<'s>(
        settings: impl IntoIterator<Item = &'s str>,
    ) -> Result<Policy, String> {
        let mut p = Policy {
            unknown: Unknown::Charge,
            staging_cost: StagingCost::PerPath,
            ..Policy::default()
        };
        for s in settings {
            p.set(s)?;
        }
        Ok(p)
    }

    /// What a record that lists only what differed from the default (its
    /// `policy`, and no `settings`) ran: those differences on the
    /// defaults of its day, which had no knobs added since.
    pub fn of_difference_record(policy: &str) -> Result<Policy, String> {
        let mut p = Policy {
            head_order: HeadOrder::Rank,
            unknown: Unknown::Charge,
            staging_cost: StagingCost::PerPath,
            ..Policy::default()
        };
        if policy != "today's" {
            for s in policy.split(' ') {
                p.set(s)?;
            }
        }
        Ok(p)
    }

    /// What differs from the default, as `--set` would write it.
    pub fn describe(&self) -> String {
        let d = Policy::default();
        let f = |x: Option<Factor>| x.map_or("off".to_string(), |x| x.get().to_string());
        let mut out = Vec::new();
        if self.straggler_factor != d.straggler_factor {
            out.push(format!("straggler_factor={}", self.straggler_factor.get()));
        }
        if self.straggler_min_over != d.straggler_min_over {
            out.push(format!(
                "straggler_min_over={}",
                self.straggler_min_over.as_secs_f64()
            ));
        }
        if self.race_margin != d.race_margin {
            out.push(format!("race_margin={}", f(self.race_margin)));
        }
        if self.idle_race_margin != d.idle_race_margin {
            out.push(format!("idle_race_margin={}", f(self.idle_race_margin)));
        }
        if self.hedge.map(|h| h.share) != d.hedge.map(|h| h.share) {
            out.push(format!(
                "hedge_share={}",
                self.hedge
                    .map_or("off".to_string(), |h| h.share.get().to_string())
            ));
        }
        if let Some(h) = self.hedge
            && h.margin != Policy::default_hedge().margin
        {
            out.push(format!("hedge_margin={}", h.margin.get()));
        }
        if self.full_speed_per_core != d.full_speed_per_core {
            out.push(format!(
                "full_speed_per_core={}",
                self.full_speed_per_core.get()
            ));
        }
        if self.max_attempts != d.max_attempts {
            out.push(format!("max_attempts={}", self.max_attempts));
        }
        if self.head_order != d.head_order {
            out.push(self.setting(Knob::HeadOrder));
        }
        if self.unknown != d.unknown {
            out.push(self.setting(Knob::UnknownBuilds));
        }
        if self.staging_cost != d.staging_cost {
            out.push(self.setting(Knob::StagingCost));
        }
        if out.is_empty() {
            "today's".into()
        } else {
            out.join(" ")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_knob_is_an_error() {
        let e = Policy::with(["hedge_shares=0.5"]).unwrap_err();
        assert!(e.contains("no knob hedge_shares"), "{e}");
        assert!(Policy::with(["hedge_share"]).is_err());
    }

    #[test]
    fn values_out_of_range_are_errors() {
        assert!(Policy::with(["hedge_share=1.2"]).is_err());
        assert!(Policy::with(["hedge_share=0"]).is_err());
        assert!(Policy::with(["race_margin=-1"]).is_err());
        assert!(Policy::with(["straggler_factor=0.5"]).is_err());
        assert!(Policy::with(["max_attempts=0"]).is_err());
        assert!(Policy::with(["full_speed_per_core=nan"]).is_err());
        assert!(Policy::with(["unknown_builds=0"]).is_err());
        assert!(Policy::with(["unknown_builds=machine"]).is_err());
    }

    #[test]
    fn settings_apply_in_order() {
        let p = Policy::with(["hedge_share=off", "race_margin=off"]).unwrap();
        assert_eq!((p.hedge, p.race_margin), (None, None));
        assert!(Policy::with(["hedge_share=off", "hedge_margin=2"]).is_err());
        let p = Policy::with(["hedge_share=off", "hedge_share=0.9"]).unwrap();
        assert_eq!(p.hedge.unwrap().margin, Factor(1.5));
        assert_eq!(p.describe(), "hedge_share=0.9");
        assert_eq!(Policy::default().describe(), "today's");
    }

    #[test]
    fn every_setting_reads_back_as_the_same_policy() {
        for p in [
            Policy::default(),
            Policy::with([
                "hedge_share=off",
                "head_order=rank",
                "full_speed_per_core=1",
                "unknown_builds=charge",
            ])
            .unwrap(),
            Policy::with(["unknown_builds=2.5"]).unwrap(),
            Policy::with(["hedge_margin=2", "straggler_min_over=12.5"]).unwrap(),
        ] {
            let s = p.settings();
            assert_eq!(
                Policy::with(s.iter().map(String::as_str)).unwrap(),
                p,
                "{s:?}"
            );
        }
    }

    #[test]
    fn a_record_of_differences_ran_without_the_knobs_added_since() {
        let p = Policy::of_difference_record("today's").unwrap();
        assert_eq!(p.head_order, HeadOrder::Rank);
        let p = Policy::of_difference_record("full_speed_per_core=1 hedge_share=off").unwrap();
        assert_eq!((p.head_order, p.hedge), (HeadOrder::Rank, None));
        assert_eq!(p.unknown, Unknown::Charge);
    }

    #[test]
    fn a_record_of_settings_ran_without_the_knobs_added_since() {
        // mixed3's records list every knob up to head_order
        let mixed3 = Policy::default()
            .settings()
            .into_iter()
            .filter(|s| !s.starts_with("unknown_builds="))
            .collect::<Vec<_>>();
        let p = Policy::of_settings_record(mixed3.iter().map(String::as_str)).unwrap();
        assert_eq!(p.unknown, Unknown::Charge);
        let s = Policy::default().settings();
        assert_eq!(
            Policy::of_settings_record(s.iter().map(String::as_str)).unwrap(),
            Policy::default()
        );
    }
}
