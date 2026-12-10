//! A seat played by a child process speaking GTP v2 on its stdin/stdout.
//!
//! The child is started in its own directory (engines such as Edax find their data files
//! relative to it) and told the time control before the game; the opponent's moves are sent
//! lazily, right before each `genmove`. Replies are read with the mover's hard deadline so a
//! silent child can never stall the match.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};
use verum::game::{Clocks, GameRecord, Reply, Seat, TimeControl};
use verum::{Move, OthelloState, Side};

/// Upstream Edax prints this diagnostic line on its own before some `genmove` replies.
const EDAX_DIAGNOSTIC: &str = "*** SEARCH STILL RUNNING ? (0) ***";
/// Patience for commands that are not timed by the match.
const UNTIMED: Duration = Duration::from_secs(30);

pub struct GtpSeat {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    /// Plies of the game the child knows, and the position after them.
    sent: usize,
    position: OthelloState,
    /// Time kept back from what the child is told it has, for pipe latency and overshoot.
    reserve: Duration,
}

/// Split a command line on whitespace, keeping double-quoted parts together.
fn split_command(line: &str) -> Vec<String> {
    let (mut args, mut cur, mut quoted) = (Vec::new(), String::new(), false);
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    args.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        args.push(cur);
    }
    args
}

fn color(side: Side) -> &'static str {
    match side {
        Side::Black => "b",
        Side::White => "w",
    }
}

impl GtpSeat {
    /// Start `command` for one game from the initial position under `control`.
    pub fn start(command: &str, control: TimeControl) -> Result<Self, String> {
        let argv = split_command(command);
        let program = std::path::absolute(argv.first().ok_or("empty gtp command")?)
            .map_err(|e| format!("{command}: {e}"))?;
        let dir = program.parent().unwrap_or(Path::new("."));
        let mut child = Command::new(&program)
            .args(&argv[1..])
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("start {}: {e}", program.display()))?;
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let (tx, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let reserve = control
            .game
            .map_or(Duration::ZERO, |g| (g / 20).min(Duration::from_secs(1)));
        let mut seat = Self {
            child,
            stdin,
            lines,
            sent: 0,
            position: OthelloState::INITIAL,
            reserve,
        };
        seat.request("clear_board", Instant::now() + UNTIMED)?;
        if let Some(game) = control.game {
            let secs = game.saturating_sub(reserve).as_secs().max(1);
            seat.request(
                &format!("time_settings {secs} 0 0"),
                Instant::now() + UNTIMED,
            )?;
        } else if let Some(per_move) = control.per_move {
            let secs = per_move.as_secs_f64();
            seat.request(
                &format!("time_settings 0 {secs} 1"),
                Instant::now() + UNTIMED,
            )?;
        }
        Ok(seat)
    }

    /// Send one command and return the body of its successful response.
    fn request(&mut self, command: &str, deadline: Instant) -> Result<String, String> {
        writeln!(self.stdin, "{command}")
            .and_then(|()| self.stdin.flush())
            .map_err(|e| format!("write {command:?}: {e}"))?;
        let mut body: Option<Vec<String>> = None;
        loop {
            let wait = deadline.saturating_duration_since(Instant::now());
            let line = match self.lines.recv_timeout(wait) {
                Ok(l) => l,
                Err(RecvTimeoutError::Timeout) => {
                    return Err(format!("no reply to {command:?} in time"));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(format!("exited during {command:?}"));
                }
            };
            let line = line.trim();
            match &mut body {
                None if line.is_empty() || line == EDAX_DIAGNOSTIC => {}
                None if line.starts_with('=') => body = Some(vec![line[1..].trim().to_string()]),
                None => return Err(format!("{command:?} answered {line:?}")),
                Some(b) if line.is_empty() => return Ok(b.join("\n")),
                Some(b) => b.push(line.to_string()),
            }
        }
    }
}

impl Seat for GtpSeat {
    fn play(
        &mut self,
        game: &GameRecord,
        position: &OthelloState,
        clocks: &Clocks,
    ) -> Result<Reply, String> {
        if game.start != OthelloState::INITIAL {
            return Err("gtp seats play only from the initial position".into());
        }
        let deadline = Instant::now()
            + clocks
                .limit(position.turn)
                .unwrap_or(Duration::from_secs(3600));
        let untimed = Instant::now() + UNTIMED;
        for ply in &game.plies[self.sent..] {
            let side = color(self.position.turn);
            self.request(&format!("play {side} {}", ply.mv), untimed)?;
            self.position = self.position.apply_move(ply.mv);
        }
        self.sent = game.plies.len();
        let side = position.turn;
        if clocks.control.game.is_some() {
            let left = clocks.remaining[side as usize].saturating_sub(self.reserve);
            self.request(
                &format!("time_left {} {:.3} 0", color(side), left.as_secs_f64()),
                untimed,
            )?;
        }
        let answer = self.request(&format!("genmove {}", color(side)), deadline)?;
        let token = answer.split_whitespace().last().unwrap_or("");
        let mv = Move::parse(token).ok_or_else(|| format!("genmove answered {answer:?}"))?;
        if position.is_legal(mv) {
            self.position = self.position.apply_move(mv);
            self.sent += 1;
        }
        Ok(Reply::bare(mv))
    }
}

impl Drop for GtpSeat {
    fn drop(&mut self) {
        let _ = writeln!(self.stdin, "quit").and_then(|()| self.stdin.flush());
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
