//! Pipelined derivations: a build that publishes some of its outputs while
//! it still runs, so a dependent that reads only those can start early
//! (docs/research/pipelined-derivations.md, "The contract").
//!
//! Nothing about a derivation says up front that it will: a builder submits
//! outputs over upstream's `builder-rpc-v0` socket, and the daemon tells
//! the client as each is valid. So every input-addressed build is taken to
//! be one that may, and what it does is learned from those messages and
//! from history.
//!
//! The scheduler works on sets of one build's outputs. An `OutputSet` is
//! made only from that build's `Declared`, so a set never holds an output
//! the derivation does not declare.

use std::collections::BTreeSet;

use crate::store::path::OutputName;

/// The outputs an input-addressed build declares, any of which it may
/// publish before it ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declared(Vec<OutputName>);

/// Most outputs a build can have and still publish early here: an
/// `OutputSet` is a word of bits. One with more (nothing in nixpkgs comes
/// close) has every output at its end, as on a stock daemon.
pub const MAX_OUTPUTS: usize = 64;

impl Declared {
    /// `None` for none, or more than `MAX_OUTPUTS`.
    pub fn new(outputs: &BTreeSet<OutputName>) -> Option<Declared> {
        (!outputs.is_empty() && outputs.len() <= MAX_OUTPUTS)
            .then(|| Declared(outputs.iter().cloned().collect()))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The one output `name`, if this build declares it.
    pub fn one(&self, name: &OutputName) -> Option<OutputSet> {
        let i = self.0.iter().position(|o| o == name)?;
        Some(OutputSet(1 << i))
    }

    /// `names`, if this build declares every one and there is one.
    pub fn of<'a>(&self, names: impl IntoIterator<Item = &'a OutputName>) -> Option<OutputSet> {
        let mut s = OutputSet::NONE;
        for n in names {
            s = s.with(self.one(n)?);
        }
        (!s.is_empty()).then_some(s)
    }

    pub fn all(&self) -> OutputSet {
        OutputSet(u64::MAX >> (64 - self.0.len()))
    }

    /// The outputs in `s`, by name.
    pub fn names(&self, s: OutputSet) -> impl Iterator<Item = &OutputName> {
        self.each()
            .filter(move |(_, o)| s.covers(*o))
            .map(|(n, _)| n)
    }

    /// Each output with its one-output set, by name.
    pub fn each(&self) -> impl Iterator<Item = (&OutputName, OutputSet)> {
        self.0
            .iter()
            .enumerate()
            .map(|(i, o)| (o, OutputSet(1 << i)))
    }
}

/// Some outputs of one build, as bits in its `Declared`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OutputSet(u64);

impl OutputSet {
    pub const NONE: OutputSet = OutputSet(0);

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn with(self, o: OutputSet) -> OutputSet {
        OutputSet(self.0 | o.0)
    }

    /// Every output of `o` is in this set.
    pub fn covers(self, o: OutputSet) -> bool {
        o.0 & !self.0 == 0
    }

    pub fn len(self) -> u32 {
        self.0.count_ones()
    }
}

/// What a job reads of one of its dependencies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Reads {
    /// Everything it makes, which is there only once it has finished: a
    /// substitute, a prefetch, a fetch.
    Whole,
    /// These outputs of a build, which may be there before it finishes.
    /// Never empty.
    Outputs(OutputSet),
}

impl Reads {
    /// What a consumer that names `outs` of a dependency reads of it, when
    /// the dependency declares `declared` (`None`: it publishes nothing
    /// early).
    pub fn of<'a>(
        declared: Option<&Declared>,
        outs: impl IntoIterator<Item = &'a OutputName>,
    ) -> Reads {
        match declared.and_then(|s| s.of(outs)) {
            Some(set) => Reads::Outputs(set),
            None => Reads::Whole,
        }
    }

    /// Whether a dependency that has published `published` and not
    /// finished has what this reads.
    pub fn met_by(self, published: OutputSet) -> bool {
        match self {
            Reads::Whole => false,
            Reads::Outputs(s) => published.covers(s),
        }
    }

    /// Both, as one edge: a consumer reached through two inputs.
    pub fn and(self, o: Reads) -> Reads {
        match (self, o) {
            (Reads::Outputs(a), Reads::Outputs(b)) => Reads::Outputs(a.with(b)),
            _ => Reads::Whole,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(xs: &[&str]) -> BTreeSet<OutputName> {
        xs.iter().map(|x| OutputName::new(x).unwrap()).collect()
    }

    #[test]
    fn a_set_holds_only_declared_outputs() {
        let d = Declared::new(&names(&["out", "meta"])).unwrap();
        let all: Vec<&str> = d.names(d.all()).map(OutputName::as_str).collect();
        assert_eq!(all, ["meta", "out"]);
        assert!(d.one(&OutputName::new("ghost").unwrap()).is_none());
        assert!(d.of(&names(&["meta", "ghost"])).is_none());
        assert!(d.of(&names(&[])).is_none(), "an empty read is no read");
        assert!(Declared::new(&names(&[])).is_none());
    }

    #[test]
    fn too_many_outputs_publish_nothing_early() {
        let many: BTreeSet<OutputName> = (0..65)
            .map(|i| OutputName::new(&format!("o{i}")).unwrap())
            .collect();
        assert!(Declared::new(&many).is_none());
        let d = Declared::new(&many.iter().take(64).cloned().collect()).unwrap();
        assert_eq!(d.all().len(), 64);
    }

    #[test]
    fn a_read_is_met_only_by_what_it_names() {
        let d = Declared::new(&names(&["meta", "out"])).unwrap();
        let meta = d.one(&OutputName::new("meta").unwrap()).unwrap();
        let out = d.one(&OutputName::new("out").unwrap()).unwrap();
        assert!(Reads::Outputs(meta).met_by(meta));
        assert!(!Reads::Outputs(meta.with(out)).met_by(meta));
        assert!(Reads::Outputs(meta.with(out)).met_by(d.all()));
        assert!(
            !Reads::Whole.met_by(d.all()),
            "a whole read waits for the end"
        );
        assert_eq!(Reads::of(Some(&d), &names(&["meta"])), Reads::Outputs(meta));
        assert_eq!(Reads::of(None, &names(&["meta"])), Reads::Whole);
        assert_eq!(Reads::Outputs(meta).and(Reads::Whole), Reads::Whole);
        assert_eq!(
            Reads::Outputs(meta).and(Reads::Outputs(out)),
            Reads::Outputs(d.all())
        );
    }
}
