# `open-othello-ws/2`

用 `wuhui serve --bind 127.0.0.1:9001` 启动无悔，在棋手选择里填入 `ws://127.0.0.1:9001`。要让支持 GTP 的程序接手，可在命令后加 `--seat "gtp:edax.exe -gtp -n 1"`。网页从 HTTPS 打开时，远程服务请用 `wss://`。

双方通过 WebSocket 收发 JSON 文本。每条连接同时只接受一次思考请求。搜索中仍可发 `ping`，重复发送 `think` 会收到错误。断开连接会取消正在进行的搜索。

## 确认连接

客户端选用远程棋手时先发出下面的消息。收到与本文版本相符的答复后，才保存地址、换人。改选别的棋手或关闭选择框，尚未返回的答复即失效。

```json
{ "type": "ping" }
```

```json
{ "type": "pong", "protocol": "open-othello-ws/2" }
```

## 请求落子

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

- `id` 为本次请求的非空字符串标识。答复须原样带回。
- `board` 从上到下共八行，每行从左到右八格。左上角是 a1，右下角是 h8。`0` 为空格，`1` 为黑，`-1` 为白。
- `turn` 表示轮到哪方，只能是 `"black"` 或 `"white"`。
- `legal_moves` 列出所有合法落点，每个小写坐标出现一次，顺序任意。只有当前一方无处可下时填 `["pass"]`。若双方都不能下，棋已结束，不应再请求落子。服务端会根据棋盘和行棋方核对这份列表。
- `moves` 逐手记录从标准初盘到此处的走法，包含停手。标准初盘填 `[]`，单独摆出的棋图省去此项。提供棋谱时，重放得到的棋盘和行棋方必须吻合。只有同一连接、同一方、棋谱延续了上次答复时，无悔才沿用前次搜索表。外接 GTP 棋手必须提供棋谱。

## 限制用量

省略 `budget` 时，按棋手自身的设定思考。默认的本地棋手在没有时限时使用 21 级。有 `budget` 时，下列三项须选一项，取正整数。空对象、未知字段、多种限制并列都会被拒绝。

| 字段 | 范围 | 含义 |
| --- | --- | --- |
| `max_time_ms` | 1 至 4,294,967,295 | 经过的毫秒数 |
| `max_nodes` | 1 至 2⁶⁴ − 1 | 所有搜索线程合计的节点数 |
| `max_depth` | 1 至 64 | 一条变化中的落子数，停手不计 |

时限是上限。例如，`--seat "engine[level=1]"` 可能只看几个节点便回棋，即使还剩很多时间。默认棋手会按给定时间思考。直接指定手数或节点数时，以该项替代棋手原有的工作量，不再另加时限。外接 GTP 棋手只接受时间限制。

`budget` 内还可指定 `analyze_all_moves`，默认 `true`。开启后，本地引擎会在同一份额度内比较其他走法。额度用尽时，部分走法可能还没有结果。

## 返回走法

```json
{
  "type": "move",
  "id": "req-42",
  "move": "d3",
  "score": 100,
  "certainty": "heuristic",
  "depth": 11,
  "nodes": 684210,
  "elapsed_ms": 389.4,
  "pv": ["d3", "c3", "c4"],
  "move_evals": [
    { "move": "d3", "score": 100, "depth": 11, "interval": { "lower": -6400, "upper": 6400 } }
  ]
}
```

最短答复只需 `type`、`id`、`move` 三项。标识缺失或已过期，棋子就不会落下。要附上分析，可按下面的约定填写。

- `score` 表示当前局面的终局子差，从行棋方看，正数代表领先。单位为百分之一子，范围是 −6400 到 +6400。默认 `certainty` 为 `"heuristic"`。能确定结果时填 `"exact"`，并给出可被 200 整除的分数，因为终局把余下空格计给胜方。复盘会另行求证，保留棋手当时的判断供对照。
- `depth` 是完整搜完的最深一轮。为 0 时还没有完成一轮。未完成的搜索也可能给出界，或帮助选出走法。还可附上节点数 `nodes`、毫秒数 `elapsed_ms` 和后续走法 `pv`。
- `move_evals` 中每个落点至多出现一次。每项的 `interval` 是该手能得到的子差的闭区间，单位与视角同上。端点均须在 −6400 到 +6400 之间，且可被 200 整除。有估分时须落在区间内。两端相等表示已确定，分数必须与端点相同。只有界时把 `score` 写成 `null`。一无所知的走法直接省略。
- 每项估分带自己的 `depth`，表示这次推演设定的落子数，包含候选手，停手不计。只有界或已确定时省略该字段或填 `null`。不同候选可能看到不同手数。即使其中一项的估分更高，实际落子仍以 `move` 为准。

例如，`{"move":"h5","score":null,"interval":{"lower":-6400,"upper":400}}` 只说明最多能赢四子，仍可能输六子。若进一步算明 H5 确实输六子，再把分数和两个端点都写成 −600。

## 无效请求

例如，向已结束的棋局请求落子时，服务端会返回下面的消息。

```json
{ "type": "error", "id": "req-42", "message": "position is already terminal" }
```

## 接入自己的棋手

下面的 Python 程序每次都下在第一个合法位置。保存成 `player.py`，用 `uv run --with websockets python player.py` 启动，再在无悔中连接 `ws://127.0.0.1:9002` 即可对局。

```python
import asyncio, json, websockets

async def handle(ws):
    async for raw in ws:
        msg = json.loads(raw)
        if msg["type"] == "ping":
            reply = {"type": "pong", "protocol": "open-othello-ws/2"}
        else:
            reply = {"type": "move", "id": msg["id"], "move": msg["legal_moves"][0]}
        await ws.send(json.dumps(reply))

async def main():
    async with websockets.serve(handle, "127.0.0.1", 9002):
        await asyncio.Future()

asyncio.run(main())
```
