//! Per-move regret: the value each played move gave away against the best move, under a budget.
//!
//! Estimates guide play. Only proven bounds, symmetries and the game rules
//! can settle the sign of a swing, or prove the loss independently of the score.

use crate::board::{Move, OthelloState, Side, final_score_centi};
use crate::engine::Engine;
use crate::game::GameRecord;
use crate::search::SearchBudget;
use crate::{Certainty, Interval, Limit, Score};

/// The score of a move belongs to that move, even if a later observation
/// tightens its range. Keep the original estimates separate from the proofs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Alternative {
    mv: Move,
    score: Score,
    range: Interval,
}

/// A single feasible reading of a decision, in the mover's coordinates.
/// A loss can be established without identifying a move that attains the optimum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Assessment {
    pub best: Option<Move>,
    pub best_proved: bool,
    pub value: Score,
    pub played_value: Score,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoveAudit {
    /// Index of the ply in the record.
    pub ply: usize,
    pub side: Side,
    pub empties: u32,
    pub played: Move,
    played_estimate: Score,
    alternative: Option<Alternative>,
    /// A solved continuation also answers the next decision after forced play.
    next_best: Option<Move>,
    /// Proved ranges, in centi-discs. A loss may be known even when
    /// neither absolute value is.
    pub before: Interval,
    pub after: Interval,
    pub loss: Interval,
    pub decision_nodes: u64,
    pub continuation_nodes: u64,
}

impl MoveAudit {
    /// First update each action with the available evidence, then take
    /// the maximum. Counting the played action twice would let it beat itself.
    pub fn assess(&self) -> Assessment {
        let played = self
            .played_estimate
            .clamp(self.after.lower, self.after.upper);
        let rival = self
            .alternative
            .filter(|a| a.range.upper >= self.before.lower);
        let value = rival
            .map_or(played, |a| played.max(a.score))
            .clamp(self.before.lower, self.before.upper);
        let played_value = if rival.is_none() { value } else { played }.clamp(
            self.after.lower.max(value - self.loss.upper),
            self.after.upper.min(value - self.loss.lower),
        );
        let (best, best_proved) = if self.loss.upper == 0 {
            (Some(self.played), true)
        } else if let Some(a) = rival
            && a.range.lower >= self.before.upper
        {
            (Some(a.mv), true)
        } else if value == played_value {
            (Some(self.played), false)
        } else {
            (
                rival.filter(|a| a.range.upper >= value).map(|a| a.mv),
                false,
            )
        };
        Assessment {
            best,
            best_proved,
            value,
            played_value,
        }
    }

    pub fn regret(&self) -> Score {
        let a = self.assess();
        a.value - a.played_value
    }
}

/// A game's choices and their joint bounds. A ply from another game may
/// have the same number. It cannot extend this line of evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Audit {
    rows: Vec<MoveAudit>,
    losses: [LossSummary; 2],
}

impl Default for Audit {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            losses: [Side::Black, Side::White].map(LossSummary::empty),
        }
    }
}

impl Audit {
    pub fn rows(&self) -> &[MoveAudit] {
        &self.rows
    }

    pub fn losses(&self) -> &[LossSummary; 2] {
        &self.losses
    }

    /// A review can visit choices in any order.
    pub fn include(&mut self, game: &GameRecord, row: MoveAudit) {
        self.rows.push(row);
        self.losses = reconcile(game, &mut self.rows);
    }

    pub fn totals(games: &[Self]) -> [LossSummary; 2] {
        let mut sum = Self::default().losses;
        for game in games {
            for (a, b) in sum.iter_mut().zip(&game.losses) {
                a.checked += b.checked;
                a.proved += b.proved;
                a.mistakes += b.mistakes;
                a.cents += b.cents;
                a.proved_cents += b.proved_cents;
                a.lower += b.lower;
                a.upper += b.upper;
            }
        }
        sum
    }
}

