"""Fit the Wuhui evaluation model to recorded games and write `model.bin`.

Everything about the game and the model comes from the kernel through `wuhui` (crates/wuhui-py):
the training positions of a `.games` file, the parameter classes active in each position (the
model file's own indexing), the model's shape and fixed point, and the only model-file writer.
This file only optimizes:

1. The linear table as a hierarchical Gaussian Markov random field solved by diagonally
   preconditioned L-BFGS on the GPU: the weight of class j in stage s is W_global[j] + Delta[s, j];
   Delta shrinks toward zero, toward its twin stage of opposite parity (2k, 2k+1) and toward the
   same-parity neighbour (s, s+2), so classes a stage rarely sees inherit the shared value.
2. A one-layer SCReLU residual network over the frozen, quantized linear table.
3. Multi-ProbCut regressions from the CSV of `wuhui search --games X --calibrate N --out Y`.
"""

from __future__ import annotations

import argparse
import csv
import json
import math
import sys
import time
from collections import defaultdict
from hashlib import file_digest, sha256
from pathlib import Path

import numpy as np
import torch
import wuhui

CENTI = 100.0  # centi-discs per disc: the kernel scores in centi-discs, training in discs
P = wuhui.PACKED_STRIDE - 1  # parameter classes of the active features; the stage bias is the last class
S = wuhui.STAGES


def stage_mid_ply(st: int) -> float:
    return float(np.mean([p for p in range(60) if wuhui.stage(p) == st]))


