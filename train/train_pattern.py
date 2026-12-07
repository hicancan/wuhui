"""GPU training for Multi-Stage D4-Symmetric Pattern Network + Multi-ProbCut calibration.

Exports exact `weights.bin` (`AOTH` v1, kind=1 PatternV1) consumed directly by pure Rust
in both Native CLI/WebSocket and Browser WASM (zero runtime Python/ONNX deps).
"""

from __future__ import annotations

import argparse
import csv
import math
import struct
import time
from pathlib import Path

import numpy as np
import torch
import torch.nn as nn

NUM_STAGES = 12

# Exact match with crates/othello/src/pattern.rs
PATTERN_SPECS = [
    ("edge_2x",    [0, 1, 2, 3, 4, 5, 6, 7, 9, 14], [0, 2, 4, 5],             59_049),
    ("corner_3x3", [0, 1, 2, 8, 9, 10, 16, 17, 18], [0, 1, 2, 3],             19_683),
    ("corner_2x5", [0, 1, 2, 3, 4, 8, 9, 10, 11, 12], [0, 1, 2, 3, 4, 5, 6, 7], 59_049),
    ("hv2",        [8, 9, 10, 11, 12, 13, 14, 15],  [0, 2, 4, 5],              6_561),
    ("hv3",        [16, 17, 18, 19, 20, 21, 22, 23],[0, 2, 4, 5],              6_561),
    ("hv4",        [24, 25, 26, 27, 28, 29, 30, 31],[0, 2, 4, 5],              6_561),
    ("diag8",      [0, 9, 18, 27, 36, 45, 54, 63],  [0, 1],                    6_561),
    ("diag7",      [1, 10, 19, 28, 37, 46, 55],     [0, 1, 2, 3],              2_187),
    ("diag6",      [2, 11, 20, 29, 38, 47],         [0, 1, 2, 3],                729),
    ("diag5",      [3, 12, 21, 30, 39],             [0, 1, 2, 3],                243),
    ("diag4",      [4, 13, 22, 31],                 [0, 1, 2, 3],                 81),
]

PATTERN_TABLE_STRIDE = sum(s[3] for s in PATTERN_SPECS)  # 167,265
STAGE_STRIDE = PATTERN_TABLE_STRIDE + 2                  # + bias + mobility_weight
TOTAL_WEIGHTS = STAGE_STRIDE * NUM_STAGES

RECORD_DTYPE = np.dtype([
    ("me", "<u8"),
    ("opp", "<u8"),
    ("ply", "u1"),
    ("best_move", "u1"),
    ("exact", "u1"),
    ("pad", "u1"),
    ("search_score", "<i2"),
    ("outcome", "<i2"),
])


def transform_sq(sq: int, sym: int) -> int:
    r = sq >> 3
    c = sq & 7
    if sym & 1:
        c = 7 - c
    if sym & 2:
        r = 7 - r
    if sym & 4:
        r, c = c, r
    return (r << 3) | c


def build_instances():
    """Return list of (offset, cells_list) for all 46 instances, matching Rust verbatim."""
    insts = []
    offset = 0
    for _name, base_cells, syms, size in PATTERN_SPECS:
        for sym in syms:
            cells = [transform_sq(c, sym) for c in base_cells]
            insts.append((offset, cells))
        offset += size
    assert offset == PATTERN_TABLE_STRIDE
    assert len(insts) == 46
    return insts


def build_mirror_permutation() -> np.ndarray:
    """Build exact reflection-symmetry index mapping inside each palindromic pattern table."""
    # Internal mirror permutations for each pattern's base_cells
    # (maps base_cells[i] -> mirrored position inside the SAME pattern)
    mirror_maps = {
        "edge_2x":    [7, 6, 5, 4, 3, 2, 1, 0, 9, 8],
        "corner_3x3": [0, 3, 6, 1, 4, 7, 2, 5, 8],
        "corner_2x5": None,  # already covers all 8 D4 symmetries!
        "hv2":        [7, 6, 5, 4, 3, 2, 1, 0],
        "hv3":        [7, 6, 5, 4, 3, 2, 1, 0],
        "hv4":        [7, 6, 5, 4, 3, 2, 1, 0],
        "diag8":      [7, 6, 5, 4, 3, 2, 1, 0],
        "diag7":      [6, 5, 4, 3, 2, 1, 0],
        "diag6":      [5, 4, 3, 2, 1, 0],
        "diag5":      [4, 3, 2, 1, 0],
        "diag4":      [3, 2, 1, 0],
    }
    perm = np.arange(PATTERN_TABLE_STRIDE, dtype=np.int64)
    offset = 0
    for name, base_cells, _syms, size in PATTERN_SPECS:
        m = mirror_maps[name]
        if m is not None:
            k = len(base_cells)
            idx = np.arange(size, dtype=np.int64)
            digits = np.zeros((size, k), dtype=np.int64)
            rem = idx.copy()
            for j in range(k - 1, -1, -1):
                digits[:, j] = rem % 3
                rem //= 3
            mir_idx = np.zeros(size, dtype=np.int64)
            for j in range(k):
                mir_idx = mir_idx * 3 + digits[:, m[j]]
            perm[offset : offset + size] = offset + mir_idx
        offset += size
    return perm