/// Audit every move of `game` that had a choice (passes and forced moves cannot lose value).
pub fn audit(engine: &mut Engine, game: &GameRecord, budget: SearchBudget) -> Audit {
    let mut rows = Vec::new();
    for (i, p) in game.decisions().rev() {
        let row = audit_move(engine, i, &p, game.plies[i].mv, budget, rows.last());
        rows.push(row);
    }
    rows.reverse();
    let losses = reconcile(game, &mut rows);
    Audit { rows, losses }
}

/// Audit one decision. Only the next actual choice in the same game can
/// supply a proof of the position reached by the played move.
pub fn audit_ply(
    engine: &mut Engine,
    game: &GameRecord,
    ply: usize,
    budget: SearchBudget,
    known: &[MoveAudit],
) -> Option<MoveAudit> {
    let mut choices = game.decisions();
    let (_, pos) = choices.find(|(i, _)| *i == ply)?;
    let next = choices
        .next()
        .and_then(|(i, _)| known.iter().find(|r| r.ply == i));
    Some(audit_move(
        engine,
        ply,
        &pos,
        game.plies[ply].mv,
        budget,
        next,
    ))
}

/// Compare the move that was played with the alternatives *at this position*.
/// Symmetries fixing the position make equivalent moves indistinguishable even
/// when the horizon, clock or ordering would assign different estimates to them.
fn audit_move(
    engine: &mut Engine,
    ply: usize,
    pos: &OthelloState,
    played: Move,
    mut budget: SearchBudget,
    next: Option<&MoveAudit>,
) -> MoveAudit {
    // Reviewing a move must give the same evidence in file order, in reverse,
    // or after jumping to it. Only its own counterfactual shares this search.
    engine.clear();
    // A ply gets one budget, shared between the decision and its counterfactual.
    budget.analyze_all_moves = false;
    let mut primary = budget;
    primary.limit = budget.limit.allocate(|t| t.div_ceil(2), |n| n.div_ceil(2));
    let root = engine.think(pos, primary);
    let equivalent = pos.equivalent_moves(played);
    let chose_best = equivalent & (1 << root.best_action.0) != 0;
    let root_interval = root.interval;
    let observation = |m: Move| {
        let orbit = pos.equivalent_moves(m);
        let mut known = Interval::UNKNOWN;
        for ev in &root.move_evals {
            if orbit & (1 << ev.action.0) != 0 {
                known.intersect(ev.interval);
            }
        }
        if root_interval.exact() && orbit & (1 << root.best_action.0) != 0 {
            known.intersect(root_interval);
        }
        known.upper = known.upper.min(root_interval.upper);
        known
    };
    let mut after = observation(played);
    // Across passes and forced replies, the value changes only with perspective.
    // Reuse settled evidence. A fresh estimate must never replace a proof.
    if let Some(n) = next.filter(|r| r.before.exact() && r.loss.exact() && r.assess().best_proved) {
        after.intersect(if n.side == pos.turn {
            n.before
        } else {
            n.before.opposite()
        });
    }
    // When the evidence displaced the proposed action, the replacement
    // can already be preferable without having a point estimate of its own.
    let mut continuation = Continuation {
        score: root.score,
        interval: Interval::UNKNOWN,
        nodes: 0,
        next_best: None,
    };
    if !after.exact() && (!chose_best || root.displaced.is_some()) {
        // Count placements, not passes. The fixed-depth comparisons end on
        // the same horizon. A solved suffix or a terminal needs no extra search.
        budget.limit = budget.limit.allocate(
            |t| t.saturating_sub(root.elapsed_ms.ceil() as u64),
            |n| n.saturating_sub(root.nodes),
        );
        continuation = value_after(engine, pos, played, budget);
        after.intersect(continuation.interval);
    }

    // Only alternatives outside the played move's orbit can cause regret.
    // A proved root value is also an upper bound for every alternative.
    let mut before = after;
    let others = pos.legal_mask() & !equivalent;
    let loss = after.regret((0..64).filter(|i| (others >> i) & 1 != 0).map(|i| {
        let q = observation(Move(i));
        before.lower = before.lower.max(q.lower);
        before.upper = before.upper.max(q.upper);
        q
    }));
    let alternative = (!chose_best).then(|| {
        let range = observation(root.best_action);
        Alternative {
            mv: root.best_action,
            score: root.score.clamp(range.lower, range.upper),
            range,
        }
    });
    MoveAudit {
        ply,
        side: pos.turn,
        empties: pos.empty_count(),
        played,
        played_estimate: continuation.score,
        alternative,
        next_best: continuation.next_best,
        before,
        after,
        loss,
        decision_nodes: root.nodes,
        continuation_nodes: continuation.nodes,
    }
}

