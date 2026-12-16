"""Independent zero-trust Python replay verifier for forced `+64` wipeout certificates.

Ignores any expected moves or scores in the `.obf` board line; independently checks Othello
rules, legality, forced passes, and every legal defensive reply until all opponent discs vanish.
"""

from __future__ import annotations

import functools
import re
import sys

if not __debug__:
    raise RuntimeError("Python -O disables integrity assertions; run without optimization flags.")

DIRS = [(dr, dc) for dr in (-1, 0, 1) for dc in (-1, 0, 1) if (dr, dc) != (0, 0)]


def other(side: str) -> str:
    return "O" if side == "X" else "X"


def legal_moves(board: tuple[str, ...], side: str) -> dict[int, tuple[str, ...]]:
    opp = other(side)
    result: dict[int, tuple[str, ...]] = {}
    for sq, cell in enumerate(board):
        if cell != "-":
            continue
        r, c = divmod(sq, 8)
        flips: list[int] = []
        for dr, dc in DIRS:
            rr, cc = r + dr, c + dc
            line: list[int] = []
            while 0 <= rr < 8 and 0 <= cc < 8 and board[rr * 8 + cc] == opp:
                line.append(rr * 8 + cc)
                rr += dr
                cc += dc
            if line and 0 <= rr < 8 and 0 <= cc < 8 and board[rr * 8 + cc] == side:
                flips.extend(line)
        if flips:
            nxt = list(board)
            nxt[sq] = side
            for j in flips:
                nxt[j] = side
            result[sq] = tuple(nxt)
    return result


def mask_to_board(black: int, white: int) -> tuple[str, ...]:
    assert (black & white) == 0, "overlapping bitboard planes"
    return tuple("X" if (black >> k) & 1 else ("O" if (white >> k) & 1 else "-") for k in range(64))


def main() -> None:
    if len(sys.argv) != 3:
        raise SystemExit(f"Usage: {sys.argv[0]} <board.obf> <proof.cert>")
    board_file, cert_file = sys.argv[1:3]
    with open(board_file, encoding="utf-8") as f:
        tokens = f.readline().split(";")[0].split()
    board = tuple(tokens[0].upper())
    root_side = tokens[1].upper()
    attacker = root_side
    assert len(board) == 64 and set(board) <= {"X", "O", "-"} and attacker in ("X", "O")

    choices: dict[tuple[tuple[str, ...], str], int] = {}
    with open(cert_file, encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            assert re.fullmatch(
                r"[0-9a-f]{16} [0-9a-f]{16} [XO] (?:[0-9]|[1-5][0-9]|6[0-3])", line
            ), "invalid certificate row"
            bx, wx, turn, mv = line.split()
            key = (mask_to_board(int(bx, 16), int(wx, 16)), turn)
            assert key not in choices, "duplicate state row in certificate"
            choices[key] = int(mv)

    used: set[tuple[tuple[str, ...], str]] = set()
    leaves = 0
    defenses = 0

    @functools.lru_cache(maxsize=None)
    def verify(b: tuple[str, ...], side: str) -> bool:
        nonlocal leaves, defenses
        if other(attacker) not in b:
            assert attacker in b
            leaves += 1
            return True
        lms = legal_moves(b, side)
        if not lms:
            assert legal_moves(b, other(side)), "terminal with opponent discs cannot certify +64"
            return verify(b, other(side))
        if side == attacker:
            assert (b, side) in choices, "missing attacking choice"
            used.add((b, side))
            mv = choices[(b, side)]
            assert mv in lms, "illegal attacking choice"
            return verify(lms[mv], other(side))
        defenses += len(lms)
        return all(verify(nxt, other(side)) for nxt in lms.values())

    assert verify(board, root_side)
    assert used == choices.keys(), "unused rows present in certificate"
    root_mv = choices[(board, root_side)]
    coord = f"{chr(97 + root_mv % 8)}{root_mv // 8 + 1}"
    print(
        f"independent proof verified: {coord} +64, "
        f"{verify.cache_info().currsize} positions, {len(used)} attacker choices, "
        f"{defenses} defense edges, {leaves} terminal positions with zero opposing discs"
    )


if __name__ == "__main__":
    main()