def bitboard_legal_count_np(me: np.ndarray, opp: np.ndarray) -> np.ndarray:
    """Vectorized Kogge-Stone legal move count in NumPy (uint64)."""
    NOT_A = np.uint64(0xFEFEFEFEFEFEFEFE)
    NOT_H = np.uint64(0x7F7F7F7F7F7F7F7F)
    empty = ~(me | opp)
    opp_h = opp & np.uint64(0x7E7E7E7E7E7E7E7E)
    opp_v = opp & np.uint64(0x00FFFFFFFFFFFF00)
    opp_d = opp & np.uint64(0x007E7E7E7E7E7E00)

    moves = np.zeros_like(me)

    def flood(start, mask, shift, left: bool, post_mask):
        t = mask & ((start << shift) if left else (start >> shift))
        for _ in range(5):
            t |= mask & ((t << shift) if left else (t >> shift))
        return empty & (((t << shift) if left else (t >> shift)) & post_mask)

    ALL = np.uint64(0xFFFFFFFFFFFFFFFF)
    moves |= flood(me & NOT_H, opp_h, np.uint64(1), True, NOT_A)
    moves |= flood(me & NOT_A, opp_h, np.uint64(1), False, NOT_H)
    moves |= flood(me, opp_v, np.uint64(8), True, ALL)
    moves |= flood(me, opp_v, np.uint64(8), False, ALL)
    moves |= flood(me & NOT_H, opp_d, np.uint64(9), True, NOT_A)
    moves |= flood(me & NOT_A, opp_d, np.uint64(9), False, NOT_H)
    moves |= flood(me & NOT_A, opp_d, np.uint64(7), True, NOT_H)
    moves |= flood(me & NOT_H, opp_d, np.uint64(7), False, NOT_A)

    # Fast vectorized popcount via uint8 lookup table
    lut = np.array([bin(i).count("1") for i in range(256)], dtype=np.int16)
    bytes_view = moves.view(np.uint8).reshape(-1, 8)
    return lut[bytes_view].sum(axis=1, dtype=np.int16)