struct Continuation {
    score: Score,
    interval: Interval,
    nodes: u64,
    next_best: Option<Move>,
}

fn value_after(
    engine: &mut Engine,
    pos: &OthelloState,
    mv: Move,
    mut budget: SearchBudget,
) -> Continuation {
    let mut next = pos.apply_move(mv);
    loop {
        if let Limit::Depth { placements, .. } = &mut budget.limit {
            *placements = placements.saturating_sub(1);
        }
        if next.legal_mask() == 0 && !next.is_terminal() {
            next = next.apply_move(Move::PASS);
        }
        let sign = if next.turn == pos.turn { 1 } else { -1 };
        let legal = next.legal_mask();
        if legal == 0 {
            let (me, opp) = next.me_opp();
            let score = sign * final_score_centi(me, opp);
            return Continuation {
                score,
                interval: Certainty::Exact.interval(score),
                nodes: 0,
                next_best: None,
            };
        } else if budget.limit.exhausted() || engine.stopped() {
            return Continuation {
                score: sign * engine.evaluate(&next).1,
                interval: Interval::UNKNOWN,
                nodes: 0,
                next_best: None,
            };
        } else if legal.is_power_of_two() {
            // A timed player is allowed to skip thinking on an only move.
            // An audit still needs its value.
            next = next.apply_move(Move(legal.trailing_zeros() as u8));
        } else {
            let r = engine.think(&next, budget);
            return Continuation {
                score: sign * r.score,
                interval: if sign == 1 {
                    r.interval
                } else {
                    r.interval.opposite()
                },
                nodes: r.nodes,
                next_best: r.interval.exact().then_some(r.best_action),
            };
        }
    }
}

/// A signed drop in Black's value. An unreviewed move still constrains
/// both neighbours but its cost belongs to neither reviewed total.
struct Step {
    drop: Interval,
    charged: Option<Side>,
    witness: Option<Move>,
}

fn orient(x: Interval, side: Side) -> Interval {
    if side == Side::Black { x } else { x.opposite() }
}

/// Extremize the loss on the charged edges of one colour, in its own
/// coordinates. Every feasible x has a feasible interval of successors y.
/// The cost to go is nondecreasing and 1-Lipschitz in x, by induction from
/// zero. To minimize, take the largest y when paying x-y and the smallest
/// y on a free step. Maximizing reverses both choices. The endpoint maps
/// preserve the induction and the two-disc lattice.
fn path_loss(values: &[Interval], steps: &[Step], side: Side, maximize: bool) -> i64 {
    let start = orient(values[0], side);
    let mut x = if maximize { start.upper } else { start.lower };
    let mut total = 0;
    for (step, &next) in steps.iter().zip(&values[1..]) {
        let next = orient(next, side);
        let d = orient(step.drop, side);
        let pay = step.charged == Some(side);
        let y = if pay == maximize {
            next.lower.max(x - d.upper)
        } else {
            next.upper.min(x - d.lower)
        };
        if pay {
            total += i64::from(x - y);
        }
        x = y;
    }
    total
}

