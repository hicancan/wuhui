export type Side = 'black' | 'white';
export type Certainty = 'heuristic' | 'exact';
/** A square `row * 8 + col` (a1 = 0, h8 = 63), or 64 for a pass. */
export type Move = number;

/** A move as players write it. */
export const moveName = (mv: Move): string =>
  mv === 64 ? 'pass' : `${String.fromCharCode(97 + (mv & 7))}${(mv >> 3) + 1}`;

export type Level = 'novice' | 'casual' | 'club' | 'expert' | 'master';

/** Who sits in a colour's seat. */
export type Seat = { kind: 'human' } | { kind: 'verum'; level: Level } | { kind: 'remote'; url: string };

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
  legal: Move[];
  /** The move that led here. */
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

export type End =
  | { kind: 'finished' }
  | { kind: 'illegal'; side: Side; mv: Move }
  | { kind: 'time_forfeit'; side: Side }
  | { kind: 'seat_failure'; side: Side; reason: string };

export interface GameResult {
  end: End;
  black_points: number;
  /** Final disc difference from Black's view, when the board reached its end. */
  black_discs: number | null;
}

/** The game record: `positions[i]` is the position before `plies[i]`, then the last one. */
export interface GameView {
  positions: PositionView[];
  plies: Ply[];
  black: Seat;
  white: Seat;
  clocks: { black_ms: number; white_ms: number; running: Side | null } | null;
  result: GameResult | null;
}

/** Per-move regret computed by the kernel audit (mover's view, centi-discs). */
export interface AuditView {
  ply: number;
  side: Side;
  empties: number;
  played: Move;
  best: Move;
  best_value: number;
  played_value: number;
  regret: number;
  exact: boolean;
}

/** The game and its audit. */
export interface View {
  game: GameView;
  audits: AuditView[];
  /** The audit has examined the first `audited` plies. */
  audited: number;
}

export interface ImportedGames {
  count: number;
  provenance: string;
  view: View;
}

/** What a seat reports with its move. */
export interface Reply {
  mv: Move;
  value: number | null;
  best: Move | null;
  exact: boolean;
}

/** What a search is asked. */
export interface SearchBudget {
  max_time_ms: number | null;
  max_nodes: number | null;
  max_depth: number | null;
  analyze_all_moves: boolean;
  max_selectivity_t: number | null;
  mpc: boolean;
}

export const timeBudget = (ms: number, analyze: boolean): SearchBudget => ({
  max_time_ms: ms,
  max_nodes: null,
  max_depth: null,
  analyze_all_moves: analyze,
  max_selectivity_t: null,
  mpc: true,
});

export interface MoveEval {
  action: Move;
  score: number; // centi-discs from mover's perspective
  certainty: Certainty;
}

/** An engine's answer, the same shape from the local engine and remote seats. */
export interface Analysis {
  reply: Reply;
  depth: number;
  nodes: number;
  elapsed_ms: number;
  pv: Move[];
  move_evals: MoveEval[];
}

/** What must happen now. */
export type Turn =
  | { kind: 'human'; position: string; legal: Move[] }
  | { kind: 'engine'; position: string; budget: SearchBudget }
  | { kind: 'remote'; position: string; url: string; request: string }
  | { kind: 'over'; result: GameResult };

export interface SeriesView {
  a:Seat; b:Seat; wins:number; draws:number; losses:number; disc_margin:number|null; current:number|null;
  games:{ opening:string; a_black:boolean; score:{points:number;discs:number|null}|null }[];
}
/** Worker commands: payload and result. */
export interface Commands {
  init: [undefined, View];
  start_series:[{a:Seat;b:Seat;pairs:number;ms:number},View];
  advance_series:[undefined,View];
  series_view:[undefined,SeriesView|null];
  new_game: [{ start: { kind: 'initial' } | { kind: 'xot'; index: number } }, View];
  set_seat: [{ side: Side; seat: Seat }, View];
  next: [undefined, { turn: Turn; view: View }];
  play: [{ position: string; reply: Reply }, View];
  branch: [{ at: number }, View];
  think: [{ position: string; budget: SearchBudget }, Analysis];
  read_reply: [{ text: string }, Analysis];
  audit_step: [{ budget: SearchBudget }, View];
  export_games: [undefined, Uint8Array];
  import_games: [{ bytes: Uint8Array; index: number }, ImportedGames];
}
