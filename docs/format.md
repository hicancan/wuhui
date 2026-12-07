# Binary Weights Contract (`weights.bin` · `AOTH` v1)

Offline GPU training (`train/`) compiles learned parameters into a compact, self-describing,
little-endian binary pack consumed directly by pure Rust across Native CLI, WebSocket servers,
and Browser WASM with zero Python or ONNX Runtime dependencies.

## Common Header (8 bytes)

| Offset | Type | Meaning |
| :--- | :--- | :--- |
| `0..4` | `[u8; 4]` | Magic bytes: `"AOTH"` |
| `4..6` | `u16` | Format version: `1` |
| `6..8` | `u16` | Payload kind: `1 = PatternV1`, `2 = ResNetV1` |

## Kind 1: `PatternV1` (Multi-Stage $D_4$-Symmetric Pattern Network + MPC)

- `weights_len: u32` = `2,007,204` (`12 stages × (167,265 pattern entries + bias + mobility_weight)`)
- `mpc_len: u32` = number of calibrated Multi-ProbCut regression entries
- `weights: [i16; weights_len]` — fixed-point centi-discs (`100 = 1.00 disc`), mirror-symmetrized for exact $D_4$ equivariance
- `mpc_entries: [(stage: u8, deep_depth: u8, shallow_depth: u8, pad: u8, a: f32, b: f32, sigma: f32); mpc_len]`

11 pattern families per stage (46 board instances evaluated in ~120 ns):
`edge_2x` ($3^{10}$), `corner_3x3` ($3^9$), `corner_2x5` ($3^{10}$), `hv2`/`hv3`/`hv4` ($3^8$), `diag8` ($3^8$), `diag7..diag4` ($3^7..3^4$).

## Kind 2: `ResNetV1` (Compact BatchNorm-Folded SE-ResNet Policy + Value)

- `channels: u16`, `num_blocks: u16`, `se_channels: u16`, `reserved: u16`
- Stem `Conv2d(3 -> C, 3x3)` folded weights & bias (`f32`)
- `num_blocks` SE-ResBlocks: `conv1`, `conv2`, `se_fc1(C -> C_se)`, `se_fc2(C_se -> C)`
- Policy Head: `Conv1x1(C -> 2)` + `Linear(128 -> 65)`
- Value Head: `Conv1x1(C -> 1)` + `Linear(64 -> 64)` + `Linear(64 -> 1)` → `6400 * tanh(x)`
