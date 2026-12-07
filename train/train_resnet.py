"""GPU training for compact SE-ResNet Policy+Value network (Liskowski 2018+ / AlphaZero).

Folds BatchNorm into Conv2d weights and exports `weights.bin` (`AOTH` v1, kind=2 ResNetV1)
for pure-Rust zero-dependency Native & Browser WASM inference.
"""

from __future__ import annotations

import argparse
import math
import struct
import time
from pathlib import Path

import numpy as np
import torch
import torch.nn as nn
import torch.nn.functional as F

from train_pattern import RECORD_DTYPE, transform_sq


def legal_mask_np(me: np.ndarray, opp: np.ndarray) -> np.ndarray:
    NOT_A = np.uint64(0xFEFEFEFEFEFEFEFE)
    NOT_H = np.uint64(0x7F7F7F7F7F7F7F7F)
    ALL = np.uint64(0xFFFFFFFFFFFFFFFF)
    empty = ~(me | opp)
    opp_h = opp & np.uint64(0x7E7E7E7E7E7E7E7E)
    opp_v = opp & np.uint64(0x00FFFFFFFFFFFF00)
    opp_d = opp & np.uint64(0x007E7E7E7E7E7E00)

    def flood(start, mask, shift, left: bool, post_mask):
        t = mask & ((start << shift) if left else (start >> shift))
        for _ in range(5):
            t |= mask & ((t << shift) if left else (t >> shift))
        return empty & (((t << shift) if left else (t >> shift)) & post_mask)

    m = np.zeros_like(me)
    m |= flood(me & NOT_H, opp_h, np.uint64(1), True, NOT_A)
    m |= flood(me & NOT_A, opp_h, np.uint64(1), False, NOT_H)
    m |= flood(me, opp_v, np.uint64(8), True, ALL)
    m |= flood(me, opp_v, np.uint64(8), False, ALL)
    m |= flood(me & NOT_H, opp_d, np.uint64(9), True, NOT_A)
    m |= flood(me & NOT_A, opp_d, np.uint64(9), False, NOT_H)
    m |= flood(me & NOT_A, opp_d, np.uint64(7), True, NOT_H)
    m |= flood(me & NOT_H, opp_d, np.uint64(7), False, NOT_A)
    return m


def unpack_planes(me: np.ndarray, opp: np.ndarray, legal: np.ndarray) -> np.ndarray:
    """Unpack uint64 bitboards to float32 (N, 3, 8, 8)."""
    n = len(me)
    out = np.empty((n, 3, 64), dtype=np.float32)
    for sq in range(64):
        sh = np.uint64(sq)
        out[:, 0, sq] = ((me >> sh) & np.uint64(1)).astype(np.float32)
        out[:, 1, sq] = ((opp >> sh) & np.uint64(1)).astype(np.float32)
        out[:, 2, sq] = ((legal >> sh) & np.uint64(1)).astype(np.float32)
    return out.reshape(n, 3, 8, 8)


class SeResBlock(nn.Module):
    def __init__(self, channels: int, se_channels: int):
        super().__init__()
        self.conv1 = nn.Conv2d(channels, channels, 3, padding=1, bias=False)
        self.bn1 = nn.BatchNorm2d(channels)
        self.conv2 = nn.Conv2d(channels, channels, 3, padding=1, bias=False)
        self.bn2 = nn.BatchNorm2d(channels)
        self.se_fc1 = nn.Linear(channels, se_channels)
        self.se_fc2 = nn.Linear(se_channels, channels)

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        h = F.relu(self.bn1(self.conv1(x)))
        h = self.bn2(self.conv2(h))
        gap = h.mean(dim=(2, 3))
        gate = torch.sigmoid(self.se_fc2(F.relu(self.se_fc1(gap)))).unsqueeze(-1).unsqueeze(-1)
        return F.relu(x + h * gate)


