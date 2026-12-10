# WebSocket protocol (`open-othello-ws/1`)

JSON text messages over one WebSocket connection. The side asking for moves (a client's remote
seat, or any referee) is the client; the engine is the server. `verum serve --bind HOST:PORT
--seat SPEC` serves this protocol with any seat `verum match` accepts (`engine[...]` by default,
`gtp:<command>` puts a GTP engine such as Edax behind it), and every client can seat any server
that speaks it as a remote seat. The Rust types are in
[`crates/verum-protocol`](../crates/verum-protocol/src/lib.rs).

## Health check

```json
{ "type": "ping" }
```

```json
{ "type": "pong", "protocol": "open-othello-ws/1" }
```

## Move request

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
  "moves": [],
  "budget": { "max_time_ms": 400, "analyze_all_moves": true }
}
```

- `board`: 8 rows of 8 cells, `0` empty, `1` black, `-1` white; `board[0][0]` is a1 and
  `board[7][7]` is h8 (row = rank − 1, column = file).
- `turn`: `"black"` or `"white"`.
- `legal_moves`: squares `"a1"`…`"h8"`, or `["pass"]` when the side to move must pass. Informative;
  the server derives legality from the board.
- `moves` (optional): the moves from the initial position that led to `board`, present when the
  game began there. Seats that keep their own game (a GTP process) need it; the engine reads the
  board alone.
- `budget` (optional): any of `max_time_ms`, `max_nodes`, `max_depth`; `analyze_all_moves`
  (default `true`) asks for a score per legal move. Without a budget the server's seat plays at
  its own pace (`engine` alone: level 21). The budget is the only control: there is no endgame
  switch, and a score becomes exact when the search reaches every terminal.

## Reply

```json
{
  "type": "move",
  "id": "req-42",
  "move": "d3",
  "row": 2,
  "col": 3,
  "score": 100,
  "certainty": "heuristic",
  "depth": 11,
  "nodes": 684210,
  "elapsed_ms": 389.4,
  "pv": ["d3", "c3", "c4"],
  "move_evals": [
    { "move": "d3", "row": 2, "col": 3, "score": 100, "certainty": "heuristic" }
  ]
}
```

- `score`: the final disc difference expected for `turn`, in centi-discs (`100` = one disc,
  range −6400…+6400).
- `certainty`: `"exact"` when the score is proved, otherwise `"heuristic"`.
- Only `type` and `move` are required; every other field may be left out. `row` and `col` are
  absent for a pass.

Errors (bad JSON, a malformed board, a terminal position):

```json
{ "type": "error", "id": "req-42", "message": "position is already terminal" }
```

## A complete opponent

Any language that can read JSON can play. This Python server plays the first legal move:

```python
# uv run --with websockets python player.py   (then seat ws://127.0.0.1:9002)
import asyncio, json, websockets

async def handle(ws):
    async for raw in ws:
        msg = json.loads(raw)
        if msg["type"] == "ping":
            reply = {"type": "pong", "protocol": "open-othello-ws/1"}
        else:
            reply = {"type": "move", "id": msg.get("id", ""), "move": msg["legal_moves"][0]}
        await ws.send(json.dumps(reply))

async def main():
    async with websockets.serve(handle, "127.0.0.1", 9002):
        await asyncio.Future()

asyncio.run(main())
```