def extract_features_chunk(me: np.ndarray, opp: np.ndarray, ply: np.ndarray, insts):
    """Extract (N, 46) global feature indices into [0 .. TOTAL_WEIGHTS) and mobility diff."""
    n = len(me)
    stages = np.minimum(ply.astype(np.int64) // 5, NUM_STAGES - 1)
    stage_base = stages * STAGE_STRIDE  # (N,)

    # Unpack 64 squares as 0=empty, 1=me, 2=opp -> shape (N, 64) uint8
    # Fast bit extraction per square
    sq_vals = np.empty((n, 64), dtype=np.uint8)
    for sq in range(64):
        shift = np.uint64(sq)
        sq_vals[:, sq] = ((me >> shift) & np.uint64(1)).astype(np.uint8) + (
            ((opp >> shift) & np.uint64(1)).astype(np.uint8) << 1
        )

    feats = np.empty((n, len(insts)), dtype=np.int32)
    for i, (offset, cells) in enumerate(insts):
        idx = np.zeros(n, dtype=np.int32)
        for c in cells:
            idx = idx * 3 + sq_vals[:, c]
        feats[:, i] = stage_base + offset + idx

    mob_diff = (bitboard_legal_count_np(me, opp) - bitboard_legal_count_np(opp, me)).astype(np.float32)
    return feats, stages.astype(np.int32), mob_diff


def fit_mpc_csv(csv_path: Path) -> list[tuple[int, int, int, float, float, float]]:
    """Fit linear regression `deep = a * shallow + b + N(0, sigma)` per (stage, deep_depth)."""
    buckets: dict[tuple[int, int, int], list[tuple[float, float]]] = {}
    with csv_path.open("r", encoding="utf-8") as f:
        reader = csv.DictReader(f)
        for row in reader:
            st = int(row["stage"])
            dd = int(row["deep_depth"])
            sd = int(row["shallow_depth"])
            s_val = float(row["shallow_score"])
            d_val = float(row["deep_score"])
            buckets.setdefault((st, dd, sd), []).append((s_val, d_val))

    entries = []
    for (st, dd, sd), pts in sorted(buckets.items()):
        if len(pts) < 20:
            continue
        arr = np.array(pts, dtype=np.float64)
        x = arr[:, 0]
        y = arr[:, 1]
        vx = np.var(x)
        if vx < 1e-3:
            continue
        a = float(np.cov(x, y, ddof=0)[0, 1] / vx)
        a = max(0.5, min(1.5, a))
        b = float(np.mean(y) - a * np.mean(x))
        resid = y - (a * x + b)
        sigma = float(np.std(resid))
        sigma = max(120.0, min(1800.0, sigma))
        entries.append((st, dd, sd, a, b, sigma))
    return entries


def export_pattern_bin(
    out_path: Path,
    weights_f32: np.ndarray,
    bias_f32: np.ndarray,
    mob_f32: np.ndarray,
    mpc_entries: list[tuple[int, int, int, float, float, float]],
) -> None:
    """Symmetrize internal mirrors, quantize to i16 centi-discs, and write `AOTH` PatternV1."""
    mirror_perm = build_mirror_permutation()
    full_i16 = np.zeros(TOTAL_WEIGHTS, dtype="<i2")

    for st in range(NUM_STAGES):
        s_off = st * STAGE_STRIDE
        w_slice = weights_f32[s_off : s_off + PATTERN_TABLE_STRIDE].copy()
        # Enforce exact internal mirror symmetry (guarantees 100% D4 equivariance!)
        w_sym = 0.5 * (w_slice + w_slice[mirror_perm])
        full_i16[s_off : s_off + PATTERN_TABLE_STRIDE] = np.clip(
            np.round(w_sym * 100.0), -12000, 12000
        ).astype("<i2")
        full_i16[s_off + PATTERN_TABLE_STRIDE] = int(np.clip(round(float(bias_f32[st]) * 100.0), -12000, 12000))
        full_i16[s_off + PATTERN_TABLE_STRIDE + 1] = int(np.clip(round(float(mob_f32[st]) * 100.0), -1000, 1000))

    out_path.parent.mkdir(parents=True, exist_ok=True)
    with out_path.open("wb") as f:
        f.write(b"AOTH")
        f.write(struct.pack("<HHII", 1, 1, TOTAL_WEIGHTS, len(mpc_entries)))
        f.write(full_i16.tobytes())
        for st, dd, sd, a, b, sigma in mpc_entries:
            f.write(struct.pack("<BBBBfff", st, dd, sd, 0, a, b, sigma))
    print(f"Exported PatternV1 weights -> {out_path} ({out_path.stat().st_size / 1024:.1f} KiB, {len(mpc_entries)} MPC rules)")


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--data", nargs="+", required=True, help="One or more binary selfplay data files")
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--epochs", type=int, default=18)
    ap.add_argument("--batch-size", type=int, default=8192)
    ap.add_argument("--lr", type=float, default=0.025)
    ap.add_argument("--weight-decay", type=float, default=2e-4)
    ap.add_argument("--mpc-csv", type=Path, default=None)
    ap.add_argument("--init-weights", type=Path, default=None)
    args = ap.parse_args()

    t0 = time.time()
    chunks = [np.fromfile(p, dtype=RECORD_DTYPE) for p in args.data]
    raw = np.concatenate(chunks)
    print(f"Loaded {len(raw):,} positions from {len(args.data)} file(s)")

    # Blend search score & true outcome (exact endgames use 100% exact score)
    search_discs = raw["search_score"].astype(np.float32) / 100.0
    outcome_discs = raw["outcome"].astype(np.float32) / 100.0
    is_exact = raw["exact"].astype(np.float32)
    targets = is_exact * search_discs + (1.0 - is_exact) * (0.72 * search_discs + 0.28 * outcome_discs)

    insts = build_instances()
    print("Extracting 46 D4-symmetric pattern indices...")
    feats, stages, mob_diff = extract_features_chunk(raw["me"], raw["opp"], raw["ply"], insts)

    # Train/val split (95% / 5%)
    rng = np.random.default_rng(2026)
    perm = rng.permutation(len(raw))
    val_n = max(4096, len(raw) // 20)
    val_idx = perm[:val_n]
    tr_idx = perm[val_n:]

    device = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    print(f"Training on {device} | train={len(tr_idx):,} val={len(val_idx):,} | weights={TOTAL_WEIGHTS:,}")

    emb = nn.EmbeddingBag(TOTAL_WEIGHTS, 1, mode="sum", sparse=False).to(device)
    nn.init.zeros_(emb.weight)
    bias = nn.Parameter(torch.zeros(NUM_STAGES, device=device))
    mob_w = nn.Parameter(torch.full((NUM_STAGES,), 0.8, device=device))

    if args.init_weights and args.init_weights.exists():
        raw_w = args.init_weights.read_bytes()
        w_arr = np.frombuffer(raw_w[16 : 16 + TOTAL_WEIGHTS * 2], dtype="<i2").astype(np.float32) / 100.0
        with torch.no_grad():
            emb.weight[:, 0].copy_(torch.from_numpy(w_arr).to(device))
            for st in range(NUM_STAGES):
                bias[st] = float(w_arr[st * STAGE_STRIDE + PATTERN_TABLE_STRIDE])
                mob_w[st] = float(w_arr[st * STAGE_STRIDE + PATTERN_TABLE_STRIDE + 1])
        print(f"Warm-started from {args.init_weights}")

    tr_feats = torch.from_numpy(feats[tr_idx]).to(device)
    tr_stages = torch.from_numpy(stages[tr_idx]).long().to(device)
    tr_mob = torch.from_numpy(mob_diff[tr_idx]).to(device)
    tr_y = torch.from_numpy(targets[tr_idx]).to(device)

    val_feats = torch.from_numpy(feats[val_idx]).to(device)
    val_stages = torch.from_numpy(stages[val_idx]).long().to(device)
    val_mob = torch.from_numpy(mob_diff[val_idx]).to(device)
    val_y = torch.from_numpy(targets[val_idx]).to(device)

    opt = torch.optim.AdamW(
        [
            {"params": [emb.weight], "lr": args.lr, "weight_decay": args.weight_decay},
            {"params": [bias, mob_w], "lr": args.lr * 0.5, "weight_decay": 0.0},
        ]
    )
    sched = torch.optim.lr_scheduler.CosineAnnealingLR(opt, T_max=args.epochs, eta_min=args.lr * 0.05)

    mirror_perm_t = torch.from_numpy(build_mirror_permutation()).to(device)
    n_tr = len(tr_idx)
    bs = args.batch_size

    for ep in range(1, args.epochs + 1):
        order = torch.randperm(n_tr, device=device)
        tr_loss_sum = 0.0
        steps = 0
        for start in range(0, n_tr, bs):
            b = order[start : start + bs]
            pred = emb(tr_feats[b]).squeeze(-1) + bias[tr_stages[b]] + mob_w[tr_stages[b]] * tr_mob[b]
            loss = torch.nn.functional.smooth_l1_loss(pred, tr_y[b], beta=4.0)
            opt.zero_grad(set_to_none=True)
            loss.backward()
            opt.step()
            tr_loss_sum += float(loss.item())
            steps += 1
        sched.step()

        # Symmetrize weights every 3 epochs to accelerate mirror sharing
        if ep % 3 == 0:
            with torch.no_grad():
                w_flat = emb.weight[:, 0]
                for st in range(NUM_STAGES):
                    off = st * STAGE_STRIDE
                    sl = w_flat[off : off + PATTERN_TABLE_STRIDE]
                    w_flat[off : off + PATTERN_TABLE_STRIDE] = 0.5 * (sl + sl[mirror_perm_t])

        with torch.no_grad():
            v_pred = emb(val_feats).squeeze(-1) + bias[val_stages] + mob_w[val_stages] * val_mob
            v_mae = float((v_pred - val_y).abs().mean().item())
            v_rmse = math.sqrt(float(((v_pred - val_y) ** 2).mean().item()))
        if ep == 1 or ep % 3 == 0 or ep == args.epochs:
            print(f"Epoch {ep:02d}/{args.epochs} | train_huber={tr_loss_sum/steps:.3f} | val_MAE={v_mae:.2f} discs | val_RMSE={v_rmse:.2f} discs")

    mpc_entries = fit_mpc_csv(args.mpc_csv) if args.mpc_csv and args.mpc_csv.exists() else []
    export_pattern_bin(
        args.out,
        emb.weight[:, 0].detach().cpu().numpy(),
        bias.detach().cpu().numpy(),
        mob_w.detach().cpu().numpy(),
        mpc_entries,
    )
    print(f"Pattern training complete in {time.time() - t0:.1f}s")


if __name__ == "__main__":
    main()
