# Verum

Verum is an Othello (Reversi) engine. Every position has a true value V*, the final disc
difference under perfect play, fixed by the rules alone. Verum approximates V* under a compute
budget and plays by it. Its Chinese name, 无悔, comes from 落子无悔: a move without regret.

Regret is how both goals are measured. A move's regret is the value before it minus the value
after it, from the mover's side. Every game satisfies

    final margin = V*(start) + opponent's total regret − own total regret

and the initial position is a draw ([Takizawa 2023](https://arxiv.org/abs/2310.19387)), so
winning means making smaller errors. Verum's goals are to regret less than the strongest engines
at equal compute, and to drive its own regret toward zero.

![Playing Verum on the web, hints on: every legal square shows the final disc difference it leads to](README.assets/play.png)

## One game, one module each

- Before the first move the board needs **rules**: legal moves, flips, passes, the final score.
  [`board.rs`](crates/verum/src/board.rs), proved by Perft.
- A game is a **record**: a start position, the moves, and what each seat reported about them.
  A seat is a person, the engine, a WebSocket peer or a GTP process; the match owns the clocks.
  [`game.rs`](crates/verum/src/game.rs) holds the record, its `.games` file format, the referee
  and the color-swapped series that compares two seats.
- Mid-game the engine **guesses** V* with a learned model and **refines** the guess by search.
  Search keeps an interval around V*: the model gives a point estimate, stable discs give sound
  bounds, Multi-ProbCut gives probable ones. [`model/`](crates/verum/src/model),
  [`search/`](crates/verum/src/search).
- Near the end the same search reaches every terminal and the interval closes: the value is
  exact. There is no endgame mode. The +64 wipeout proof is the same question asked about +64,
  exported as a certificate.
- The **engine** turns the clock into a budget and the budget into a move.
  [`engine.rs`](crates/verum/src/engine.rs).
- After the game, the **audit** gives each move's regret.
  [`audit.rs`](crates/verum/src/audit.rs).
- Games the engine plays against itself are its **training data**. [`train/`](train) fits the
  next model offline on a GPU, and the weights ([`weights/model.bin`](weights)) are compiled into
  the next binary: one engine version is one binary.

The kernel is one crate with no IO. [`verum-app`](crates/verum-app) is what every client calls:
a game's turns between seats (human, the engine at a level, a remote engine), series, views and
the engine on a background thread; the web reaches it through [`verum-wasm`](crates/verum-wasm)
([`web/`](web)), Android and Windows through UniFFI ([`android/kernel.ps1`](android/kernel.ps1),
[`windows/kernel.ps1`](windows/kernel.ps1)). The other hosts only translate:
[`verum-cli`](crates/verum-cli) (binary `verum`), [`verum-py`](crates/verum-py) for training,
and [`verum-protocol`](crates/verum-protocol), the WebSocket JSON contract in
[docs/protocol.md](docs/protocol.md). [`bench/`](bench) holds the frozen instruments.

## Run

```powershell
$env:RUSTFLAGS = '-C target-cpu=x86-64-v3'
cargo test --workspace --release
cargo build --release

# one thread, fixed depth: equal output, node counts included, means equal search
.\target\release\verum.exe search --file bench\mid.obf --depth 20
# exact solving with the answers checked (FFO #1-#59; the last few take hours on one thread)
.\target\release\verum.exe search --file bench\ffo.obf
# regret of every move in recorded games
.\target\release\verum.exe search --games games.games --depth 16
# 30 color-swapped XOT pairs against another engine, 15 s per game each
.\target\release\verum.exe match "engine[threads=1]" "gtp:edax.exe -gtp -n 1" --pairs 30 --time 15
# two versions of Verum: build each, seat each binary
.\target\release\verum.exe match "gtp:old\verum.exe gtp" "gtp:new\verum.exe gtp" --pairs 100 --time 15
# GTP for third-party referees; any seat behind WebSocket JSON for the clients
.\target\release\verum.exe gtp
.\target\release\verum.exe serve --bind 127.0.0.1:9001
.\target\release\verum.exe serve --bind 127.0.0.1:9002 --seat "gtp:edax.exe -gtp -n 1"
```

## Play

Verum plays in three clients with one look ([`design/`](design)) and one set of rules (the
kernel): the web at **https://verum.hicancan.top**, Android and Windows from
[the download page](https://verum.hicancan.top/download/). Each colour's seat holds a person, Verum
at one of five levels, or any engine that speaks [the protocol](docs/protocol.md) (for example
`verum serve --seat "gtp:edax.exe -gtp"`), so human-human, human-engine, engine-engine and series
between any two seats are the same screen.

```powershell
# web (no target-cpu flag for wasm)
wasm-pack build crates/verum-wasm --target web --out-dir ../../web/src/wasm-pkg --profile wasm-release
cd web; npm ci; npm run build          # dist/ is the site: app, /download/, /protocol/
# Android: kernel and Kotlin bindings, then Gradle (see android/README.md)
.\android\kernel.ps1; cd android; .\gradlew.bat :app:assembleRelease
# Windows: kernel and C# bindings, then publish and pack (see windows/README.md)
.\windows\kernel.ps1; cd windows; dotnet publish -c Release -r win-x64 -o $pub; .\pack.ps1 -PublishDir $pub -OutputDir $out
```

Training: self-play is a match of two exploring engine seats (`engine[...,eps=0.1]`) with
`--record`, Multi-ProbCut samples come from `verum search --games X --calibrate N --out Y`, and
`train/train.py` fits the next `weights/model.bin`. The current model was fitted with

```powershell
cd train
$env:RUSTFLAGS = '-C target-cpu=x86-64-v3'   # uv sync builds the kernel bindings (crates/verum-py)
uv sync
.\.venv\Scripts\python.exe train.py --out ..\weights\model.bin --iters 150 --nnue-epochs 10 `
  --mpc-csv data\mpc_v12.csv --data data\gen6a_d12_pv.games data\gen6b_d12_div.games `
  data\gen7a_d12_pv.games data\gen7b_d12_div.games data\gen11a_d12_pv.games data\gen11b_d12_div.games `
  data\gen12a_nnue_pv.games data\gen12b_nnue_div.games data\gen13a_nnue_pv.games data\gen13b_nnue_div.games
```

Measured results are in [docs/results.md](docs/results.md); refuted ideas and their evidence are
in [docs/refuted.md](docs/refuted.md). Source is under the [AGPL-3.0](LICENSE).
