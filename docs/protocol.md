# Open Othello WebSocket Wire Protocol (`open-othello-ws/1`)

A minimal, language-agnostic JSON-over-WebSocket protocol decoupling any Othello frontend or
match arbiter from any engine implementation (Rust, Python, C++, Java, Go).

## 1. Health Check (`ping` -> `pong`)

Client -> Engine:
```json
{ "type": "ping" }
```

Engine -> Client:
```json
{
  "type": "pong",
  "protocol": "open-othello-ws/1",
  "engine": "pattern",
  "search": "pvs"
}
```

## 2. Move Request (`think` -> `move`)

Client -> Engine:
```json
{
  "type": "think",
  "id": "req-42",
  "board": [
    [0,0,0,0,0,0,0,0],
    [0,0,0,0,0,0,0,0],
    [0,0,0,0,0,0,0,0],
    [0,0,0,-1,1,0,0,0],
    [0,0,0,1,-1,0,0,0],
    [0,0,0,0,0,0,0,0],
    [0,0,0,0,0,0,0,0],
    [0,0,0,0,0,0,0,0]
  ],
  "turn": "black",
  "legal_moves": ["d3", "c4", "f5", "e6"],
  "engine": "pattern",
  "search": "pvs",
  "budget": {
    "max_time_ms": 400,
    "analyze_all_moves": true
  }
}
```

- `board`: `8x8` row-major integers (`0` = empty, `1` = black, `-1` = white). `board[0][0]` is `a1`, `board[7][7]` is `h8`.
- `turn`: `"black"` or `"white"`.
- `legal_moves`: algebraic square coordinates (`"a1"`..`"h8"`) or `["pass"]`.
- `budget`: time / node / depth cap; search has no hardcoded endgame phase switch.

Engine -> Client (full telemetry):
```json
{
  "type": "move",
  "id": "req-42",
  "move": "d3",
  "row": 2,
  "col": 3,
  "score": 45,
  "certainty": "heuristic",
  "depth": 11,
  "nodes": 684210,
  "elapsed_ms": 389.4,
  "pv": ["d3", "c3", "c4", "c5"],
  "move_evals": [
    { "move": "d3", "row": 2, "col": 3, "score": 45, "certainty": "heuristic", "visits": 0, "prior": 0.0 }
  ]
}
```

- `score`: expected final disc difference in **centi-discs** (`100 = +1.00 disc`, range `[-6400, +6400]`) from `turn`'s perspective.
- `certainty`: `"heuristic"` or `"exact"` (automatically emitted once search proves all determining branches to terminal leaves).
- **Minimal external opponent compliance**: any external script only needs to return `{"type":"move","move":"d3"}`. All analysis fields default cleanly.
