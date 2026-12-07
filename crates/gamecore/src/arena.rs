use crate::game::{Game, Score};
use serde::{Deserialize, Serialize};

/// Summary of a paired match (each opening played twice with swapped colors).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchStats {
    pub games: u32,
    pub wins_a: u32,
    pub draws: u32,
    pub wins_b: u32,
    pub total_disc_diff_a: i64,
    pub win_rate_a: f64,
    pub elo_diff_a: f64,
    pub elo_err_95: f64,
}

impl MatchStats {
    pub fn from_counts(wins_a: u32, draws: u32, wins_b: u32, total_disc_diff_a: i64) -> Self {
        let games = wins_a + draws + wins_b;
        let score = if games > 0 {
            (wins_a as f64 + 0.5 * draws as f64) / (games as f64)
        } else {
            0.5
        };
        let clamped = score.clamp(0.001, 0.999);
        let elo_diff_a = -400.0 * ((1.0 / clamped) - 1.0).log10();

        let elo_err_95 = if games > 1 {
            let mean = score;
            let p_w = wins_a as f64 / games as f64;
            let p_d = draws as f64 / games as f64;
            let p_l = wins_b as f64 / games as f64;
            let var = p_w * (1.0 - mean).powi(2)
                + p_d * (0.5 - mean).powi(2)
                + p_l * (0.0 - mean).powi(2);
            let se = (var / games as f64).sqrt();
            let lo = (mean - 1.96 * se).clamp(0.001, 0.999);
            let hi = (mean + 1.96 * se).clamp(0.001, 0.999);
            let elo_lo = -400.0 * ((1.0 / lo) - 1.0).log10();
            let elo_hi = -400.0 * ((1.0 / hi) - 1.0).log10();
            0.5 * (elo_hi - elo_lo)
        } else {
            0.0
        };

        Self {
            games,
            wins_a,
            draws,
            wins_b,
            total_disc_diff_a,
            win_rate_a: score,
            elo_diff_a,
            elo_err_95,
        }
    }
}

/// Play a single game from `start` between player 0 (`p0`) and player 1 (`p1`).
/// Returns the exact final score from player 0's perspective.
pub fn play_game<G, F0, F1>(start: G::State, mut p0: F0, mut p1: F1) -> Score
where
    G: Game,
    F0: FnMut(&G::State) -> G::Action,
    F1: FnMut(&G::State) -> G::Action,
{
    let mut state = start;
    loop {
        if let Some(term) = G::terminal(&state) {
            return if G::current_player(&state) == 0 {
                term
            } else {
                -term
            };
        }
        let act = if G::current_player(&state) == 0 {
            p0(&state)
        } else {
            p1(&state)
        };
        state = G::apply(&state, act);
    }
}
