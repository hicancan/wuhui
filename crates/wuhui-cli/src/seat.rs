//! Seat specifications, the one way `match` and `serve` name what sits in a seat:
//! `engine[key=value,...]`, `gtp:<command line>` or `egaroucid:<command line>`.

use crate::child::{EgaroucidSeat, GtpSeat, split_command};
use crate::report::digest;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use serde_json::{Value, json};
use wuhui::engine::{Engine, EngineSeat, Pace, Stop};
use wuhui::game::{Clocks, GameRecord, Reply, Seat, TimeControl};
use wuhui::{Move, OthelloState};

/// What sits in a seat.
#[derive(Clone)]
pub enum SeatSpec {
    /// The engine in-process; `eps` is the exploration rate above 12 empties.
    Engine {
        threads: usize,
        tt_mb: usize,
        pace: Pace,
        eps: f64,
    },
    /// A GTP v2 child process.
    Gtp(String),
    /// Egaroucid for Console driven through its console.
    Egaroucid(String),
}

impl SeatSpec {
    pub fn parse(s: &str) -> Result<Self, String> {
        if let Some(cmd) = s.strip_prefix("gtp:") {
            return Ok(Self::Gtp(cmd.to_string()));
        }
        if let Some(cmd) = s.strip_prefix("egaroucid:") {
            return Ok(Self::Egaroucid(cmd.to_string()));
        }
        let opts = match s.strip_prefix("engine") {
            Some("") => "",
            Some(rest) => rest
                .strip_prefix('[')
                .and_then(|r| r.strip_suffix(']'))
                .ok_or_else(|| format!("seat {s:?}: expected engine[key=value,...]"))?,
            None => {
                return Err(format!(
                    "seat {s:?}: expected engine[...], gtp:<command> or egaroucid:<command>"
                ));
            }
        };
        let (mut threads, mut tt_mb, mut eps) = (1, 64, 0.0);
        let (mut level, mut depth, mut exact, mut nodes) = (None, None, None, None);
        let mut keys = std::collections::BTreeSet::new();
        for kv in opts.split(',').filter(|kv| !kv.is_empty()) {
            let (k, v) = kv
                .split_once('=')
                .ok_or_else(|| format!("seat {s:?}: {kv:?} is not key=value"))?;
            let bad = || format!("seat {s:?}: bad value in {kv:?}");
            if !keys.insert(k.trim()) {
                return Err(format!("duplicate seat parameter {k:?}"));
            }
            match k.trim() {
                "threads" => threads = v.trim().parse().map_err(|_| bad())?,
                "tt" => tt_mb = v.trim().parse().map_err(|_| bad())?,
                "eps" => eps = v.trim().parse().map_err(|_| bad())?,
                "level" => level = Some(v.trim().parse().map_err(|_| bad())?),
                "depth" => depth = Some(v.trim().parse().map_err(|_| bad())?),
                "exact" => exact = Some(v.trim().parse().map_err(|_| bad())?),
                "nodes" => nodes = Some(v.trim().parse().map_err(|_| bad())?),
                _ => return Err(format!("seat {s:?}: unknown key {k:?}")),
            }
        }
        if threads == 0
            || tt_mb == 0
            || !(0.0..=1.0).contains(&eps)
            || matches!(level, Some(61..))
            || matches!(depth, Some(0 | 65..))
            || matches!(exact, Some(65..))
            || nodes == Some(0)
        {
            return Err("threads, tt and nodes must be positive, depth 1..64, level 0..60, exact 0..64 and eps 0..1".into());
        }
        if exact.is_some() && depth.is_none() {
            return Err("exact requires depth".into());
        }
        let pace = match (level, depth, nodes) {
            (None, None, None) => Pace::Auto,
            (Some(l), None, None) => Pace::Level(l),
            (None, Some(depth), None) => Pace::Depth {
                depth,
                exact: exact.unwrap_or(0),
            },
            (None, None, Some(n)) => Pace::Nodes(n),
            _ => return Err(format!("seat {s:?}: choose one of level, depth, nodes")),
        };
        Ok(Self::Engine {
            threads,
            tt_mb,
            pace,
            eps,
        })
    }

    /// Record the effective parameters. Never embed a process command line
    /// (which may contain credentials) or local paths in a shared game.
    pub fn identity(&self) -> Value {
        match self {
            Self::Engine {
                threads,
                tt_mb,
                pace,
                eps,
            } => json!({"kind":"wuhui","threads":threads,"tt_mb":tt_mb,"eps":eps,
                "pace":match pace {
                    Pace::Auto=>json!("auto"),
                    Pace::Level(level)=>json!({"level":level}),
                    Pace::Depth{depth,exact}=>json!({"depth":depth,"exact":exact}),
                    Pace::Nodes(n)=>json!({"nodes":n}),
                }
            }),
            Self::Gtp(cmd) | Self::Egaroucid(cmd) => {
                let exe = split_command(cmd)
                    .first()
                    .and_then(|name| std::fs::read(name).ok());
                json!({"kind":self.label(),"command_sha256":digest(cmd.as_bytes()),"binary_sha256":exe.as_deref().map(digest)})
            }
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Engine { .. } => "wuhui",
            Self::Gtp(_) => "gtp",
            Self::Egaroucid(_) => "egaroucid",
        }
    }

    /// The seat for one game under `control`; `seed` drives exploration.
    pub fn build(
        &self,
        control: TimeControl,
        seed: u64,
        stop: Stop,
    ) -> Result<Box<dyn Seat + Send>, String> {
        Ok(match self {
            Self::Engine {
                threads,
                tt_mb,
                pace,
                eps,
            } => {
                let seat = EngineSeat::new(Engine::new(*tt_mb, *threads).with_stop(&stop), *pace);
                if *eps > 0.0 {
                    Box::new(Explore {
                        seat,
                        eps: *eps,
                        rng: StdRng::seed_from_u64(seed),
                    })
                } else {
                    Box::new(seat)
                }
            }
            Self::Gtp(cmd) => Box::new(GtpSeat::start(cmd, control, stop)?),
            Self::Egaroucid(cmd) => Box::new(EgaroucidSeat::start(cmd, control, stop)?),
        })
    }
}

/// An engine seat that, above 12 empties, plays a uniformly random legal move with probability
/// `eps`; the engine's value and best move still label the position.
struct Explore {
    seat: EngineSeat,
    eps: f64,
    rng: StdRng,
}

impl Seat for Explore {
    fn nodes(&self) -> Option<u64> {
        self.seat.nodes()
    }

    fn play(
        &mut self,
        game: &GameRecord,
        position: &OthelloState,
        clocks: &Clocks,
    ) -> Result<Reply, String> {
        let reply = self.seat.play(game, position, clocks)?;
        let legal = position.legal_mask();
        if position.empty_count() > 12 && self.rng.gen_bool(self.eps) && legal.count_ones() > 1 {
            return Ok(Reply {
                mv: random_move(legal, &mut self.rng),
                ..reply
            });
        }
        Ok(reply)
    }
}

/// A uniformly random move of the non-empty move set `legal`.
pub fn random_move(mut legal: u64, rng: &mut StdRng) -> Move {
    for _ in 0..rng.gen_range(0..legal.count_ones()) {
        legal &= legal - 1;
    }
    Move(legal.trailing_zeros() as u8)
}
