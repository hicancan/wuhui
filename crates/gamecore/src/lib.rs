pub mod alphabeta;
pub mod arena;
pub mod budget;
pub mod eval;
pub mod game;
pub mod mcts;
pub mod tt;

pub use alphabeta::AlphaBetaEngine;
pub use arena::{MatchStats, play_game};
pub use budget::{MoveEval, SearchBudget, SearchResult, Stopwatch};
pub use eval::{Evaluator, MpcParams};
pub use game::{ActionBuf, Certainty, Game, SCORE_INF, Score};
pub use mcts::MctsEngine;
pub use tt::{Bound, NO_MOVE_CODE, SEL_EXACT, SEL_FULL_WIDTH, TranspositionTable};

#[cfg(test)]
mod tests {
    use super::*;

    /// 3x3 Tic-Tac-Toe: exact mathematical invariant test for `gamecore`.
    /// Must solve from initial empty board to `Exact(0)` (draw) with ZERO Othello code.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    struct TttState {
        cells: [i8; 9], // 0 empty, 1 X, -1 O
        turn: i8,       // 1 or -1
        ply: u16,
    }

    struct TicTacToe;

    impl TicTacToe {
        fn winner(cells: &[i8; 9]) -> i8 {
            const LINES: [[usize; 3]; 8] = [
                [0, 1, 2], [3, 4, 5], [6, 7, 8],
                [0, 3, 6], [1, 4, 7], [2, 5, 8],
                [0, 4, 8], [2, 4, 6],
            ];
            for [a, b, c] in LINES {
                let s = cells[a] + cells[b] + cells[c];
                if s == 3 {
                    return 1;
                }
                if s == -3 {
                    return -1;
                }
            }
            0
        }
    }

    impl Game for TicTacToe {
        const MAX_SCORE: Score = 100;
        type State = TttState;
        type Action = u8;

        fn initial_state() -> Self::State {
            TttState {
                cells: [0; 9],
                turn: 1,
                ply: 0,
            }
        }

        fn current_player(state: &Self::State) -> usize {
            if state.turn == 1 { 0 } else { 1 }
        }

        fn legal_actions(state: &Self::State, out: &mut ActionBuf<Self::Action>) {
            out.clear();
            for i in 0..9u8 {
                if state.cells[i as usize] == 0 {
                    out.push(i);
                }
            }
        }

        fn apply(state: &Self::State, action: Self::Action) -> Self::State {
            let mut next = *state;
            next.cells[action as usize] = state.turn;
            next.turn = -state.turn;
            next.ply += 1;
            next
        }

        fn terminal(state: &Self::State) -> Option<Score> {
            let w = Self::winner(&state.cells);
            if w != 0 {
                return Some((w * state.turn) as Score * 100);
            }
            if state.ply == 9 {
                return Some(0);
            }
            None
        }

        fn hash(state: &Self::State) -> u64 {
            let mut h: u64 = if state.turn == 1 { 0x9e3779b97f4a7c15 } else { 0x517cc1b727220a95 };
            for (i, &c) in state.cells.iter().enumerate() {
                let v = (c + 2) as u64;
                h = h.wrapping_mul(31).wrapping_add(v ^ ((i as u64) << 4));
            }
            h
        }

        fn ply(state: &Self::State) -> u16 {
            state.ply
        }

        fn encode_action(action: u8) -> u16 {
            action as u16
        }

        fn decode_action(code: u16) -> u8 {
            code as u8
        }
    }

    struct ZeroEval;
    impl Evaluator<TicTacToe> for ZeroEval {
        fn evaluate(&self, _state: &TttState) -> Score {
            0
        }
    }

    #[test]
    fn alphabeta_solves_tictactoe_exact_draw() {
        let mut engine = AlphaBetaEngine::<TicTacToe>::new(1);
        let root = TicTacToe::initial_state();
        let res = engine.search(&root, SearchBudget::depth(9).with_analysis(), &ZeroEval);
        assert_eq!(res.certainty, Certainty::Exact);
        assert_eq!(res.score, 0);
        assert_eq!(res.move_evals.len(), 9);
        assert!(res.move_evals.iter().all(|m| m.certainty == Certainty::Exact && m.score == 0));
    }

    #[test]
    fn alphabeta_finds_forced_win_in_tictactoe() {
        // X: 0, 4; O: 1, 2 -> X plays 8 for immediate win!
        let mut state = TicTacToe::initial_state();
        state = TicTacToe::apply(&state, 0); // X
        state = TicTacToe::apply(&state, 1); // O
        state = TicTacToe::apply(&state, 4); // X
        state = TicTacToe::apply(&state, 2); // O
        let mut engine = AlphaBetaEngine::<TicTacToe>::new(1);
        let res = engine.search(&state, SearchBudget::depth(5), &ZeroEval);
        assert_eq!(res.certainty, Certainty::Exact);
        assert_eq!(res.score, 100);
        assert_eq!(res.best_action, 8);
    }

    #[test]
    fn mcts_solver_finds_forced_win_and_blocks_loss() {
        // X: 0, 4; O: 1 -> O must play 8 to block immediate win
        let mut state = TicTacToe::initial_state();
        state = TicTacToe::apply(&state, 0); // X
        state = TicTacToe::apply(&state, 1); // O
        state = TicTacToe::apply(&state, 4); // X
        let mcts = MctsEngine::<TicTacToe>::new();
        let res = mcts.search(&state, SearchBudget::nodes(2000), &ZeroEval);
        assert_eq!(res.best_action, 8);
    }

    /// Mini 4x4 Connect-3 (gravity) exact win invariant test (different game topology).
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    struct MiniC3State {
        cols: [[i8; 4]; 4],
        heights: [u8; 4],
        turn: i8,
        ply: u16,
    }

    struct MiniConnect3;

    impl MiniConnect3 {
        fn winner(c: &[[i8; 4]; 4]) -> i8 {
            for x in 0..4 {
                for y in 0..4 {
                    let v = c[x][y];
                    if v == 0 { continue; }
                    for (dx, dy) in [(1i32, 0i32), (0, 1), (1, 1), (1, -1)] {
                        let mut ok = true;
                        for k in 1..3 {
                            let nx = x as i32 + dx * k;
                            let ny = y as i32 + dy * k;
                            if !(0..4).contains(&nx) || !(0..4).contains(&ny) || c[nx as usize][ny as usize] != v {
                                ok = false;
                                break;
                            }
                        }
                        if ok { return v; }
                    }
                }
            }
            0
        }
    }

    impl Game for MiniConnect3 {
        const MAX_SCORE: Score = 100;
        type State = MiniC3State;
        type Action = u8;

        fn initial_state() -> Self::State {
            MiniC3State { cols: [[0; 4]; 4], heights: [0; 4], turn: 1, ply: 0 }
        }
        fn current_player(s: &Self::State) -> usize { if s.turn == 1 { 0 } else { 1 } }
        fn legal_actions(s: &Self::State, out: &mut ActionBuf<u8>) {
            out.clear();
            for col in 0..4u8 {
                if s.heights[col as usize] < 4 { out.push(col); }
            }
        }
        fn apply(s: &Self::State, action: u8) -> Self::State {
            let mut n = *s;
            let col = action as usize;
            let row = n.heights[col] as usize;
            n.cols[col][row] = s.turn;
            n.heights[col] += 1;
            n.turn = -s.turn;
            n.ply += 1;
            n
        }
        fn terminal(s: &Self::State) -> Option<Score> {
            let w = Self::winner(&s.cols);
            if w != 0 { return Some((w * s.turn) as Score * 100); }
            if s.ply == 16 { return Some(0); }
            None
        }
        fn hash(s: &Self::State) -> u64 {
            let mut h: u64 = if s.turn == 1 { 0xa5a5a5a5 } else { 0x5a5a5a5a };
            for col in 0..4 {
                for row in 0..4 {
                    h = h.wrapping_mul(131).wrapping_add((s.cols[col][row] + 2) as u64);
                }
            }
            h
        }
        fn ply(s: &Self::State) -> u16 { s.ply }
        fn encode_action(a: u8) -> u16 { a as u16 }
        fn decode_action(c: u16) -> u8 { c as u8 }
    }

    struct ZeroC3;
    impl Evaluator<MiniConnect3> for ZeroC3 {
        fn evaluate(&self, _: &MiniC3State) -> Score { 0 }
    }

    #[test]
    fn alphabeta_solves_mini_connect3_first_player_win() {
        let mut engine = AlphaBetaEngine::<MiniConnect3>::new(2);
        let root = MiniConnect3::initial_state();
        let res = engine.search(&root, SearchBudget::depth(16), &ZeroC3);
        assert_eq!(res.certainty, Certainty::Exact);
        assert_eq!(res.score, 100);
        // First player must take a center column (1 or 2)
        assert!(res.best_action == 1 || res.best_action == 2);
    }
}
