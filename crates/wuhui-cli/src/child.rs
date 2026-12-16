//! Seats played by child processes: any GTP v2 engine, and Egaroucid for Console, whose GTP
//! mode ignores clocks and which therefore plays through its console with `settime` and `go`.
//!
//! A child is started in its own directory (engines such as Edax find their data files
//! relative to it), fresh for each game. The opponent's moves are sent lazily, right before each
//! move is asked for, and the answer is read with the mover's hard deadline so a silent child
//! can never stall the match.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};
use wuhui::engine::Stop;
use wuhui::game::{Clocks, GameRecord, Reply, Seat, TimeControl};
use wuhui::{Move, OthelloState, Side};

/// Upstream Edax prints this diagnostic line on its own before some `genmove` replies.
const EDAX_DIAGNOSTIC: &str = "*** SEARCH STILL RUNNING ? (0) ***";
/// Patience for commands that are not timed by the match.
const UNTIMED: Duration = Duration::from_secs(30);

/// Split a command line on whitespace, keeping double-quoted parts together.
pub(crate) fn split_command(line: &str) -> Vec<String> {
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

/// Time kept back from what a child is told it has, for pipe latency and overshoot.
fn reserve(control: TimeControl) -> Duration {
    Clocks::new(control)
        .limit(Side::Black)
        .map_or(Duration::ZERO, |t| (t / 20).min(Duration::from_secs(1)))
}

/// The referee times the entire exchange, including synchronization of the board.
/// Report only the time still available after exchanging those messages.
fn turn(clocks: &Clocks, side: Side) -> (Instant, impl Fn() -> Option<Duration>) {
    let limit = clocks.limit(side);
    let end = Instant::now() + limit.unwrap_or(Duration::from_secs(3600));
    let left = move || {
        limit.map(|_| {
            end.saturating_duration_since(Instant::now())
                .saturating_sub(reserve(clocks.control))
        })
    };
    (end, left)
}

/// A child process with line-oriented stdin/stdout.
struct Process {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    stop: Stop,
}

impl Process {
    fn spawn(command: &str, extra: &[String], stop: Stop) -> Result<Self, String> {
        if stop.stopped() {
            return Err("session ended".into());
        }
        let argv = split_command(command);
        let program = std::path::absolute(argv.first().ok_or("empty command")?)
            .map_err(|e| format!("resolve engine: {e}"))?;
        let dir = program.parent().unwrap_or(Path::new("."));
        let mut child = Command::new(&program)
            .args(&argv[1..])
            .args(extra)
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("start engine: {e}"))?;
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
        Ok(Self {
            child,
            stdin,
            lines,
            stop,
        })
    }

    fn send(&mut self, line: &str) -> Result<(), String> {
        writeln!(self.stdin, "{line}")
            .and_then(|()| self.stdin.flush())
            .map_err(|e| format!("write {line:?}: {e}"))
    }

    fn line(&mut self, after: &str, deadline: Instant) -> Result<String, String> {
        // A disconnected peer no longer owns a running child. Bound the wait
        // independently of the move clock, including the initial handshake.
        while !self.stop.stopped() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                let _ = self.child.kill();
                return Err(format!("no reply to {after:?} in time"));
            }
            match self.lines.recv_timeout(left.min(Duration::from_millis(50))) {
                Ok(l) => return Ok(l.trim().to_string()),
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(format!("exited during {after:?}"));
                }
            }
        }
        Err("session ended".into())
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if !self.stop.stopped() {
            let _ = self.send("quit");
        }
        let until = Instant::now() + Duration::from_secs(2);
        while !self.stop.stopped() && Instant::now() < until {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn require_initial(game: &GameRecord) -> Result<(), String> {
    if game.start == OthelloState::INITIAL {
        Ok(())
    } else {
        Err("child seats play only from the initial position".into())
    }
}

pub struct GtpSeat {
    process: Process,
    /// Plies of the game the child knows, and the position after them.
    sent: usize,
    position: OthelloState,
    /// The child understands `time_left`; without it the match still enforces its clock.
    time_left: bool,
}

fn color(side: Side) -> &'static str {
    match side {
        Side::Black => "b",
        Side::White => "w",
    }
}

impl GtpSeat {
    /// Start `command` for one game under `control`.
    pub fn start(command: &str, control: TimeControl, stop: Stop) -> Result<Self, String> {
        let reserve = reserve(control);
        let mut seat = Self {
            process: Process::spawn(command, &[], stop)?,
            sent: 0,
            position: OthelloState::INITIAL,
            time_left: false,
        };
        seat.request("clear_board", Instant::now() + UNTIMED)?;
        seat.time_left = seat.knows("time_left")?;
        let settings = match (control.game, control.per_move) {
            (Some(game), _) => Some(format!(
                "time_settings {} 0 0",
                game.saturating_sub(reserve).as_secs().max(1)
            )),
            (None, Some(per_move)) => Some(format!(
                "time_settings 0 {} 1",
                per_move.saturating_sub(reserve).as_secs_f64()
            )),
            (None, None) => None,
        };
        if let Some(settings) = settings
            && seat.knows("time_settings")?
        {
            seat.request(&settings, Instant::now() + UNTIMED)?;
        }
        Ok(seat)
    }