/// A recorded line is a chain of constraints. In Black's coordinates
/// V[i] - V[i+1] = +loss[i] for Black and -loss[i] for White. The terminal
/// and forced plies are free evidence. Two passes suffice on a path, even
/// across passes by the same colour. No estimate enters these intersections.
fn reconcile(game: &GameRecord, rows: &mut [MoveAudit]) -> [LossSummary; 2] {
    use crate::evidence::MAX_SCORE;
    let pos = game.positions();
    let mut values = vec![Interval::UNKNOWN; pos.len()];
    if let Some(d) = game.black_discs() {
        values[game.plies.len()] = Certainty::Exact.interval(d * 100);
    }
    let mut steps: Vec<_> = game
        .plies
        .iter()
        .zip(&pos)
        .map(|(p, s)| Step {
            drop: if s.legal_mask() & !s.equivalent_moves(p.mv) == 0 {
                Interval::ZERO
            } else {
                orient(
                    Interval {
                        lower: 0,
                        upper: 2 * MAX_SCORE,
                    },
                    s.turn,
                )
            },
            charged: None,
            witness: None,
        })
        .collect();
    for row in rows.iter() {
        let i = row.ply;
        values[i].intersect(orient(row.before, row.side));
        values[i + 1].intersect(orient(row.after, row.side));
        steps[i].drop.intersect(orient(row.loss, row.side));
        steps[i].charged = Some(row.side);
        // A solved continuation passes over forced plies. Its witness belongs
        // to the first position where a choice was actually made.
        if let Some(mv) = row.next_best
            && let Some(j) =
                (i + 1..game.plies.len()).find(|&j| pos[j].legal_mask().count_ones() > 1)
        {
            if pos[j].equivalent_moves(mv) & (1 << game.plies[j].mv.0) != 0 {
                steps[j].drop.intersect(Interval::ZERO);
            } else {
                steps[j].witness = Some(mv);
            }
        }
    }
    for (i, step) in steps.iter().enumerate() {
        let v = values[i];
        values[i + 1].intersect(Interval {
            lower: v.lower - step.drop.upper,
            upper: v.upper - step.drop.lower,
        });
    }
    for (i, step) in steps.iter().enumerate().rev() {
        let v = values[i + 1];
        values[i].intersect(Interval {
            lower: v.lower + step.drop.lower,
            upper: v.upper + step.drop.upper,
        });
    }
    let mut totals = [Side::Black, Side::White].map(LossSummary::empty);
    for row in rows {
        let i = row.ply;
        row.before = orient(values[i], row.side);
        row.after = orient(values[i + 1], row.side);
        if let Some(mv) = steps[i].witness
            && !row.assess().best_proved
        {
            row.alternative = Some(Alternative {
                mv,
                score: row.before.lower,
                range: row.before,
            });
        }
        row.loss.intersect(Interval {
            lower: row.before.lower - row.after.upper,
            upper: row.before.upper - row.after.lower,
        });
        let t = &mut totals[row.side as usize];
        let cents = i64::from(row.regret());
        t.checked += 1;
        t.mistakes += u32::from(cents > 0);
        t.cents += cents;
        if row.loss.exact() {
            t.proved += 1;
            t.proved_cents += cents;
        }
    }
    for t in &mut totals {
        t.lower = path_loss(&values, &steps, t.side, false);
        t.upper = path_loss(&values, &steps, t.side, true);
        // Estimates from different searches need not share a feasible line.
        // Project the total without inventing a location for the difference.
        t.cents = t.cents.clamp(t.lower, t.upper);
    }
    totals
}

/// The last winning decision of the losing side. Every later decision of
/// that side has to be ruled out, even when the earlier game is unknown.
pub fn last_chance(game: &GameRecord, rows: &[MoveAudit]) -> Option<usize> {
    let side = match game.black_discs()?.signum() {
        -1 => Side::Black,
        1 => Side::White,
        _ => return None,
    };
    for (i, pos) in game.decisions().rev() {
        if pos.turn != side {
            continue;
        }
        let a = rows.iter().find(|r| r.ply == i)?;
        if a.before.upper <= 0 {
            continue;
        }
        return (a.before.lower > 0 && a.after.upper <= 0).then_some(i);
    }
    None
}

/// Totals cover only reviewed choices. Bounds keep the same position value
/// on both sides of a ply. A total can be known while its allocation is not.
/// The count of individual estimated mistakes is separate from that proof.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct LossSummary {
    pub side: Side,
    pub checked: u32,
    pub proved: u32,
    pub mistakes: u32,
    pub cents: i64,
    pub proved_cents: i64,
    pub lower: i64,
    pub upper: i64,
}