def fit_mpc_csv(csv_path: Path) -> list[tuple[int, int, int, float, float, float]]:
    """Fit a smooth global MPC response surface `sigma(ply, d, d')` plus OLS `(a, b)` per depth pair.

    Early midgame residuals (~2 discs) are about half the late-game ones (~5 discs); one surface
    over every sample removes per-stage sampling noise and extrapolates to every depth and stage.
    """
    samples_by_pair: dict[tuple[int, int], list[tuple[float, float, float]]] = defaultdict(list)
    with csv_path.open("r", encoding="utf-8") as f:
        for row in csv.DictReader(f):
            dd = int(row["deep_depth"])
            sd = int(row["shallow_depth"])
            st = int(row["stage"])
            x, y = float(row["shallow_score"]), float(row["deep_score"])
            if not (0 <= st < S and 0 <= sd < dd and (dd - sd) % 2 == 0):
                raise ValueError("invalid stage or depth pair")
            if not (abs(x) <= 64 * CENTI and abs(y) <= 64 * CENTI):
                raise ValueError("score out of range")
            samples_by_pair[(dd, sd)].append((stage_mid_ply(st), x, y))

    # 1. Global regressions `(a, b)` per `(dd, sd)`, and trimmed robust bin sigmas for the surface fit
    ab_by_pair: dict[tuple[int, int], tuple[float, float]] = {}
    surf_X: list[list[float]] = []
    surf_y: list[float] = []
    surf_w: list[float] = []

    for (dd, sd), pts in sorted(samples_by_pair.items()):
        if len(pts) < 30:
            continue
        arr = np.array(pts, dtype=np.float64)
        plies, xs, ys = arr[:, 0], arr[:, 1], arr[:, 2]
        mx, my = xs.mean(), ys.mean()
        var_x = float(((xs - mx) ** 2).sum())
        a = float(((xs - mx) * (ys - my)).sum() / max(var_x, 1.0))
        a = max(0.85, min(1.18, a))
        b = max(-120.0, min(120.0, float(my - a * mx)))
        ab_by_pair[(dd, sd)] = (a, b)
        resid = ys - (a * xs + b)

        # Well-conditioned physical surface `sigma(empties, dd, sd)`, fitted on `sd >= 2` only
        if sd >= 2:
            for p_lo in range(0, 56, 8):
                mask = (plies >= p_lo) & (plies < p_lo + 8)
                if mask.sum() < 20:
                    continue
                r_bin = np.abs(resid[mask])
                mad_sig = 1.4826 * float(np.median(r_bin))
                cap = float(np.quantile(r_bin, 0.92))
                trim_rms = float(np.sqrt(np.mean(np.minimum(r_bin, cap) ** 2)))
                sig_discs = (0.45 * mad_sig + 0.55 * trim_rms) / 100.0
                emp_mean = 60.0 - float(plies[mask].mean())
                surf_X.append([1.0, emp_mean, float(dd), float(sd)])
                surf_y.append(sig_discs)
                surf_w.append(float(mask.sum()))

    if not surf_X:
        return []

    if not surf_X:
        raise ValueError("insufficient same-parity calibration samples at shallow depths >= 2")
    X = np.array(surf_X, dtype=np.float64)
    yv = np.array(surf_y, dtype=np.float64)
    wv = np.sqrt(np.array(surf_w, dtype=np.float64))[:, None]
    # A linear latent coordinate `z = c_e * empties + c_d * dd + c_s * sd + c_0`, then a mild
    # convex quadratic correction `a2 * z^2 + a1 * z + a0`
    lin_coef = np.linalg.lstsq(X * wv, yv * wv[:, 0], rcond=None)[0]
    # Physical monotonicity: d(sigma)/d(empties) <= -0.02, d(sigma)/d(dd) >= 0.08, d(sigma)/d(sd) <= -0.15
    c0, ce, cd, cs = float(lin_coef[0]), min(-0.02, float(lin_coef[1])), max(0.08, float(lin_coef[2])), min(-0.15, float(lin_coef[3]))
    z = c0 + ce * X[:, 1] + cd * X[:, 2] + cs * X[:, 3]
    Z = np.column_stack([np.ones_like(z), z, np.maximum(0.0, z) ** 2])
    q_coef = np.linalg.lstsq(Z * wv, yv * wv[:, 0], rcond=None)[0]
    q0, q1, q2 = float(q_coef[0]), max(0.5, float(q_coef[1])), max(0.0, min(0.15, float(q_coef[2])))

    def predict_sigma_centi(st: int, dd: int, sd: int) -> float:
        emp = 60.0 - stage_mid_ply(st)
        zv = c0 + ce * emp + cd * float(dd) + cs * float(sd)
        cushion = 0.8 if sd <= 1 else 0.0
        sig_discs = q0 + q1 * zv + q2 * (max(0.0, zv) ** 2) + cushion
        return max(120.0, min(900.0, sig_discs * 100.0))

    # Match parity. The first two probes compare against static or one-ply evaluation.
    schedule = [(d, d - 4 if d < 6 else 2 * (d // 4) + (d & 1)) for d in wuhui.MPC_DEPTHS]

    # Reference (a, b) for odd and even extrapolated depths
    even_ab = ab_by_pair.get((12, 6), ab_by_pair.get((12, 4), (1.03, 0.0)))
    odd_ab = ab_by_pair.get((11, 5), (1.03, 0.0))

    print(
        f"Fitted physical quadratic MPC surface: lin=[c0={c0:.3f}, ce={ce:.4f}, cd={cd:.4f}, cs={cs:.4f}] "
        f"quad=[{q0:.3f}, {q1:.3f}, {q2:.4f}] | "
        f"ply16(20->10)={predict_sigma_centi(8, 20, 10)/100:.2f}d, "
        f"ply24(20->10)={predict_sigma_centi(12, 20, 10)/100:.2f}d, "
        f"ply36(24->12)={predict_sigma_centi(18, 24, 12)/100:.2f}d",
        flush=True,
    )

    out: list[tuple[int, int, int, float, float, float]] = []
    for st in range(S):
        for dd, sd in schedule:
            a, b = ab_by_pair.get((dd, sd), odd_ab if (dd & 1) == 1 else even_ab)
            # A modest intercept keeps MPC unbiased across stages
            out.append((st, dd, sd, a, b * 0.5, predict_sigma_centi(st, dd, sd)))
    return out


def train_residual(
    tr_feats: torch.Tensor,
    tr_stages: torch.Tensor,
    tr_y: torch.Tensor,
    val_feats: torch.Tensor,
    val_stages: torch.Tensor,
    val_y: torch.Tensor,
    w_eff: torch.Tensor,
    b_opt: torch.Tensor,
    epochs: int,
    huber_delta: float,
    nnue_wd: float,
) -> tuple[np.ndarray, np.ndarray, np.ndarray, np.ndarray]:
    """Train the quantized `int8/int16` one-layer SCReLU residual over the converged linear table."""
    import torch.nn as nn
    import torch.nn.functional as F

    hidden = wuhui.HIDDEN
    # The float network clamps hidden units to `h_max` and weighs `sq * h^2`; the kernel's fixed
    # point turns that into integers (embeddings and hidden biases in `1/ACT_SCALE`, output
    # weights in `1/OUT_SCALE`, the squared activation shifted right by OUT_SHIFT into centi-discs).
    h_max = (wuhui.ACT_MAX + 1) / wuhui.ACT_SCALE
    sq = wuhui.ACT_SCALE**2 * wuhui.OUT_SCALE / 2**wuhui.OUT_SHIFT / CENTI

    device = tr_feats.device
    n_tr = tr_feats.shape[0]
    n_val = val_feats.shape[0]
    chunk_n = 262_144

    # The quantized linear baseline (the `int16` centi-disc table the kernel reads)
    w_q = torch.clamp(torch.round(w_eff * CENTI), -15000, 15000) / CENTI
    b_q = torch.clamp(torch.round(b_opt * CENTI), -15000, 15000) / CENTI

    def lin_predict(feats_t: torch.Tensor, stages_t: torch.Tensor) -> torch.Tensor:
        out = torch.empty(feats_t.shape[0], dtype=torch.float32, device=device)
        with torch.no_grad():
            for s in range(0, feats_t.shape[0], chunk_n):
                e = min(s + chunk_n, feats_t.shape[0])
                fc = stages_t[s:e, None] * P + feats_t[s:e].long()
                out[s:e] = w_q[fc].sum(dim=1) + b_q[stages_t[s:e]]
        return out

    tr_base = lin_predict(tr_feats, tr_stages)
    va_base = lin_predict(val_feats, val_stages)
    tr_res = tr_y - tr_base
    va_lin_err = va_base - val_y
    base_mae = float(va_lin_err.abs().mean().item())
    base_rmse = float(torch.sqrt((va_lin_err * va_lin_err).mean()).item())

    class Residual(nn.Module):
        def __init__(self) -> None:
            super().__init__()
            self.emb = nn.EmbeddingBag(P, hidden, mode="sum")
            nn.init.normal_(self.emb.weight, 0.0, 0.02)
            self.st_bias = nn.Embedding(S, hidden)
            nn.init.zeros_(self.st_bias.weight)
            self.out_w = nn.Embedding(S, hidden)
            self.out_b = nn.Embedding(S, 1)
            nn.init.zeros_(self.out_w.weight)
            nn.init.zeros_(self.out_b.weight)

        def forward(self, f_idx: torch.Tensor, st: torch.Tensor) -> torch.Tensor:
            h = self.emb(f_idx) + self.st_bias(st)
            h = torch.clamp(h, 0.0, h_max)
            h = h * h * sq
            return (h * self.out_w(st)).sum(dim=-1) + self.out_b(st).squeeze(-1)

    torch.manual_seed(2026)
    model = Residual().to(device)
    bs = 16_384
    opt = torch.optim.AdamW(model.parameters(), lr=3e-3, weight_decay=nnue_wd)
    sched = torch.optim.lr_scheduler.CosineAnnealingLR(opt, T_max=epochs * ((n_tr + bs - 1) // bs))
    print(
        f"Training the SCReLU residual (H={hidden}, V={P:,}, epochs={epochs}, wd={nnue_wd:g}) "
        f"| Linear baseline: MAE={base_mae:.4f} RMSE={base_rmse:.4f}",
        flush=True,
    )

    best_mae = float("inf")
    best_sd: dict[str, torch.Tensor] | None = None
    for ep in range(1, epochs + 1):
        model.train()
        order = torch.randperm(n_tr, device=device)
        t_ep = time.time()
        for s in range(0, n_tr, bs):
            idx = order[s : s + bs]
            opt.zero_grad(set_to_none=True)
            loss = F.huber_loss(model(tr_feats[idx], tr_stages[idx]), tr_res[idx], delta=huber_delta)
            loss.backward()
            opt.step()
            sched.step()
            with torch.no_grad():
                model.emb.weight.clamp_(-1.95, 1.95)
        model.eval()
        with torch.no_grad():
            preds = [model(val_feats[s : s + 32768], val_stages[s : s + 32768]) for s in range(0, n_val, 32768)]
            err = (va_base + torch.cat(preds)) - val_y
            mae = float(err.abs().mean().item())
            rmse = float(torch.sqrt((err * err).mean()).item())
            c_mae = float(err.abs()[val_y.abs() <= 10.0].mean().item())
            if mae < best_mae:
                best_mae = mae
                best_sd = {k: v.detach().clone() for k, v in model.state_dict().items()}
            print(
                f"  Residual Ep {ep:02d}/{epochs} ({time.time()-t_ep:.1f}s) | "
                f"val_MAE={mae:.4f} ({mae-base_mae:+.4f}) | clutch={c_mae:.4f} | val_RMSE={rmse:.4f} ({rmse-base_rmse:+.4f})",
                flush=True,
            )

    assert best_sd is not None
    model.load_state_dict(best_sd)
    with torch.no_grad():
        e_q = torch.clamp(torch.round(model.emb.weight * wuhui.ACT_SCALE), -127, 127)
        bh_q = torch.clamp(torch.round(model.st_bias.weight * wuhui.ACT_SCALE), -16000, 16000)
        u_q = torch.clamp(torch.round(model.out_w.weight * wuhui.OUT_SCALE), -16000, 16000)
        ob_q = torch.clamp(torch.round(model.out_b.weight.squeeze(-1) * CENTI), -15000, 15000)
        return (
            e_q.cpu().numpy().astype(np.int8),
            bh_q.cpu().numpy().astype(np.int16),
            u_q.cpu().numpy().astype(np.int16),
            ob_q.cpu().numpy().astype(np.int16),
        )


def solve_hierarchical_gmrf_lbfgs(
    tr_feats: torch.Tensor,
    tr_stages: torch.Tensor,
    tr_y: torch.Tensor,
    tr_w: torch.Tensor,
    val_feats: torch.Tensor,
    val_stages: torch.Tensor,
    val_y: torch.Tensor,
    lam_g: float,
    lam0: float,
    lam1: float,
    lam2: float,
    huber_delta: float,
    iters: int,
) -> tuple[torch.Tensor, torch.Tensor]:
    """The joint hierarchical GMRF, solved by diagonally preconditioned L-BFGS (m = 10) with
    per-sample weights `tr_w` in the loss and in the diagonal Hessian."""
    device = tr_feats.device
    stage_total = S * P
    off_dw = P
    off_b = P + stage_total
    dim = off_b + S

    chunk_n = 262_144
    n_tr = tr_feats.shape[0]
    n_val = val_feats.shape[0]
    active = wuhui.ACTIVE

    cnt_g = torch.zeros(P, dtype=torch.float32, device=device)
    cnt_dw = torch.zeros(stage_total, dtype=torch.float32, device=device)
    st_counts = torch.zeros(S, dtype=torch.float32, device=device)
    for s in range(0, n_tr, chunk_n):
        e = min(s + chunk_n, n_tr)
        loc = tr_feats[s:e].long()
        st = tr_stages[s:e]
        wc = tr_w[s:e]
        wc_exp = wc[:, None].expand(-1, active).reshape(-1)
        cnt_g.scatter_add_(0, loc.reshape(-1), wc_exp)
        st_idx = (st[:, None] * P + loc).reshape(-1)
        cnt_dw.scatter_add_(0, st_idx, wc_exp)
        st_counts.scatter_add_(0, st, wc)

    # Twin stages (2k, 2k+1) each have one twin; same-parity neighbours (s, s+2) have two, the
    # first and last two stages one
    deg1 = torch.ones(S, dtype=torch.float32, device=device)
    deg2 = torch.full((S,), 2.0, dtype=torch.float32, device=device)
    deg2[[0, 1, -2, -1]] = 1.0

    pre_g = 1.0 / (cnt_g + lam_g + 1.0)
    h_dw = cnt_dw.view(S, P) + lam0 + deg1[:, None] * lam1 + deg2[:, None] * lam2
    pre_dw = (1.0 / (h_dw + 1.0)).reshape(-1)
    pre_b = 1.0 / (st_counts + 10.0)
    pre = torch.cat([pre_g, pre_dw, pre_b])

    x = torch.zeros(dim, dtype=torch.float32, device=device)

    def eval_obj_grad(x_vec: torch.Tensor) -> tuple[float, torch.Tensor]:
        wg = x_vec[:P]
        dw = x_vec[off_dw:off_b]
        b_vec = x_vec[off_b:]
        w_eff = (dw.view(S, P) + wg[None, :]).reshape(-1)

        g = torch.zeros_like(x_vec)
        g_dw = g[off_dw:off_b]
        g_b = g[off_b:]
        data_loss = 0.0

        for s in range(0, n_tr, chunk_n):
            e = min(s + chunk_n, n_tr)
            loc = tr_feats[s:e].long()
            st_c = tr_stages[s:e]
            y_c = tr_y[s:e]
            w_c = tr_w[s:e]
            f_c = st_c[:, None] * P + loc

            pred = w_eff[f_c].sum(dim=1) + b_vec[st_c]
            r = pred - y_c
            abs_r = r.abs()
            quad = abs_r <= huber_delta
            loss_c = w_c * torch.where(quad, 0.5 * r * r, huber_delta * (abs_r - 0.5 * huber_delta))
            data_loss += float(loss_c.sum().item())

            dr = w_c * torch.clamp(r, -huber_delta, huber_delta)
            g_b.scatter_add_(0, st_c, dr)
            dr_exp = dr[:, None].expand(-1, active).reshape(-1)
            g_dw.scatter_add_(0, f_c.reshape(-1), dr_exp)

        gdw_mat = g_dw.view(S, P)
        g_wg = g[:P]
        g_wg.copy_(gdw_mat.sum(dim=0))

        reg_loss = 0.5 * lam_g * float((wg * wg).sum().item())
        g_wg.add_(wg, alpha=lam_g)

        dw_mat = dw.view(S, P)
        reg_loss += 0.5 * lam0 * float((dw_mat * dw_mat).sum().item())
        gdw_mat.add_(dw_mat, alpha=lam0)

        if lam1 > 0.0:
            d1 = dw_mat[1::2] - dw_mat[0::2]
            reg_loss += 0.5 * lam1 * float((d1 * d1).sum().item())
            gdw_mat[1::2].add_(d1, alpha=lam1)
            gdw_mat[0::2].add_(d1, alpha=-lam1)

        if lam2 > 0.0:
            d2 = dw_mat[2:] - dw_mat[:-2]
            reg_loss += 0.5 * lam2 * float((d2 * d2).sum().item())
            gdw_mat[2:].add_(d2, alpha=lam2)
            gdw_mat[:-2].add_(d2, alpha=-lam2)

        return data_loss + reg_loss, g

    def eval_val(x_vec: torch.Tensor) -> tuple[float, float, float]:
        wg = x_vec[:P]
        dw = x_vec[off_dw:off_b]
        b_vec = x_vec[off_b:]
        w_eff = (dw.view(S, P) + wg[None, :]).reshape(-1)
        ae = 0.0
        se = 0.0
        c_ae = 0.0
        c_n = 0.0
        for s in range(0, n_val, chunk_n):
            e = min(s + chunk_n, n_val)
            loc = val_feats[s:e].long()
            st_c = val_stages[s:e]
            yv = val_y[s:e]
            f_c = st_c[:, None] * P + loc
            pred = w_eff[f_c].sum(dim=1) + b_vec[st_c]
            diff = pred - yv
            ae += float(diff.abs().sum().item())
            se += float((diff * diff).sum().item())
            cm = yv.abs() <= 10.0
            c_ae += float(diff.abs()[cm].sum().item())
            c_n += float(cm.sum().item())
        return ae / n_val, math.sqrt(se / n_val), c_ae / max(1.0, c_n)

    m_hist = 10
    s_list: list[torch.Tensor] = []
    y_list: list[torch.Tensor] = []
    rho_list: list[float] = []

    obj, g = eval_obj_grad(x)
    best_val_mae = float("inf")
    best_x = x.clone()
    gamma = 0.018

    for it in range(1, iters + 1):
        q = g.clone()
        alphas: list[float] = []
        for s_k, y_k, rho_k in zip(reversed(s_list), reversed(y_list), reversed(rho_list)):
            a_k = rho_k * float(torch.dot(s_k, q).item())
            alphas.append(a_k)
            q.add_(y_k, alpha=-a_k)

        r = (gamma * pre) * q

        for s_k, y_k, rho_k, a_k in zip(s_list, y_list, rho_list, reversed(alphas)):
            b_k = rho_k * float(torch.dot(y_k, r).item())
            r.add_(s_k, alpha=(a_k - b_k))

        d = -r
        gtd = float(torch.dot(g, d).item())
        if gtd >= 0.0:
            s_list.clear()
            y_list.clear()
            rho_list.clear()
            d = -(0.018 * pre) * g
            gtd = float(torch.dot(g, d).item())

        step = 1.0
        accepted = False
        for _ in range(10):
            x_new = x + step * d
            obj_new, g_new = eval_obj_grad(x_new)
            if obj_new <= obj + 1e-4 * step * gtd:
                accepted = True
                break
            step *= 0.5

        if not accepted:
            print(f"Iter {it:03d}: line search converged (obj={obj/n_tr:.4f})", flush=True)
            break

        s_vec = x_new - x
        y_vec = g_new - g
        sy = float(torch.dot(s_vec, y_vec).item())
        if sy > 1e-8:
            if len(s_list) == m_hist:
                s_list.pop(0)
                y_list.pop(0)
                rho_list.pop(0)
            s_list.append(s_vec)
            y_list.append(y_vec)
            rho_list.append(1.0 / sy)
            ypy = float(torch.dot(y_vec, pre * y_vec).item())
            if ypy > 1e-8:
                gamma = max(0.008, min(2.0, sy / ypy))

        x, obj, g = x_new, obj_new, g_new

        if it == 1 or it % 10 == 0 or it == iters:
            v_mae, v_rmse, v_clutch = eval_val(x)
            if v_clutch < best_val_mae:
                best_val_mae = v_clutch
                best_x = x.clone()
            print(
                f"Iter {it:03d}/{iters} | obj={obj/n_tr:.4f} | step={step:.3f} gamma={gamma:.3f} | "
                f"val_MAE={v_mae:.3f} | clutch_MAE(|y|<=10)={v_clutch:.3f} | val_RMSE={v_rmse:.3f}",
                flush=True,
            )

    print(f"Best clutch_MAE(|y|<=10)={best_val_mae:.3f} discs", flush=True)
    wg = best_x[:P]
    dw = best_x[off_dw:off_b].view(S, P)
    w_eff = (dw + wg[None, :]).reshape(-1)
    return w_eff, best_x[off_b:]


def split(me: np.ndarray, opp: np.ndarray, game: np.ndarray) -> tuple[np.ndarray, np.ndarray, dict]:
    """Hold out whole games by opening, then score only positions absent from training."""
    if not len(game):
        raise ValueError("no labeled positions from completed games")
    # The first supervised decision is the opening we can identify in every file.
    # Hash only for fold assignment. Overlap checks use all 128 bits, never a hash.
    keys = wuhui.canonical(me, opp).astype("<u8", copy=False).view("V16").ravel()
    first = np.flatnonzero(np.r_[True, game[1:] != game[:-1]])
    openings = keys[first].tolist()
    held = np.fromiter((sha256(k).digest()[0] < 13 for k in openings), dtype=bool)
    if not held.any() or held.all():
        raise ValueError("need labeled games from both training and held-out openings")
    validation = np.repeat(held, np.diff(np.r_[first, len(game)]))
    train = np.flatnonzero(~validation)
    candidates = np.flatnonzero(validation)
    unseen = set(keys[candidates].tolist())
    for start in range(0, len(train), 524288):
        unseen.difference_update(keys[train[start : start + 524288]].tolist())
    if not unseen:
        raise ValueError("all held-out positions occur in training")
    valid = candidates[np.fromiter((k in unseen for k in keys[candidates].tolist()), dtype=bool)]
    reserved = sorted({k for k, flag in zip(openings, held) if flag})
    return train, valid, {
        "games": len(openings),
        "openings": len(set(openings)),
        "validation_games": int(held.sum()),
        "validation_openings": len(reserved),
        "validation_openings_sha256": sha256(b"".join(reserved)).hexdigest(),
        "train": len(train),
        "shared_removed": len(candidates) - len(valid),
        "validation": len(valid),
        "validation_distinct": len(unseen),
    }


def source(path: Path) -> dict:
    with path.open("rb") as f:
        return {"name": path.name, "sha256": file_digest(f, "sha256").hexdigest()}


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--data", nargs="+", type=Path, required=True, help=".games files")
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--iters", type=int, default=140)
    ap.add_argument("--lam-g", type=float, default=1.5)
    ap.add_argument("--lam0", type=float, default=20.0)
    ap.add_argument("--lam1", type=float, default=14.0)
    ap.add_argument("--lam2", type=float, default=45.0)
    ap.add_argument("--huber-delta", type=float, default=4.0)
    ap.add_argument("--search-blend", type=float, default=0.90)
    ap.add_argument(
        "--reported-exact-weight", type=float, default=1.0,
        help="Relative weight of scores marked exact by their source. Training does not verify the claim.",
    )
    ap.add_argument("--nnue-epochs", type=int, default=6)
    ap.add_argument("--nnue-wd", type=float, default=2e-4)
    ap.add_argument("--mpc-csv", type=Path, default=None)
    args = ap.parse_args()

    if args.iters < 1 or args.nnue_epochs < 1:
        ap.error("iteration and epoch counts must be positive")
    if not 0 <= args.search_blend <= 1 or args.reported_exact_weight <= 0 or args.huber_delta <= 0:
        ap.error("require blend in [0,1], positive exact weight and Huber delta")
    if any(not math.isfinite(v) or v < 0 for v in vars(args).values() if isinstance(v, float)):
        ap.error("expected finite nonnegative parameters")
    report = args.out.with_name(args.out.name + ".json")
    if args.out.exists() or report.exists():
        ap.error("model or training report already exists, choose a new --out")
    t0 = time.time()
    inputs = [source(p) for p in args.data]
    if len({src["sha256"] for src in inputs}) != len(inputs):
        ap.error("the same game file was supplied more than once")
    mpc_source = source(args.mpc_csv) if args.mpc_csv else None
    try:
        mpc = fit_mpc_csv(args.mpc_csv) if args.mpc_csv else []
    except (ValueError, KeyError) as error:
        ap.error(f"invalid calibration: {error}")
    files = [wuhui.read_games(p) for p in args.data]
    cols = ("me", "opp", "value", "exact", "outcome")
    raw = {c: np.concatenate([f[c] for f in files]) for c in cols}
    # Game indices made unique across files, so a validation split never cuts through a game
    offsets = np.cumsum([0] + [int(f["game"][-1]) + 1 if len(f["game"]) else 0 for f in files])
    game = np.concatenate([f["game"].astype(np.int64) + o for f, o in zip(files, offsets)])
    n = len(game)
    del files

    try:
        tr_idx, val_idx, partition = split(raw["me"], raw["opp"], game)
    except ValueError as error:
        ap.error(str(error))
    print(f"Loaded {n:,} positions | {partition}", flush=True)

    del game
    search_discs = raw["value"].astype(np.float32) / CENTI
    outcome_discs = raw["outcome"].astype(np.float32) / CENTI
    # Both sources are observations. Only a separate solve can certify the position.
    reported = raw["exact"]
    sb = args.search_blend
    targets = np.where(reported, search_discs, sb * search_discs + (1.0 - sb) * outcome_discs)
    weight = args.reported_exact_weight
    sample_w = np.where(reported, np.float32(weight), np.float32(1))
    sample_w /= float(sample_w[tr_idx].mean())
    print(
        f"Reported exact: {reported.mean():.1%} | search_blend={sb:.2f} | reported_exact_weight={weight:.2f}",
        flush=True,
    )

    del search_discs, outcome_discs
    device = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    print(
        f"Hierarchical Bayesian GMRF L-BFGS on {device} | stages={S} | "
        f"train={len(tr_idx):,} val={len(val_idx):,} | lam=(g={args.lam_g},0={args.lam0},1={args.lam1},2={args.lam2})",
        flush=True,
    )

    # Materialize each row once on the training device. A full host matrix
    # and an int64 duplicate of all feature IDs would exceed a laptop's memory.
    def tensors(idx: np.ndarray) -> tuple[torch.Tensor, torch.Tensor, torch.Tensor]:
        features = torch.empty((len(idx), wuhui.ACTIVE), dtype=torch.int32, device=device)
        stages = torch.empty(len(idx), dtype=torch.long, device=device)
        for start in range(0, len(idx), 65536):
            batch = idx[start : start + 65536]
            stage, active = wuhui.features(raw["me"][batch], raw["opp"][batch])
            features[start : start + len(batch)].copy_(torch.from_numpy(active))
            stages[start : start + len(batch)].copy_(torch.from_numpy(stage))
        return features, stages, torch.from_numpy(targets[idx]).to(device)

    tr_feats, tr_stages, tr_y = tensors(tr_idx)
    tr_w = torch.from_numpy(sample_w[tr_idx]).to(device)
    val_feats, val_stages, val_y = tensors(val_idx)

    del sample_w
    w_eff, b_opt = solve_hierarchical_gmrf_lbfgs(
        tr_feats,
        tr_stages,
        tr_y,
        tr_w,
        val_feats,
        val_stages,
        val_y,
        lam_g=args.lam_g,
        lam0=args.lam0,
        lam1=args.lam1,
        lam2=args.lam2,
        huber_delta=args.huber_delta,
        iters=args.iters,
    )
    emb, st_bias, out_w, out_b = train_residual(
        tr_feats,
        tr_stages,
        tr_y,
        val_feats,
        val_stages,
        val_y,
        w_eff,
        b_opt,
        epochs=args.nnue_epochs,
        huber_delta=args.huber_delta,
        nnue_wd=args.nnue_wd,
    )

    lin = torch.cat([w_eff.view(S, P), b_opt[:, None]], dim=1).detach().cpu().numpy()
    lin = np.clip(np.rint(lin * CENTI), -15000, 15000).astype(np.int16)
    data = wuhui.write_weights(lin, emb, st_bias, out_w, out_b, mpc)
    predicted = wuhui.evaluate(raw["me"][val_idx], raw["opp"][val_idx], data)
    error = predicted / CENTI - targets[val_idx]
    reported_error = error[reported[val_idx]]
    metrics = {
        "target_mae_discs": float(np.abs(error).mean()),
        "target_rmse_discs": float(np.sqrt(np.square(error).mean())),
        "reported_exact_labels": len(reported_error),
        "reported_exact_mae_discs": float(np.abs(reported_error).mean()) if len(reported_error) else None,
    }
    experiment = {
        "weights_sha256": sha256(data).hexdigest(),
        "trainer": source(Path(__file__)),
        "kernel": source(Path(sys.modules[wuhui.read_games.__module__].__file__)),
        "numpy": np.__version__, "torch": torch.__version__, "device": str(device),
        "games": inputs, "calibration": mpc_source, "split": partition,
        "parameters": {k: v for k, v in vars(args).items() if k not in ("data", "out", "mpc_csv")},
        "validation": metrics,
    }
    result = json.dumps(experiment, indent=2, allow_nan=False) + "\n"
    args.out.parent.mkdir(parents=True, exist_ok=True)
    with args.out.open("xb") as model, report.open("x", encoding="utf-8") as log:
        model.write(data)
        log.write(result)
    print(f"Kernel validation | {metrics}", flush=True)
    print(
        f"Wrote {args.out} ({len(data) / 1024:.1f} KiB, {len(mpc)} MPC entries) in {time.time() - t0:.1f}s",
        flush=True,
    )


if __name__ == "__main__":
    main()