class OthelloSeResNet(nn.Module):
    def __init__(self, channels: int = 48, num_blocks: int = 4, se_channels: int = 12):
        super().__init__()
        self.channels = channels
        self.num_blocks = num_blocks
        self.se_channels = se_channels

        self.stem_conv = nn.Conv2d(3, channels, 3, padding=1, bias=False)
        self.stem_bn = nn.BatchNorm2d(channels)
        self.blocks = nn.ModuleList([SeResBlock(channels, se_channels) for _ in range(num_blocks)])

        self.pol_conv = nn.Conv2d(channels, 2, 1, bias=False)
        self.pol_bn = nn.BatchNorm2d(2)
        self.pol_fc = nn.Linear(128, 65)

        self.val_conv = nn.Conv2d(channels, 1, 1, bias=False)
        self.val_bn = nn.BatchNorm2d(1)
        self.val_fc1 = nn.Linear(64, 64)
        self.val_fc2 = nn.Linear(64, 1)

    def forward(self, x: torch.Tensor) -> tuple[torch.Tensor, torch.Tensor]:
        h = F.relu(self.stem_bn(self.stem_conv(x)))
        for blk in self.blocks:
            h = blk(h)

        p = F.relu(self.pol_bn(self.pol_conv(h))).flatten(1)
        pol_logits = self.pol_fc(p)

        v = F.relu(self.val_bn(self.val_conv(h))).flatten(1)
        v = F.relu(self.val_fc1(v))
        val_discs = 64.0 * torch.tanh(self.val_fc2(v).squeeze(-1))
        return pol_logits, val_discs


def fold_conv_bn(conv: nn.Conv2d, bn: nn.BatchNorm2d) -> tuple[np.ndarray, np.ndarray]:
    w = conv.weight.detach().cpu().float()
    gamma = bn.weight.detach().cpu().float()
    beta = bn.bias.detach().cpu().float()
    mean = bn.running_mean.detach().cpu().float()
    var = bn.running_var.detach().cpu().float()
    scale = gamma / torch.sqrt(var + bn.eps)
    w_folded = w * scale.view(-1, 1, 1, 1)
    b_folded = beta - mean * scale
    return w_folded.numpy().astype("<f4"), b_folded.numpy().astype("<f4")


def export_resnet_bin(model: OthelloSeResNet, out_path: Path) -> None:
    model.eval()
    out_path.parent.mkdir(parents=True, exist_ok=True)
    with out_path.open("wb") as f:
        f.write(b"AOTH")
        f.write(struct.pack("<HHHHHH", 1, 2, model.channels, model.num_blocks, model.se_channels, 0))
        sw, sb = fold_conv_bn(model.stem_conv, model.stem_bn)
        f.write(sw.tobytes())
        f.write(sb.tobytes())
        for blk in model.blocks:
            w1, b1 = fold_conv_bn(blk.conv1, blk.bn1)
            w2, b2 = fold_conv_bn(blk.conv2, blk.bn2)
            f.write(w1.tobytes())
            f.write(b1.tobytes())
            f.write(w2.tobytes())
            f.write(b2.tobytes())
            f.write(blk.se_fc1.weight.detach().cpu().numpy().astype("<f4").tobytes())
            f.write(blk.se_fc1.bias.detach().cpu().numpy().astype("<f4").tobytes())
            f.write(blk.se_fc2.weight.detach().cpu().numpy().astype("<f4").tobytes())
            f.write(blk.se_fc2.bias.detach().cpu().numpy().astype("<f4").tobytes())
        pw, pb = fold_conv_bn(model.pol_conv, model.pol_bn)
        f.write(pw.reshape(2, model.channels).tobytes())
        f.write(pb.tobytes())
        f.write(model.pol_fc.weight.detach().cpu().numpy().astype("<f4").tobytes())
        f.write(model.pol_fc.bias.detach().cpu().numpy().astype("<f4").tobytes())
        vw, vb = fold_conv_bn(model.val_conv, model.val_bn)
        f.write(vw.reshape(model.channels).tobytes())
        f.write(vb.tobytes())
        f.write(model.val_fc1.weight.detach().cpu().numpy().astype("<f4").tobytes())
        f.write(model.val_fc1.bias.detach().cpu().numpy().astype("<f4").tobytes())
        f.write(model.val_fc2.weight.detach().cpu().numpy().reshape(64).astype("<f4").tobytes())
        f.write(struct.pack("<f", float(model.val_fc2.bias.detach().cpu().item())))
    print(f"Exported ResNetV1 weights -> {out_path} ({out_path.stat().st_size / 1024:.1f} KiB)")


