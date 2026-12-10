//! The app contract (`verum-app`) for the web worker, behind JSON: one game, one engine, and the
//! audit of the game as far as it has gone. The page keeps nothing but the index of the position
//! it displays.

use serde::{Serialize, de::DeserializeOwned};
use std::sync::Arc;
use std::time::Duration;
use verum::game::{Reply, TimeControl};
use verum::{SearchBudget, Side};
use verum_app::{AuditView, Engine, GameView, Match, Position, Seat, Series, Start, Turn};
use wasm_bindgen::prelude::*;

/// The game and its audit.
#[derive(Serialize)]
struct View {
    game: GameView,
    audits: Vec<AuditView>,
    /// The audit has examined the first `audited` plies.
    audited: usize,
}

#[derive(Serialize)]
struct Step {
    turn: Turn,
    view: View,
}

#[derive(Serialize)]
struct Imported {
    count: u32,
    provenance: String,
    view: View,
}

fn js_err(message: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&message.to_string())
}

fn from_json<T: DeserializeOwned>(what: &str, json: &str) -> Result<T, JsValue> {
    serde_json::from_str(json).map_err(|e| js_err(format!("invalid {what}: {e}")))
}

fn to_json(value: &impl Serialize) -> String {
    serde_json::to_string(value).expect("views serialize")
}

fn parse_position(text: &str) -> Result<Position, JsValue> {
    Position::from_edax_string(text).ok_or_else(|| js_err(format!("not a board: {text:?}")))
}

#[wasm_bindgen]
pub struct Verum {
    game: Arc<Match>,
    series: Option<Series>,
    engine: Engine,
    /// Audits of the plies before `audited` that had a choice.
    audits: Vec<AuditView>,
    audited: usize,
}

#[wasm_bindgen]
impl Verum {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self {
            game: Arc::new(
                Match::new(Start::Initial, Seat::Human, Seat::Human, None)
                    .expect("the initial position is a start"),
            ),
            series: None,
            engine: Engine::new(16, 1),
            audits: Vec::new(),
            audited: 0,
        }
    }

    /// The game and its audit as `View` JSON.
    pub fn view(&self) -> String {
        to_json(&self.render())
    }

    /// Use the contract's paired games and standing, keeping the active match as the board.
    pub fn start_series(
        &mut self,
        a: &str,
        b: &str,
        pairs: u32,
        per_move_ms: u32,
    ) -> Result<String, JsValue> {
        let control = TimeControl {
            per_move: Some(Duration::from_millis(per_move_ms.into())),
            ..TimeControl::default()
        };
        let series = Series::new(
            from_json("seat", a)?,
            from_json("seat", b)?,
            pairs,
            0,
            Some(control),
        )
        .map_err(js_err)?;
        self.attach(series.game());
        self.series = Some(series);
        Ok(self.view())
    }

    pub fn advance_series(&mut self) -> Result<String, JsValue> {
        if let Some(next) = self
            .series
            .as_ref()
            .ok_or_else(|| js_err("no series"))?
            .next_game()
            .map_err(js_err)?
        {
            self.attach(next);
        }
        Ok(self.view())
    }

    pub fn series_view(&self) -> String {
        to_json(&self.series.as_ref().map(Series::view))
    }

    /// A new game from `start_json` (`{kind: "initial"}` or `{kind: "xot", index}`), the seats
    /// staying as they were.
    pub fn new_game(&mut self, start_json: &str) -> Result<String, JsValue> {
        let start: Start = from_json("start", start_json)?;
        let view = self.game.view();
        self.replace(Match::new(start, view.black, view.white, None).map_err(js_err)?);
        Ok(self.view())
    }

    /// Seat `seat_json` for `side` (`"black"` or `"white"`).
    pub fn set_seat(&mut self, side: &str, seat_json: &str) -> Result<String, JsValue> {
        let side: Side = from_json("side", &to_json(&side))?;
        self.game
            .set_seat(side, from_json::<Seat>("seat", seat_json)?);
        Ok(self.view())
    }

    /// What must happen now, and the game after the forced moves played on the way: `Step` JSON.
    pub fn next(&mut self) -> String {
        let turn = self.game.next();
        to_json(&Step {
            turn,
            view: self.render(),
        })
    }

    /// Play `reply_json` (`{mv, value, best, exact}`) at `position`.
    pub fn play(&mut self, position: &str, reply_json: &str) -> Result<String, JsValue> {
        let position = parse_position(position)?;
        let reply: Reply = from_json("reply", reply_json)?;
        self.game.play(position, reply).map_err(js_err)?;
        Ok(self.view())
    }

    /// Cut the game back to its position `at`; the audit forgets the plies after it.
    pub fn branch(&mut self, at: u32) -> Result<String, JsValue> {
        self.game.branch(at).map_err(js_err)?;
        let at = at as usize;
        self.audits.retain(|a| (a.ply as usize) < at);
        self.audited = self.audited.min(at);
        Ok(self.view())
    }

    /// Search `position` within `budget_json`: `Analysis` JSON.
    pub fn think(&mut self, position: &str, budget_json: &str) -> Result<String, JsValue> {
        let position = parse_position(position)?;
        let budget: SearchBudget = from_json("budget", budget_json)?;
        let analysis = self.engine.think(position, budget).map_err(js_err)?;
        Ok(to_json(&analysis))
    }

    /// A remote engine's reply text as `Analysis` JSON.
    pub fn read_reply(text: &str) -> Result<String, JsValue> {
        let analysis = verum_app::read_reply(text.to_string()).map_err(js_err)?;
        Ok(to_json(&analysis))
    }

    /// Audit the next ply the audit has not examined, within `budget_json`.
    pub fn audit_step(&mut self, budget_json: &str) -> Result<String, JsValue> {
        if self.audited < self.game.view().plies.len() {
            let budget: SearchBudget = from_json("budget", budget_json)?;
            let audit = (self.engine)
                .audit(Arc::clone(&self.game), self.audited as u32, budget)
                .map_err(js_err)?;
            self.audits.extend(audit);
            self.audited += 1;
        }
        Ok(self.view())
    }

    /// The game as a `.games` file.
    pub fn export_games(&self) -> Vec<u8> {
        self.game.export()
    }

    /// Replace the game with game `index` of the `.games` file `bytes`, the seats staying as they
    /// were: `{count, provenance, view}`.
    pub fn import_games(&mut self, bytes: &[u8], index: u32) -> Result<String, JsValue> {
        let info = verum_app::games_info(bytes.to_vec()).map_err(js_err)?;
        let view = self.game.view();
        self.replace(
            Match::import(bytes.to_vec(), index, view.black, view.white, None).map_err(js_err)?,
        );
        Ok(to_json(&Imported {
            count: info.count,
            provenance: info.provenance,
            view: self.render(),
        }))
    }
}

impl Verum {
    /// Switch to another game: its audit starts over and the table forgets the old one.
    fn replace(&mut self, game: Match) {
        self.series = None;
        self.attach(Arc::new(game));
    }

    fn attach(&mut self, game: Arc<Match>) {
        self.game = game;
        self.audits.clear();
        self.audited = 0;
        self.engine.clear();
    }

    fn render(&self) -> View {
        View {
            game: self.game.view(),
            audits: self.audits.clone(),
            audited: self.audited,
        }
    }
}

impl Default for Verum {
    fn default() -> Self {
        Self::new()
    }
}