impl LossSummary {
    fn empty(side: Side) -> Self {
        Self {
            side,
            checked: 0,
            proved: 0,
            mistakes: 0,
            cents: 0,
            proved_cents: 0,
            lower: 0,
            upper: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::Ply;

    #[test]
    fn revisiting_a_decision_never_borrows_from_a_deeper_audit() {
        let mut e = Engine::new(1, 1);
        let g = GameRecord::from_moves(OthelloState::INITIAL, &[Move(19), Move(18)]).unwrap();
        let probe = |e: &mut Engine| audit_ply(e, &g, 1, SearchBudget::nodes(32), &[]).unwrap();
        let first = probe(&mut e);
        audit_ply(&mut e, &g, 1, SearchBudget::depth(8), &[]).unwrap();
        assert_eq!(first, probe(&mut e));
    }

    #[test]
    fn an_exact_claim_in_the_record_cannot_answer_the_audit() {
        // A real self-play record reported -32 here. G6 is optimal but loses 40.
        let start = OthelloState::from_edax_string(
            "-OOOOOO-O-OOOO--OOXXOXXOOXOOOOOOOOXXXOOOOOOXOO--O-OOOO---OOOOOO- X",
        )
        .unwrap();
        let mv = Move::parse("g6").unwrap();
        let mut game = GameRecord::new(start);
        assert!(game.push(Ply {
            mv,
            value: Some(-3200),
            best: Some(mv),
            exact: true,
            time_ms: None,
        }));
        let mut engine = Engine::new(4, 1);
        let partial = audit(&mut engine, &game, SearchBudget::nodes(1)).rows[0];
        assert!(!partial.before.exact());
        let solved = audit(&mut engine, &game, SearchBudget::depth(12)).rows[0];
        assert_eq!(solved.before, Certainty::Exact.interval(-4000));
        assert_eq!(solved.after, solved.before);
        assert_eq!(solved.loss, Interval::ZERO);
        assert_eq!(game.plies[0].value, Some(-3200));
    }

    #[test]
    fn symmetry_proves_zero_regret_without_solving_the_opening() {
        let mut e = Engine::new(1, 1);
        for mv in [19, 26, 37, 44].map(Move) {
            let g = GameRecord::from_moves(OthelloState::INITIAL, &[mv]).unwrap();
            let a = audit_ply(&mut e, &g, 0, SearchBudget::depth(2), &[]).unwrap();
            assert_eq!(a.loss, Interval::ZERO);
            assert!(!a.before.exact());
            assert_eq!(a.regret(), 0);
            assert_eq!(a.assess().best, Some(mv));
        }
    }

    #[test]
    fn a_loss_can_be_forced_across_two_choices_without_being_localized() {
        // G8 certifies that White can win at least 24. After E7 White
        // wins 14. Black's H5 can only help White between those decisions.
        let start = OthelloState::from_edax_string(
            "-OOOOOOOX-OOOOOOXXXXXOOXXOXXOOX-XOXXOOX-XXOXXOX-X-OO-OX---O----X X",
        )
        .unwrap();
        let moves = ["g8", "h4", "h5", "e7"].map(|m| Move::parse(m).unwrap());
        let game = GameRecord::from_moves(start, &moves).unwrap();
        let mut e = Engine::new(4, 1);
        let report = audit(&mut e, &game, SearchBudget::nodes(8800));
        let rows = report.rows();
        assert_eq!(rows[1].before.lower, 2400);
        assert_eq!(rows[3].after, Certainty::Exact.interval(1400));
        assert_eq!((rows[1].loss.lower, rows[3].loss.lower), (0, 0));
        let white = report.losses()[Side::White as usize];
        assert_eq!(
            (white.lower, white.proved, white.proved_cents),
            (1000, 0, 0)
        );
        assert!((white.lower..=white.upper).contains(&white.cents));

        // A missing choice can absorb the entire gap. Do not charge it to
        // the player when only the other choice has been reviewed.
        for omit in [1, 3] {
            let mut part = report.clone();
            part.rows.remove(omit);
            let t = reconcile(&game, &mut part.rows);
            assert_eq!(t[Side::White as usize].lower, 0);
        }
        let exact = audit(&mut e, &game, SearchBudget::depth(64));
        assert_eq!((exact.rows[1].regret(), exact.rows[3].regret()), (1400, 0));
        assert_eq!(exact.losses()[Side::White as usize].lower, 1400);
    }

    #[test]
    fn a_revised_estimate_cannot_make_a_move_beat_itself() {
        let start = OthelloState::from_edax_string(
            "OXXXXXXXOOOOOX--OXOXXOXXOXOOXXXXOXXOOXXXOXOXOXOXOXXXXOO-OXOOOOOO O",
        )
        .unwrap();
        let moves = ["h2", "h7", "g2"].map(|m| Move::parse(m).unwrap());
        let game = GameRecord::from_moves(start, &moves).unwrap();
        let rows = audit(&mut Engine::new(4, 1), &game, SearchBudget::nodes(1)).rows;
        let a = rows[0].assess();
        assert_eq!(a.best, Some(moves[0]));
        assert_eq!(a.value, a.played_value);
        assert_eq!(rows[0].regret(), 0);
        assert!(!rows[0].loss.exact());
    }

    #[test]
    fn a_solved_continuation_proves_the_next_choice_in_either_order() {
        let start = OthelloState::from_edax_string(
            "XXOOOO--OOOOOO-O-OXXOOOXO-XOXOOXXXXXXOXX-OOOXXXX---XXX----XXXXX- X",
        )
        .unwrap();
        let mut e = Engine::new(4, 1);
        let budget = SearchBudget::nodes(8800);
        for response in ["h7", "a3"] {
            let moves = ["b4", response].map(|m| Move::parse(m).unwrap());
            let g = GameRecord::from_moves(start, &moves).unwrap();
            let first = audit_ply(&mut e, &g, 0, budget, &[]).unwrap();
            let mut rows = [
                audit_ply(&mut e, &g, 1, SearchBudget::nodes(1), &[]).unwrap(),
                first,
            ];
            reconcile(&g, &mut rows);
            let a = rows[0].assess();
            assert_eq!(a.value, -3800);
            assert_eq!(a.best, Move::parse("h7"));
            assert!(a.best_proved);
            if response == "h7" {
                assert_eq!(rows[0].loss, Interval::ZERO);
            }
            let once = rows;
            rows.reverse();
            reconcile(&g, &mut rows);
            rows.reverse();
            assert_eq!(rows, once);
        }
    }

    #[test]
    fn browsing_in_any_order_preserves_the_readings_and_totals_of_the_record() {
        use crate::search::tests::random_position;
        use rand::{SeedableRng, rngs::StdRng, seq::SliceRandom};
        let mut rng = StdRng::seed_from_u64(37);
        let mut engine = Engine::new(1, 1);
        for i in 0..16 {
            let mut p = random_position(&mut rng, 10 + i % 4);
            let mut game = GameRecord::new(p);
            while !p.is_terminal() {
                let mask = p.legal_mask();
                let mv = Move(mask.trailing_zeros() as u8);
                game.plies.push(Ply::bare(mv));
                p = p.apply_move(mv);
            }
            for cap in [1, 128, 8800] {
                let budget = SearchBudget::nodes(cap);
                let batch = audit(&mut engine, &game, budget);
                let mut order: Vec<_> = batch.rows.iter().map(|r| r.ply).collect();
                for forward in [true, false] {
                    if !forward {
                        order.shuffle(&mut rng);
                    }
                    let mut view = Audit::default();
                    for &ply in &order {
                        let row = audit_ply(&mut engine, &game, ply, budget, view.rows()).unwrap();
                        view.include(&game, row);
                    }
                    view.rows.sort_unstable_by_key(|r| r.ply);
                    let reading = |r: &MoveAudit| (r.before, r.after, r.loss, r.assess());
                    for (a, b) in view.rows.iter().zip(&batch.rows) {
                        assert_eq!(
                            reading(a),
                            reading(b),
                            "{i}, {cap}, {order:?}, {a:?}, {b:?}"
                        );
                    }
                    assert_eq!(view.losses, batch.losses);
                }
            }
        }
    }

    #[test]
    fn every_regret_interval_contains_the_true_loss_including_interrupted_work() {
        use crate::search::tests::{exact_value, random_position};
        use rand::{SeedableRng, rngs::StdRng};
        let mut rng = StdRng::seed_from_u64(46);
        let mut e = Engine::new(1, 1);
        for i in 0..64 {
            let p = random_position(&mut rng, 3 + i % 7);
            if p.legal_mask().count_ones() < 2 {
                continue;
            }
            let before = exact_value(&p);
            let played = Move(p.legal_mask().trailing_zeros() as u8);
            let after = -exact_value(&p.apply_move(played));
            for budget in [
                SearchBudget::nodes(5),
                SearchBudget::depth(3),
                SearchBudget::depth(64),
            ] {
                let a = audit_move(&mut e, 0, &p, played, budget, None);
                for (span, truth) in [
                    (a.before, before),
                    (a.after, after),
                    (a.loss, before - after),
                ] {
                    assert!((span.lower..=span.upper).contains(&truth), "{a:?} {truth}");
                }
                let assessment = a.assess();
                if assessment.best == Some(played) {
                    assert_eq!(a.regret(), 0);
                }
                if assessment.best_proved {
                    let best = assessment.best.unwrap();
                    assert_eq!(-exact_value(&p.apply_move(best)), before);
                }
                if budget.limit.depth() == Some(64) {
                    assert!(a.loss.exact());
                    assert_eq!(a.regret(), before - after);
                }
            }
        }
    }

    #[test]
    fn exact_regret_is_zero_for_best_moves_and_positive_for_a_blunder() {
        let mut e = Engine::new(16, 1);
        // A 14-empty start reached by shallow self-play, then played out exactly.
        let mut pos = OthelloState::INITIAL;
        while pos.empty_count() > 14 || pos.legal_mask().count_ones() < 2 {
            let mv = if pos.legal_mask() == 0 {
                Move::PASS
            } else {
                e.think(&pos, SearchBudget::depth(2)).best_action
            };
            pos = pos.apply_move(mv);
        }
        let start = pos;
        let exact = SearchBudget::depth(64);
        let mut game = GameRecord::new(start);
        while !pos.is_terminal() {
            let mv = if pos.legal_mask() == 0 {
                Move::PASS
            } else {
                e.think(&pos, exact).best_action
            };
            game.plies.push(Ply::bare(mv));
            pos = pos.apply_move(mv);
        }

        let audits = audit(&mut e, &game, SearchBudget::depth(16));
        assert!(!audits.rows.is_empty());
        for a in &audits.rows {
            assert!(a.loss.exact(), "{a:?}");
            assert_eq!(a.regret(), 0, "{a:?}");
        }

        // The first move replaced by the worst legal alternative.
        let worst = (0..64u8)
            .map(Move)
            .filter(|&m| start.is_legal(m))
            .min_by_key(|&m| value_after(&mut e, &start, m, exact).score)
            .unwrap();
        let blunder = GameRecord::from_moves(start, &[worst]).unwrap();
        let sample = audit(&mut e, &blunder, SearchBudget::depth(16));
        let [a] = sample.rows[..] else {
            panic!("one decision")
        };
        assert!(a.loss.exact());
        assert!(a.regret() > 0, "{a:?}");
        assert_eq!(a.assess().value, audits.rows[0].assess().value);
        assert_eq!(
            audit_ply(&mut e, &blunder, 0, SearchBudget::depth(16), &[]),
            Some(a)
        );

        let totals = Audit::totals(&[sample, audits]);
        assert_eq!(
            totals[start.turn as usize].proved_cents,
            i64::from(a.regret())
        );
        for t in totals {
            assert_eq!(t.checked, t.proved);
            assert_eq!(
                (t.lower, t.upper, t.proved_cents),
                (t.cents, t.cents, t.cents)
            );
        }
    }
}
