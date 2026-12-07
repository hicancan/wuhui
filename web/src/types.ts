export type Side = 'black' | 'white';
export type Certainty = 'heuristic' | 'exact';

export interface StateSnapshot {
  board: number[][]; // 8x8: 0=empty, 1=black, -1=white
  turn: Side;
  black_count: number;
  white_count: number;
  ply: number;
  legal_moves: string[];
  terminal: boolean;
  final_diff_black: number | null;
}

export interface MoveEval {
  move: string;
  row: number | null;
  col: number | null;
  score: number; // centi-discs from mover's perspective
  certainty: Certainty;
  visits: number;
  prior: number;
}

export interface EngineMoveReply {
  type: 'move';
  id: string;
  move: string;
  row: number | null;
  col: number | null;
  score: number;
  certainty: Certainty;
  depth: number;
  nodes: number;
  elapsed_ms: number;
  pv: string[];
  move_evals: MoveEval[];
}

export interface EnginePongReply {
  type: 'pong';
  protocol: string;
  engine: string;
  search: string;
}

export type SeatKind =
  | { kind: 'human' }
  | { kind: 'local'; engine: 'pattern' | 'resnet' | 'heuristic'; search: 'pvs' | 'mcts' }
  | { kind: 'remote_ws'; url: string };

export interface HistoryEntry {
  snapshot: StateSnapshot;
  lastMove: string | null;
  /** Evaluation in centi-discs from Black's perspective. */
  evalBlack: number | null;
  certainty: Certainty | null;
}

export interface Blunder {
  ply: number;
  side: Side;
  played: string;
  swingDiscs: number;
  beforeBlack: number;
  afterBlack: number;
}

export interface LoadedModels {
  pattern: boolean;
  resnet: boolean;
  patternBytes: number;
  resnetBytes: number;
}
