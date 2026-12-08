# Binary Weights Contract (`weights.bin` · `AOTH` v1)

Offline GPU training (`train/`) compiles learned parameters into a compact, self-describing,
little-endian binary pack consumed directly by pure Rust across Native CLI, WebSocket servers,
and Browser WASM with zero Python or ONNX Runtime dependencies.

## Common Header (8 bytes)

| Offset | Type | Meaning |
| :--- | :--- | :--- |
| `0..4` | `[u8; 4]` | Magic bytes: `"AOTH"` |
| `4..6` | `u16` | Format version: `1` |
| `6..8` | `u16` | Payload kind: `2 = ResNetV1`, `3 = PatternV2`, `4 = PatternNnueV3`, `5 = PatternNnueV4` |

## Kind 2: `ResNetV1` (Compact BatchNorm-Folded SE-ResNet Policy + Value)

- `channels: u16`, `num_blocks: u16`, `se_channels: u16`, `reserved: u16`
- Stem `Conv2d(3 -> C, 3x3)` folded weights & bias (`f32`)
- `num_blocks` SE-ResBlocks: `conv1`, `conv2`, `se_fc1(C -> C_se)`, `se_fc2(C_se -> C)`
- Policy Head: `Conv1x1(C -> 2)` + `Linear(128 -> 65)`
- Value Head: `Conv1x1(C -> 1)` + `Linear(64 -> 64)` + `Linear(64 -> 1)` → `6400 * tanh(x)`

## Kind 3: `PatternV2` (Parity-Stratified 30-Stage $D_4$ Pattern GMRF + MPC)

- `num_stages: u32` — `30` parity-stratified stages (`stage = 2 * (ply / 4) + (ply & 1)` so even and odd plies never mix!)
- `packed_stride: u32` — `143,588` lossless canonical $D_4$-mirror packed parameters per stage (`143,523` canonical pattern reps + `64` nonlinear mobility bins + `1` stage bias; unpacks to `265,671` entries/stage)
- `mpc_len: u32` — number of calibrated Multi-ProbCut entries (`840` rules covering `30 stages × depths 4..31`)
- `weights_packed: [i16; num_stages * packed_stride]` — fixed-point centi-discs (`100 = 1.00 disc`)
- `mpc_entries: [(stage: u8, deep_depth: u8, shallow_depth: u8, pad: u8, a: f32, b: f32, sigma: f32); mpc_len]`

12 pattern families (50 board instances covering every square under exact $D_4$ symmetry):
`edge_2x` ($3^{10}$), `corner_3x3` ($3^9$), `corner_2x5` ($3^{10}$), `edge_2x4` ($3^8$), `hv2`/`hv3`/`hv4` ($3^8$), `diag8` ($3^8$), `diag7..diag4` ($3^7..3^4$), plus 64-bin nonlinear `(my_mob, opp_mob)` lookup table.

## Kind 4: `PatternNnueV3` (Linear GMRF + Quantized `int8/int16` SCReLU Othello-NNUE Residual)

Extends `PatternV2` with an integer-exact, overflow-proof 1-layer SCReLU residual network whose SIMD AVX2 and portable WASM scalar kernels agree bit-for-bit:

- Header extension at offset `20..24`: `hidden: u32` (`32` or `64`; `64` = 1× 64B CPU cache line per pattern row)
- `weights_packed` + `mpc_entries` (identical layout to `PatternV2`)
- `emb_packed: [i8; (packed_stride - 1) * hidden]` — stage-shared canonical feature embeddings (`scale = 64`, `[-127, 127]`)
- `st_bias: [i16; num_stages * hidden]` — per-stage hidden layer biases (`scale = 64`)
- `out_w: [i16; num_stages * hidden]` — per-stage SCReLU output weights (`scale = 400`)
- `out_b: [i16; num_stages]` — per-stage output biases (centi-discs)

### Exact Integer Evaluation Formula

$$\mathbf{h} = \mathbf{b}_{\text{stage}} + \sum_{i=0}^{49} \mathbf{E}[\text{idx}_i] + \mathbf{E}_{\text{mob}}[\text{my\_mob}] + \mathbf{E}_{\text{mob}}[32 + \text{opp\_mob}]$$

$$r_{\text{nnue}} = \left(\left(\sum_{j=0}^{H-1} \operatorname{clamp}(h_j, 0, 127)^2 \cdot w_{\text{stage}, j}\right) \gg 16\right) + b_{\text{out,stage}}$$

$$V(s) = \operatorname{quantize}_{100}\!\left(V_{\text{linear}}(\text{stage}, s) + r_{\text{nnue}}\right)$$

Total disk footprint: **`12.6 MiB` (`H=32`)** or **`17.0 MiB` (`H=64`, default `weights/pattern.bin`)** — loaded directly by Native CLI, WebSocket server, and Browser WASM Worker.

## Kind 5: `PatternNnueV4` (`SCReLU-Skip + 2-Layer vpmaddubsw` `64 -> 16 -> 1`)

Strict mathematical superset of `PatternNnueV3` (`l2_out_w = 0` is bit-for-bit identical to `PatternNnueV3`), adding a 32.6 KiB L1-resident per-stage cross-channel hidden layer accelerated via 4-row batched AVX2 `vpmaddubsw`:

- Header extension: `hidden: u32 = 64` (`20..24`), `l2_dim: u32 = 16` (`24..28`)
- `weights_packed` + `mpc_entries` + `emb_packed` + `st_bias` + `out_w` + `out_b` (identical to `PatternNnueV3`)
- `l2_w: [i8; num_stages * 16 * 64]` — strictly clamped to `[-127, 127]` (`scale = 32`), guaranteeing max adjacent pair sum `127 * 127 * 2 = 32,258 <= 32,767` so `_mm256_maddubs_epi16` never saturates and matches portable scalar WASM bit-for-bit
- `l2_b: [i16; num_stages * 16]` (`scale = 128`)
- `l2_out_w: [i16; num_stages * 16]` (`scale = 3200`)

$$z_{2,m} = \operatorname{clamp}\!\left(\left(\left(\sum_{k=0}^{63} \operatorname{clamp}(h_k, 0, 127) \cdot W^{(2)}_{\text{stage},m,k}\right) \gg 4\right) + b^{(2)}_{\text{stage},m},\; 0,\; 127\right)$$

$$r_{\text{nnue}} = r_{\text{SCReLU}} + \left(\left(\sum_{m=0}^{15} z_{2,m} \cdot w^{(2)}_{\text{stage},m}\right) \gg 12\right) + b_{\text{out,stage}}$$
