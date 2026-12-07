"""End-to-end 3-generation iterative self-play -> GPU training -> MPC calibration -> Arena gate."""

from __future__ import annotations

import subprocess
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CLI = ROOT / "target" / "release" / "alpha-othello.exe"
PY = ROOT / "train" / ".venv" / "Scripts" / "python.exe"
DATA_DIR = ROOT / "train" / "data"
CKPT_DIR = ROOT / "train" / "checkpoints"
WEIGHTS_DIR = ROOT / "weights"


def run(cmd: list[str], title: str) -> None:
    print(f"\n==================== {title} ====================", flush=True)
    print("+", " ".join(cmd), flush=True)
    t0 = time.time()
    subprocess.run(cmd, check=True, cwd=str(ROOT))
    print(f"[done] {title} in {time.time() - t0:.1f}s", flush=True)


def main() -> None:
    DATA_DIR.mkdir(parents=True, exist_ok=True)
    CKPT_DIR.mkdir(parents=True, exist_ok=True)
    WEIGHTS_DIR.mkdir(parents=True, exist_ok=True)

    # Gen 0 -> Pattern Gen 1 (bootstrap from heuristic depth 6)
    gen0_data = DATA_DIR / "gen0.bin"
    p_gen1 = CKPT_DIR / "pattern_gen1.bin"
    if not gen0_data.exists():
        run(
            [
                str(CLI), "selfplay",
                "--out", str(gen0_data),
                "--games", "8000",
                "--depth", "6",
                "--random-plies", "12",
                "--eps", "0.12",
                "--seed", "101",
            ],
            "Gen 0 Self-Play (8,000 games @ depth 6)",
        )
    if not p_gen1.exists():
        run(
            [
                str(PY), str(ROOT / "train" / "train_pattern.py"),
                "--data", str(gen0_data),
                "--out", str(p_gen1),
                "--epochs", "18",
                "--lr", "0.025",
            ],
            "Train Pattern Gen 1 (RTX 5060)",
        )

    # Gen 1 -> Pattern Gen 2 (self-play with Pattern Gen 1 @ depth 6)
    gen1_data = DATA_DIR / "gen1.bin"
    p_gen2 = CKPT_DIR / "pattern_gen2.bin"
    if not gen1_data.exists():
        run(
            [
                str(CLI), "selfplay",
                "--out", str(gen1_data),
                "--games", "14000",
                "--depth", "6",
                "--random-plies", "12",
                "--eps", "0.08",
                "--weights", str(p_gen1),
                "--seed", "202",
            ],
            "Gen 1 Self-Play (14,000 games @ depth 6)",
        )
    if not p_gen2.exists():
        run(
            [
                str(PY), str(ROOT / "train" / "train_pattern.py"),
                "--data", str(gen0_data), str(gen1_data),
                "--out", str(p_gen2),
                "--init-weights", str(p_gen1),
                "--epochs", "20",
                "--lr", "0.015",
            ],
            "Train Pattern Gen 2 (RTX 5060)",
        )
        run(
            [
                str(CLI), "arena",
                "--a", f"pattern:pvs:{p_gen2}",
                "--b", f"pattern:pvs:{p_gen1}",
                "--openings", "30",
                "--time-ms", "150",
            ],
            "Arena Gate: Pattern Gen 2 vs Pattern Gen 1",
        )

    # Gen 2 -> Pattern Gen 3 (deep self-play @ depth 7, 22,000 games = ~1.1M positions!)
    gen2_data = DATA_DIR / "gen2.bin"
    p_gen3 = CKPT_DIR / "pattern_gen3.bin"
    if not gen2_data.exists():
        run(
            [
                str(CLI), "selfplay",
                "--out", str(gen2_data),
                "--games", "22000",
                "--depth", "7",
                "--random-plies", "10",
                "--eps", "0.06",
                "--weights", str(p_gen2),
                "--seed", "303",
            ],
            "Gen 2 Deep Self-Play (22,000 games @ depth 7 + exact endgames)",
        )
    if not p_gen3.exists():
        run(
            [
                str(PY), str(ROOT / "train" / "train_pattern.py"),
                "--data", str(gen1_data), str(gen2_data),
                "--out", str(p_gen3),
                "--init-weights", str(p_gen2),
                "--epochs", "22",
                "--lr", "0.012",
            ],
            "Train Pattern Gen 3 (RTX 5060, ~1.8M positions)",
        )
        run(
            [
                str(CLI), "arena",
                "--a", f"pattern:pvs:{p_gen3}",
                "--b", f"pattern:pvs:{p_gen2}",
                "--openings", "40",
                "--time-ms", "150",
            ],
            "Arena Gate: Pattern Gen 3 vs Pattern Gen 2",
        )

    # Collect Multi-ProbCut (MPC) calibration pairs & export final weights/pattern.bin
    mpc_csv = DATA_DIR / "mpc.csv"
    p_final = WEIGHTS_DIR / "pattern.bin"
    run(
        [
            str(CLI), "mpc-data",
            "--weights", str(p_gen3),
            "--out", str(mpc_csv),
            "--samples", "2400",
            "--seed", "404",
        ],
        "Collect Multi-ProbCut (MPC) Calibration Pairs",
    )
    run(
        [
            str(PY), str(ROOT / "train" / "train_pattern.py"),
            "--data", str(gen1_data), str(gen2_data),
            "--out", str(p_final),
            "--init-weights", str(p_gen3),
            "--mpc-csv", str(mpc_csv),
            "--epochs", "12",
            "--lr", "0.005",
        ],
        "Export Final Pattern Gen 3 + MPC -> weights/pattern.bin",
    )

    # Verify MPC Pareto gain vs non-MPC Gen 3 AND vs Heuristic
    run(
        [
            str(CLI), "arena",
            "--a", f"pattern:pvs:{p_final}",
            "--b", f"pattern:pvs:{p_gen3}",
            "--openings", "40",
            "--time-ms", "200",
        ],
        "Pareto Gate: Pattern+MPC vs Pattern (No MPC)",
    )
    run(
        [
            str(CLI), "arena",
            "--a", f"pattern:pvs:{p_final}",
            "--b", "heuristic:pvs",
            "--openings", "40",
            "--time-ms", "200",
        ],
        "Ablation Arena: Final Pattern+MPC PVS vs Heuristic PVS",
    )

    # Train Compact SE-ResNet (4 blocks x 48 ch) on Gen 2 deep-searched positions (~1.1M x 8 D4 = ~9M views!)
    r_final = WEIGHTS_DIR / "resnet.bin"
    run(
        [
            str(PY), str(ROOT / "train" / "train_resnet.py"),
            "--data", str(gen2_data),
            "--out", str(r_final),
            "--channels", "48",
            "--blocks", "4",
            "--epochs", "24",
            "--batch-size", "2048",
            "--lr", "0.003",
        ],
        "Train SE-ResNet (4x48) Policy+Value -> weights/resnet.bin",
    )
    run(
        [
            str(CLI), "arena",
            "--a", f"resnet:mcts:{r_final}",
            "--b", "heuristic:pvs",
            "--openings", "25",
            "--time-ms", "200",
        ],
        "Ablation Arena: SE-ResNet MCTS vs Heuristic PVS",
    )


if __name__ == "__main__":
    main()
