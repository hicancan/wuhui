export type Side = 'black' | 'white';
export type Certainty = 'heuristic' | 'exact';

/** A position as the kernel describes it. */
export interface PositionView {
  board: number[][]; // 8x8: 0=empty, 1=black, -1=white
  turn: Side;
  black_count: number;
  white_count: number;
  empties: number;
  /** Squares the mover may play, `['pass']` when it must pass, none once the game is over. */
  legal_moves: string[];
  terminal: boolean;
}

export interface PlyView {
  move: string;
  side: Side;
  /** Value of the position before the move, mover's view, centi-discs. */
  value: number | null;
  best: string | null;
  exact: boolean;
  time_ms: number | null;
}

/** Per-move regret computed by the kernel audit (mover's view, centi-discs). */
export interface AuditView {
  ply: number;
  side: Side;
  empties: number;
  played: string;
  best: string;
  best_value: number;
  played_value: number;
  regret: number;
  exact: boolean;
}

/** The game record: `positions[i]` is the position before `plies[i]`, then the last one. */
export interface GameView {
  positions: PositionView[];
  plies: PlyView[];
  audits: AuditView[];
  /** The audit has examined the first `audited` plies. */
  audited: number;
  /** Final disc difference from Black's view, once the game is over. */
  black_discs: number | null;
}

export interface ImportedGames {
  count: number;
  provenance: string;
  view: GameView;
}

/** What a seat reports with its move. */
export interface PlyInput {
  move: string;
  value?: number;
  best?: string;
  exact?: boolean;
  time_ms?: number;
}

/** Protocol budget (open-othello-ws/1). */
export interface WireBudget {
  max_time_ms: number;
  analyze_all_moves: boolean;
}

export interface MoveEval {
  move: string;
  row: number | null;
  col: number | null;
  score: number; // centi-discs from mover's perspective
  certainty: Certainty;
}

/** Protocol move reply, the same shape from local and remote seats. */
export interface EngineMoveReply {
  type: 'move';
  id: string;
  move: string;
  row: number | null;
  col: number | null;
  /** Absent when a remote engine does not report a value. */
  score?: number;
  certainty: Certainty;
  depth: number;
  nodes: number;
  elapsed_ms: number;
  pv: string[];
  move_evals: MoveEval[];
}

export type SeatKind =
  | { kind: 'human' }
  | { kind: 'local' }
  | { kind: 'remote_ws'; url: string };

/** Worker commands: payload and result. */
export interface Commands {
  init: [undefined, GameView];
  new_game: [{ from: number | null }, GameView];
  play: [{ at: number; ply: PlyInput }, GameView];
  think: [{ at: number; budget: WireBudget }, EngineMoveReply];
  think_request: [{ at: number; budget: WireBudget }, string];
  read_reply: [{ text: string }, EngineMoveReply];
  audit_step: [{ budget: WireBudget }, GameView];
  export_games: [undefined, Uint8Array];
  import_games: [{ bytes: Uint8Array; index: number }, ImportedGames];
}