    fn knows(&mut self, command: &str) -> Result<bool, String> {
        Ok(self.request(
            &format!("known_command {command}"),
            Instant::now() + UNTIMED,
        )? == "true")
    }

    /// Send one command and return the body of its successful response.
    fn request(&mut self, command: &str, deadline: Instant) -> Result<String, String> {
        self.process.send(command)?;
        let mut body: Option<Vec<String>> = None;
        loop {
            let line = self.process.line(command, deadline)?;
            match &mut body {
                None if line.is_empty() || line == EDAX_DIAGNOSTIC => {}
                None if line.starts_with('=') => body = Some(vec![line[1..].trim().to_string()]),
                None => return Err(format!("{command:?} answered {line:?}")),
                Some(b) if line.is_empty() => return Ok(b.join("\n")),
                Some(b) => b.push(line),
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
        require_initial(game)?;
        let side = position.turn;
        let (deadline, left) = turn(clocks, side);
        for ply in &game.plies[self.sent..] {
            let mover = color(self.position.turn);
            self.request(&format!("play {mover} {}", ply.mv), deadline)?;
            self.position = self.position.apply_move(ply.mv);
        }
        self.sent = game.plies.len();
        if self.time_left
            && let Some(time) = left()
        {
            let stones = u8::from(clocks.control.game.is_none());
            self.request(
                &format!(
                    "time_left {} {:.3} {stones}",
                    color(side),
                    time.as_secs_f64()
                ),
                deadline,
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

/// Egaroucid for Console in its interactive mode: moves go in with `play`, a `transcript`
/// barrier confirms the board, `settime` hands it the referee's remaining time and `go` answers.
/// Passes are left to its automatic passing.
pub struct EgaroucidSeat {
    process: Process,
    /// Moves (passes excluded) the child has played.
    moves: String,
    sent: usize,
}

impl EgaroucidSeat {
    pub fn start(command: &str, control: TimeControl, stop: Stop) -> Result<Self, String> {
        let reserve = reserve(control);
        let mut extra = vec!["-quiet".to_string()];
        if let Some(t) = Clocks::new(control).limit(Side::Black) {
            extra.extend([
                "-time".to_string(),
                t.saturating_sub(reserve).as_secs().max(1).to_string(),
            ]);
        }
        let mut seat = Self {
            process: Process::spawn(command, &extra, stop)?,
            moves: String::new(),
            sent: 0,
        };
        for cmd in ["mode 3", "init", "clearcache"] {
            seat.process.send(cmd)?;
        }
        seat.barrier(Instant::now() + UNTIMED)?;
        Ok(seat)
    }

    /// Wait until the child shows exactly the moves sent so far.
    fn barrier(&mut self, deadline: Instant) -> Result<(), String> {
        self.process.send("transcript")?;
        let shown = self.process.line("transcript", deadline)?;
        if shown.trim_start_matches(['>', ' ']).to_ascii_lowercase() == self.moves {
            Ok(())
        } else {
            Err(format!(
                "transcript {shown:?} differs from {:?}",
                self.moves
            ))
        }
    }
}

impl Seat for EgaroucidSeat {
    fn play(
        &mut self,
        game: &GameRecord,
        position: &OthelloState,
        clocks: &Clocks,
    ) -> Result<Reply, String> {
        require_initial(game)?;
        let side = position.turn;
        let (deadline, left) = turn(clocks, side);
        let new: String = game.plies[self.sent..]
            .iter()
            .filter(|p| !p.mv.is_pass())
            .map(|p| p.mv.to_string())
            .collect();
        self.sent = game.plies.len();
        if !new.is_empty() {
            self.process.send(&format!("play {new}"))?;
            self.moves.push_str(&new);
        }
        self.barrier(deadline)?;
        if let Some(limit) = left() {
            let c = if side == Side::Black { "B" } else { "W" };
            self.process
                .send(&format!("settime {c} {:.3}", limit.as_secs_f64()))?;
        }
        self.process.send("go")?;
        let answer = self.process.line("go", deadline)?;
        let token = answer.trim_start_matches(['>', ' ']);
        let mv = Move::parse(token).ok_or_else(|| format!("go answered {answer:?}"))?;
        if position.is_legal(mv) {
            self.moves.push_str(&mv.to_string());
            self.sent += 1;
        }
        Ok(Reply::bare(mv))
    }
}
