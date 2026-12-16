export type Side = 'black' | 'white';
/** A square `row * 8 + col` (a1 = 0, h8 = 63), or 64 for a pass. */
export type Move = number;

/** A move as players write it. */
export const moveName = (mv: Move): string =>
  mv === 64 ? 'pass' : `${String.fromCharCode(97 + (mv & 7))}${(mv >> 3) + 1}`;

export type Level = 'novice' | 'casual' | 'club' | 'expert' | 'master';

/** Who sits in a colour's seat. */
export type Seat = { kind: 'human' } | { kind: 'wuhui'; level: Level } | { kind: 'remote'; url: string };

/** A position as the kernel describes it. */
export interface PositionView {
  /** The position's board text, handed back to the kernel. */
  position: string;
  /** 64 cells from a1 row by row: 1 black, -1 white, 0 empty. */
  cells: number[];
  turn: Side;
  black_count: number;
  white_count: number;
  empties: number;
  /** Squares the mover may play; none when it must pass or the game is over. */
  legal: { mv: Move; flips: number }[];
  /** The most recently placed disc, also after a pass. */
  last: Move | null;
  terminal: boolean;
}

export interface Ply {
  mv: Move;
  /** Value of the position before the move, mover's view, centi-discs. */
  value: number | null;
  best: Move | null;
  exact: boolean;
  time_ms: number | null;
}

export interface Forfeit {
  side: Side;
  cause: { kind: 'illegal'; mv: Move } | { kind: 'timeout' } | { kind: 'seat_failure'; reason: string };
  time_ms: number;
}

export interface GameResult {
  forfeit: Forfeit | null;
  black_points: number;
  /** Final disc difference from Black's view, when the board reached its end. */
  black_discs: number | null;
}

/** The game record: `positions[i]` is the position before `plies[i]`, then the last one. */
export interface LineView {
  positions: PositionView[];
  plies: Ply[];
  result: GameResult | null;
}
export interface GameView extends LineView {
  black: Seat;
  white: Seat;
  undo_at: number | null;
  clocks: { black_ms: number; white_ms: number; running: Side | null; limit_ms: number | null } | null;
}

export type Player = Exclude<Seat, { kind: 'remote' }> | { kind: 'remote' };
export type Interval = { lower: number; upper: number };

/** Per-move regret computed by the kernel audit (mover's view, centi-discs). */
export interface AuditView {
  ply: number;
  side: Side;
  empties: number;
  played: Move;
  best: Move | null;
  best_value: number;
  played_value: number;
  regret: number;
  before: Interval;
  after: Interval;
  loss: Interval;
  best_proved: boolean;
  lost_lead: boolean;
}

export interface StudyView {
  index: number;
  count: number;
  original: LineView;
  opening_len: number;
  black: Player | null;
  white: Player | null;
  at: number;
  draft: LineView | null;
  saved: { at: number; moves: Move[] }[];
  rows: AuditView[];
  decisions: number;
  losses: {
    side: Side;
    checked: number;
    proved: number;
    mistakes: number;
    cents: number;
    proved_cents: number;
    lower: number;
    upper: number;
  }[];
  last_chance: number | null;
  previous_loss: number | null;
  largest: number | null;
  largest_known: number | null;
  comparison: {
    played_flips: number;
    best_flips: number;
    forces_pass: boolean;
    next_only: Move | null;
  } | null;
}
export type StudyAction =
  | { kind: 'select' | 'revisit' | 'remove'; index: number }
  | { kind: 'seek'; at: number }
  | { kind: 'place'; mv: Move }
  | { kind: 'begin' | 'undo' | 'return' | 'keep' };

/** What a seat reports with its move. */
export interface Reply {
  mv: Move;
  value: number | null;
  best: Move | null;
  exact: boolean;
}

/** What a search is asked. */
export interface SearchBudget {
  limit:
    | { kind: 'time'; ms: number }
    | { kind: 'nodes'; count: number; clock_ms: number | null }
    | { kind: 'depth'; placements: number; clock_ms: number | null };
  pruning: { kind: 'full' | 'adaptive' } | { kind: 'capped'; sigma: number };
  analyze_all_moves: boolean;
}

export interface MoveEval {
  action: Move;
  score: number | null;
  depth: number | null;
  interval: Interval;
}

/** An engine's answer, the same shape from the local engine and remote seats. */
export interface Analysis {
  reply: Reply;
  depth: number;
  nodes: number;
  elapsed_ms: number;
  pv: Move[];
  higher_estimate: { mv: Move; fewer: number } | null;
  move_evals: MoveEval[];
}

/** What must happen now. */
export type Turn =
  | { kind: 'human'; ticket: number; position: string; legal: Move[] }
  | { kind: 'engine'; ticket: number; position: string; budget: SearchBudget }
  | { kind: 'remote'; ticket: number; position: string; url: string; request: string }
  | { kind: 'over'; result: GameResult };

export interface SeriesPlan {
  a: Seat;
  b: Seat;
  opening: { kind: 'standard' } | { kind: 'xot'; seed: number; pairs: number };
  seconds: number;
}
export interface SeriesOptions {
  plan: SeriesPlan;
  preview: PositionView;
  openings: number;
  max_seconds: number;
}
export interface SeriesView {
  seed: number | null;
  total: number;
  a: Seat;
  b: Seat;
  wins: number;
  draws: number;
  losses: number;
  rate: number | null;
  forfeits: number;
  score95: { low: number; high: number } | null;
  assessment: 'playing' | 'one_pair' | 'stopped' | 'forfeits' | 'uncertain' | 'first' | 'second';
  paired: { count: number; margin: number; a_min: number; b_min: number } | null;
  current: number | null;
  games: { opening: string; a_black: boolean; score: { points: number; discs: number | null } | null }[];
}
/** Worker commands: payload and result. */
export interface Commands {
  init: [WebAssembly.Module, GameView];
  model: [Blob, void];
  series_options: [number | undefined, SeriesOptions];
  start_series: [SeriesPlan, GameView];
  advance_series: [undefined, GameView];
  series_view: [undefined, SeriesView | null];
  finish_pair: [undefined, SeriesView];
  new_game: [{ start: { kind: 'initial' } | { kind: 'xot'; index: number } }, GameView];
  set_seat: [{ side: Side; seat: Seat }, GameView];
  turn: [undefined, { turn: Turn; view: GameView; deadline: number | null }];
  connect: [MessagePort, void];
  settled: [undefined, GameView];
  play: [{ ticket: number; reply: Reply }, GameView];
  cancel: [undefined, void];
  undo: [undefined, GameView];
  reset: [{ black: boolean; white: boolean }, void];
  think: [{ position: string; budget: SearchBudget }, Analysis];
  hint: [{ position: string; alternatives: boolean }, Analysis];
  ping: [void, string];
  accepts_pong: [string, boolean];
  read_reply: [{ text: string; ticket: number }, Analysis];
  export_games: [undefined, Uint8Array];
  export_series: [undefined, Uint8Array];
  restore: [{ bytes: Uint8Array; black: Seat; white: Seat }, GameView];
  study_open: [{ bytes: Uint8Array }, StudyView];
  study_diagram: [{ position: string }, StudyView];
  study_act: [StudyAction, StudyView];
  study_export: [undefined, Uint8Array];
  audit_step: [undefined, StudyView];
  practice: [undefined, GameView];
}
