//! Browser translation of the same Match, Series, Study and Engine as the native clients.

use serde::{Serialize, de::DeserializeOwned};
use std::sync::Arc;
use wasm_bindgen::prelude::*;
use wuhui::{SearchBudget, Side};
use wuhui_app::{Engine, GameView, Match, Position, Seat, Series, Start, Study, Turn};

#[derive(Serialize)]
struct Step {
    turn: Turn,
    view: GameView,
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
pub struct Wuhui {
    game: Arc<Match>,
    series: Option<Series>,
    engine: Arc<Engine>,
    study: Option<Study>,
}

#[wasm_bindgen]
impl Wuhui {
    /// Offset, row count and row width of the linear i16 weights in the model file.
    pub fn model_layout() -> Vec<u32> {
        vec![
            wuhui::Weights::HEADER_BYTES as u32,
            wuhui::model::STAGES as u32,
            wuhui::model::PACKED_STRIDE as u32,
        ]
    }

    /// Install the verified model once per worker, independently of its games.
    #[cfg(target_arch = "wasm32")]
    pub fn load_model(bytes: Box<[u8]>) -> Result<(), JsValue> {
        wuhui::model::load(bytes).map_err(js_err)
    }

    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self {
            game: Arc::new(
                Match::new(
                    Start::Initial,
                    wuhui_app::practice_seat(Side::Black),
                    wuhui_app::practice_seat(Side::White),
                    None,
                )
                .expect("the initial position is a start"),
            ),
            series: None,
            engine: Arc::new(Engine::new(16, 1)),
            study: None,
        }
    }

    /// The live game only. A separate study can never overwrite it.
    pub fn view(&self) -> String {
        to_json(&self.game.view())
    }

    pub fn series_options(seed: Option<u32>) -> String {
        to_json(&wuhui_app::series_options(seed))
    }

    /// Use the contract's paired games and standing, keeping the active match as the board.
    pub fn start_series(&mut self, plan: &str) -> Result<String, JsValue> {
        let series = Series::new(from_json("series plan", plan)?).map_err(js_err)?;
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

    pub fn finish_pair(&self) -> Result<String, JsValue> {
        let series = self.series.as_ref().ok_or_else(|| js_err("no series"))?;
        series.finish_pair();
        Ok(to_json(&series.view()))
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
            .set_seat(side, from_json::<Seat>("seat", seat_json)?)
            .map_err(js_err)?;
        Ok(self.view())
    }

    /// What must happen now, and the game after the forced moves played on the way: `Step` JSON.
    pub fn turn(&mut self) -> String {
        let turn = self.game.turn();
        to_json(&Step {
            turn,
            view: self.game.view(),
        })
    }

    pub fn play(&self, ticket: u32, reply_json: &str) -> Result<String, JsValue> {
        self.game
            .play(ticket, from_json("reply", reply_json)?)
            .map_err(js_err)?;
        Ok(self.view())
    }

    pub fn cancel(&self) {
        self.game.cancel();
    }

    pub fn fail(&self, ticket: u32) -> Result<String, JsValue> {
        self.game.fail(ticket).map_err(js_err)?;
        Ok(self.view())
    }

    pub fn undo(&self) -> Result<String, JsValue> {
        self.game.undo().map_err(js_err)?;
        Ok(self.view())
    }

    /// Only local seats require a loaded model.
    pub fn reset(&self, black: bool, white: bool) -> Result<(), JsValue> {
        if black || white {
            self.engine()?;
        }
        self.engine.reset(black, white);
        Ok(())
    }

    /// Search `position` within `budget_json`: `Analysis` JSON.
    pub fn think(&mut self, position: &str, budget_json: &str) -> Result<String, JsValue> {
        let position = parse_position(position)?;
        let budget: SearchBudget = from_json("budget", budget_json)?;
        let analysis = self.engine()?.think(position, budget).map_err(js_err)?;
        Ok(to_json(&analysis))
    }

    pub fn hint(&self, position: &str, alternatives: bool) -> Result<String, JsValue> {
        let analysis = self
            .engine()?
            .hint(parse_position(position)?, alternatives)
            .map_err(js_err)?;
        Ok(to_json(&analysis))
    }

    pub fn ping() -> String {
        wuhui_app::ping()
    }

    pub fn accepts_pong(text: &str) -> bool {
        wuhui_app::accepts_pong(text.into())
    }

    /// A remote engine's reply text as `Analysis` JSON.
    pub fn read_reply(text: &str, ticket: u32) -> Result<String, JsValue> {
        let analysis = wuhui_app::read_reply(text.into(), ticket).map_err(js_err)?;
        Ok(to_json(&analysis))
    }

    pub fn export_games(&self) -> Vec<u8> {
        self.game.export()
    }

    pub fn export_series(&self) -> Result<Vec<u8>, JsValue> {
        self.series
            .as_ref()
            .ok_or_else(|| js_err("no series"))?
            .export()
            .map_err(js_err)
    }

    pub fn restore(&mut self, bytes: &[u8], black: &str, white: &str) -> Result<String, JsValue> {
        self.replace(
            Match::restore(
                bytes.to_vec(),
                from_json("seat", black)?,
                from_json("seat", white)?,
            )
            .map_err(js_err)?,
        );
        Ok(self.view())
    }

    pub fn study_open(&mut self, bytes: &[u8]) -> Result<String, JsValue> {
        let study = Study::open(bytes.to_vec()).map_err(js_err)?;
        let view = study.view();
        self.study = Some(study);
        Ok(to_json(&view))
    }

    pub fn study_diagram(&mut self, position: &str) -> Result<String, JsValue> {
        let study = Study::diagram(parse_position(position)?);
        let view = study.view();
        self.study = Some(study);
        Ok(to_json(&view))
    }

    pub fn study_act(&self, action: &str) -> Result<String, JsValue> {
        let v = self
            .active()?
            .act(from_json("action", action)?)
            .map_err(js_err)?;
        Ok(to_json(&v))
    }

    pub fn study_export(&self) -> Result<Vec<u8>, JsValue> {
        Ok(self.active()?.export())
    }

    pub fn audit_step(&self) -> Result<String, JsValue> {
        let study = self.active()?;
        study.audit_step(self.engine()?.clone());
        Ok(to_json(&study.view()))
    }

    pub fn practice(&mut self) -> Result<String, JsValue> {
        let view = self.game.view();
        let fork = self
            .active()?
            .practice(view.black, view.white)
            .map_err(js_err)?;
        self.replace(fork);
        Ok(self.view())
    }
}

impl Wuhui {
    fn engine(&self) -> Result<&Arc<Engine>, JsValue> {
        #[cfg(target_arch = "wasm32")]
        if !wuhui::model::loaded() {
            return Err(js_err("model not loaded"));
        }
        Ok(&self.engine)
    }

    fn active(&self) -> Result<&Study, JsValue> {
        self.study.as_ref().ok_or_else(|| js_err("no open study"))
    }

    /// Switching the live game leaves the study and its drafts alone.
    fn replace(&mut self, game: Match) {
        self.series = None;
        self.attach(Arc::new(game));
    }

    fn attach(&mut self, game: Arc<Match>) {
        self.game = game;
    }
}

impl Default for Wuhui {
    fn default() -> Self {
        Self::new()
    }
}
