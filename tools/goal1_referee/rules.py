"""Independent offline referee oracle; does not call a contestant or engine library.

Coordinates start at a1 (index 0); a string or OBF never determines provenance.
The caller must supply the registered opening and preserve the whole replay.
"""

from dataclasses import dataclass

_AXES = tuple((dr, dc) for dr in (-1, 0, 1) for dc in (-1, 0, 1) if dr or dc)
_OPPOSITE = {"X": "O", "O": "X"}
_SQUARES = tuple(f"{file}{row}" for row in "12345678" for file in "abcdefgh")
_INDEX = {sq: n for n, sq in enumerate(_SQUARES)}


class IllegalMove(ValueError):
    """The token is not a legal transition from the current position."""


@dataclass(frozen=True)
class Board:
    cells: str
    side: str

    def __post_init__(self):
        if type(self.cells) is not str or len(self.cells) != 64 or set(self.cells) - set("XO-"):
            raise ValueError("expected exactly 64 X, O, or - cells")
        if type(self.side) is not str or self.side not in _OPPOSITE:
            raise ValueError("expected side X or O")

    @classmethod
    def initial(cls):
        return cls("-" * 24 + "---OX---" + "---XO---" + "-" * 24, "X")

    @classmethod
    def from_obf(cls, obf):
        if type(obf) is not str or len(obf) != 66 or obf[64] != " ":
            raise ValueError("expected 64 board cells, a space and side")
        return cls(obf[:64], obf[65])

    def obf(self):
        return self.cells + " " + self.side

    def _flips(self, n, side):
        if self.cells[n] != "-":
            return ()
        row, col = divmod(n, 8)
        flips = []
        for dr, dc in _AXES:
            r, c = row + dr, col + dc
            first = len(flips)
            while 0 <= r < 8 and 0 <= c < 8 and self.cells[8 * r + c] == _OPPOSITE[side]:
                flips.append(8 * r + c)
                r, c = r + dr, c + dc
            if not (0 <= r < 8 and 0 <= c < 8 and self.cells[8 * r + c] == side):
                del flips[first:]
        return flips

    def _any(self, side):
        return any(self._flips(n, side) for n in range(64) if self.cells[n] == "-")

    def legal_moves(self):
        """Placement coordinates; a forced pass is represented by an empty tuple."""
        return tuple(sq for n, sq in enumerate(_SQUARES) if self._flips(n, self.side))

    def natural_terminal(self):
        """Includes non-full boards on which neither colour can play."""
        return not self._any(self.side) and not self._any(_OPPOSITE[self.side])

    def play(self, move):
        if type(move) is not str:
            raise IllegalMove("move must be a lowercase square or pass")
        opponent = _OPPOSITE[self.side]
        if move == "pass":
            if self._any(self.side):
                raise IllegalMove("cannot pass with a legal placement")
            if not self._any(opponent):
                raise IllegalMove("game already ended: neither side can play")
            return Board(self.cells, opponent)
        if move not in _INDEX:
            raise IllegalMove("not a lowercase square or pass")
        n = _INDEX[move]
        flips = self._flips(n, self.side)
        if not flips:
            raise IllegalMove(f"illegal placement: {move}")
        cells = list(self.cells)
        for affected in (n, *flips):
            cells[affected] = self.side
        return Board("".join(cells), opponent)

    def discs(self):
        """Raw board counts in (black, white) order; empty cells are not assigned."""
        return self.cells.count("X"), self.cells.count("O")

    def wdl(self):
        """Black, White or Draw. No score on a nonterminal board."""
        if not self.natural_terminal():
            raise ValueError("no WDL before natural termination")
        black, white = self.discs()
        return "B" if black > white else "W" if white > black else "D"


def replay(opening, moves):
    """Replay an ordered token sequence, rejecting illegal or post-terminal moves."""
    if not isinstance(opening, Board):
        raise TypeError("opening must be a Board")
    board = opening
    for move in moves:
        board = board.play(move)
    return board
