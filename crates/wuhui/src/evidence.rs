//! Evidence in the mover's coordinates. Only proved inequalities constrain perfect play.
//! A missing observation imposes no restriction. An estimate is never a proof.

use crate::{Move, Score};
use serde::{Deserialize, Serialize};

pub const MAX_SCORE: Score = 6400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Certainty {
    Heuristic,
    Exact,
    Lower,
    Upper,
}

impl Certainty {
    pub const fn point(proved: bool) -> Self {
        if proved { Self::Exact } else { Self::Heuristic }
    }

    /// Winner takes empties. A decisive terminal is 64 minus twice the
    /// loser's discs (up to sign). Draws and all minimax values lie on the
    /// same two-disc lattice. A prediction need not.
    pub fn accepts(self, score: Option<Score>) -> bool {
        match score {
            None => self == Self::Heuristic,
            Some(s) => {
                (-MAX_SCORE..=MAX_SCORE).contains(&s) && (self != Self::Exact || s % 200 == 0)
            }
        }
    }

    pub const fn is_point(self) -> bool {
        matches!(self, Self::Exact | Self::Heuristic)
    }

    pub const fn interval(self, score: Score) -> Interval {
        match self {
            Self::Heuristic => Interval::UNKNOWN,
            Self::Exact => Interval {
                lower: score,
                upper: score,
            },
            Self::Lower => Interval {
                lower: -(-score).div_euclid(200) * 200,
                upper: MAX_SCORE,
            },
            Self::Upper => Interval {
                lower: -MAX_SCORE,
                upper: score.div_euclid(200) * 200,
            },
        }
    }
}

/// Closed range in centi-discs. Endpoints coincide exactly when a value is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Interval {
    pub lower: Score,
    pub upper: Score,
}

impl Interval {
    pub const UNKNOWN: Self = Self {
        lower: -MAX_SCORE,
        upper: MAX_SCORE,
    };
    pub const ZERO: Self = Self { lower: 0, upper: 0 };

    pub(crate) fn maximum(mut values: impl Iterator<Item = Self>) -> Self {
        let first = values.next().expect("a maximum needs at least one choice");
        values.fold(first, |a, b| Self {
            lower: a.lower.max(b.lower),
            upper: a.upper.max(b.upper),
        })
    }

    pub const fn exact(self) -> bool {
        self.lower == self.upper
    }

    pub const fn opposite(self) -> Self {
        Self {
            lower: -self.upper,
            upper: -self.lower,
        }
    }

    pub(crate) fn intersect(&mut self, other: Self) {
        self.lower = self.lower.max(other.lower);
        self.upper = self.upper.min(other.upper);
        assert!(self.lower <= self.upper, "inconsistent proofs");
    }

    /// Loss for this move compared with the other legal actions, from the same side.
    /// Include unexamined alternatives as UNKNOWN. No alternative means no regret.
    pub fn regret(self, others: impl IntoIterator<Item = Self>) -> Self {
        others.into_iter().fold(Self::ZERO, |loss, other| Self {
            lower: loss.lower.max(other.lower - self.upper),
            upper: loss.upper.max(other.upper - self.lower),
        })
    }
}

/// One action has a range of proved values and, independently, an optional
/// point prediction. A cutoff alone cannot supply that prediction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveEval {
    pub action: Move,
    pub score: Option<Score>,
    /// Nominal placement horizon of this prediction. A bound or a proof has
    /// no prediction horizon, even if it was found during a shallow search.
    pub depth: Option<u8>,
    pub interval: Interval,
}

impl MoveEval {
    pub(crate) fn observed(
        action: Move,
        estimate: Option<(Score, u8)>,
        interval: Interval,
    ) -> Option<Self> {
        let (score, depth) = if interval.exact() {
            (Some(interval.lower), None)
        } else if let Some((v, d)) = estimate
            && (interval.lower..=interval.upper).contains(&v)
        {
            (Some(v), Some(d))
        } else {
            (None, None)
        };
        (score.is_some() || interval != Interval::UNKNOWN).then_some(Self {
            action,
            score,
            depth,
            interval,
        })
    }

    /// Validate an observation from a different engine without upgrading it.
    pub fn valid(&self) -> bool {
        let Interval { lower, upper } = self.interval;
        lower <= upper
            && lower >= -MAX_SCORE
            && upper <= MAX_SCORE
            && lower % 200 == 0
            && upper % 200 == 0
            && self.depth.is_none_or(|d| d <= 64)
            && Self::observed(self.action, self.score.zip(self.depth), self.interval) == Some(*self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bound_keeps_exactly_the_attainable_values() {
        for s in -MAX_SCORE..=MAX_SCORE {
            let hi = Certainty::Upper.interval(s);
            assert!(hi.upper <= s && hi.upper + 200 > s && hi.upper % 200 == 0);
            assert_eq!(hi.opposite(), Certainty::Lower.interval(-s));
            assert_eq!(Certainty::Exact.accepts(Some(s)), hi.upper == s);
            assert!(Certainty::Heuristic.accepts(Some(s)));
        }
        assert!(!Certainty::Exact.accepts(None));
        assert!(!Certainty::Exact.accepts(Some(6600)));
    }

    #[test]
    fn deciding_is_cheaper_than_scoring_the_alternative() {
        let win = Certainty::Exact.interval(400);
        let no_better = Certainty::Upper.interval(400);
        assert_eq!(win.regret([no_better]), Interval::ZERO);
        assert_eq!(
            no_better.regret([win]),
            Interval {
                lower: 0,
                upper: 6800
            }
        );
        assert_eq!(Certainty::Upper.interval(-600).regret([win]).lower, 1000);
        assert_eq!(
            Certainty::Exact.interval(-600).regret([win]),
            Interval {
                lower: 1000,
                upper: 1000
            }
        );
        assert_eq!(no_better.opposite(), Certainty::Lower.interval(-400));
        assert_eq!(Interval::UNKNOWN.regret([]), Interval::ZERO);
        assert_eq!(
            Certainty::Heuristic
                .interval(-600)
                .regret([Interval::UNKNOWN])
                .upper,
            12800
        );
    }
}