def apply_d4_batch(x: torch.Tensor, mv: torch.Tensor, sym: int) -> tuple[torch.Tensor, torch.Tensor]:
    """Apply D4 symmetry `sym` (0..7) identically to (B, 3, 8, 8) and move indices (0..64)."""
    if sym & 1:
        x = torch.flip(x, dims=[3])
    if sym & 2:
        x = torch.flip(x, dims=[2])
    if sym & 4:
        x = x.transpose(2, 3)
    lut = torch.tensor([transform_sq(s, sym) if s < 64 else 64 for s in range(65)], device=mv.device, dtype=torch.long)
    return x, lut[mv]


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--data", nargs="+", required=True)
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--channels", type=int, default=48)
    ap.add_argument("--blocks", type=int, default=4)
    ap.add_argument("--epochs", type=int, default=20)
    ap.add_argument("--batch-size", type=int, default=2048)
    ap.add_argument("--lr", type=float, default=3e-3)
    args = ap.parse_args()

    t0 = time.time()
    raw = np.concatenate([np.fromfile(p, dtype=RECORD_DTYPE) for p in args.data])
    # Filter to valid moves (0..64)
    raw = raw[raw["best_move"] <= 64]
    print(f"Loaded {len(raw):,} samples for SE-ResNet({args.blocks}x{args.channels})")

    legal = legal_mask_np(raw["me"], raw["opp"])
    planes = unpack_planes(raw["me"], raw["opp"], legal)
    best_move = raw["best_move"].astype(np.int64)
    search_discs = raw["search_score"].astype(np.float32) / 100.0
    outcome_discs = raw["outcome"].astype(np.float32) / 100.0
    is_exact = raw["exact"].astype(np.float32)
    targets = is_exact * search_discs + (1.0 - is_exact) * (0.72 * search_discs + 0.28 * outcome_discs)

    rng = np.random.default_rng(2026)
    perm = rng.permutation(len(raw))
    val_n = max(4096, len(raw) // 20)
    val_idx, tr_idx = perm[:val_n], perm[val_n:]

    device = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    model = OthelloSeResNet(args.channels, args.blocks, max(8, args.channels // 4)).to(device)
    n_params = sum(p.numel() for p in model.parameters())
    print(f"Training SE-ResNet on {device} | params={n_params:,} | train={len(tr_idx):,} val={len(val_idx):,}")

    tr_x = torch.from_numpy(planes[tr_idx]).to(device)
    tr_m = torch.from_numpy(best_move[tr_idx]).to(device)
    tr_y = torch.from_numpy(targets[tr_idx]).to(device)

    val_x = torch.from_numpy(planes[val_idx]).to(device)
    val_m = torch.from_numpy(best_move[val_idx]).to(device)
    val_y = torch.from_numpy(targets[val_idx]).to(device)

    opt = torch.optim.AdamW(model.parameters(), lr=args.lr, weight_decay=1e-4)
    sched = torch.optim.lr_scheduler.CosineAnnealingLR(opt, T_max=args.epochs, eta_min=1e-4)
    scaler = torch.amp.GradScaler("cuda", enabled=(device.type == "cuda"))

    n_tr = len(tr_idx)
    bs = args.batch_size
    for ep in range(1, args.epochs + 1):
        model.train()
        order = torch.randperm(n_tr, device=device)
        for start in range(0, n_tr, bs):
            b = order[start : start + bs]
            sym = int(torch.randint(0, 8, (1,)).item())
            bx, bm = apply_d4_batch(tr_x[b], tr_m[b], sym)
            by = tr_y[b]
            opt.zero_grad(set_to_none=True)
            with torch.amp.autocast("cuda", enabled=(device.type == "cuda")):
                pol, val = model(bx)
                loss_p = F.cross_entropy(pol, bm)
                loss_v = F.smooth_l1_loss(val, by, beta=4.0) / 16.0
                loss = loss_p + loss_v
            scaler.scale(loss).backward()
            scaler.step(opt)
            scaler.update()
        sched.step()

        if ep == 1 or ep % 4 == 0 or ep == args.epochs:
            model.eval()
            with torch.no_grad():
                v_pol, v_val = model(val_x)
                acc = float((v_pol.argmax(dim=1) == val_m).float().mean().item())
                v_mae = float((v_val - val_y).abs().mean().item())
                v_rmse = math.sqrt(float(((v_val - val_y) ** 2).mean().item()))
            print(f"Epoch {ep:02d}/{args.epochs} | val_top1_acc={acc*100:.2f}% | val_MAE={v_mae:.2f} discs | val_RMSE={v_rmse:.2f} discs")

    export_resnet_bin(model, args.out)
    print(f"ResNet training complete in {time.time() - t0:.1f}s")


if __name__ == "__main__":
    main()
