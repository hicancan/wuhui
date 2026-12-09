import json
import unittest

from tools.goal1_referee import protocol as wire
from tools.goal1_referee.rules import Board, IllegalMove, replay


# Reachable, synthetic mechanics fixture, NOT a scored match/opening/book position.
# One forced pass, then both colours are immobile while h1 remains empty.
PASS_GAME = """f5 f4 c3 g6 f3 c5 d6 f2 b5 c4 g3 a6 f6 c2 e3 g4 b3
g7 d3 h4 b1 c7 e7 d2 b8 e6 a5 e2 f7 d7 b4 b2 f8 d8 e1 b7 h2 b6 h5 a4 h7
d1 a3 h6 e8 f1 a7 g8 h8 g2 g5 c6 a2 a8 h3 a1 c8 g1 pass c1""".split()


class Rules(unittest.TestCase):
    def test_initial_and_first_move(self):
        b = Board.initial()
        self.assertEqual(b.legal_moves(), ("d3", "c4", "f5", "e6"))
        self.assertEqual(b.discs(), (2, 2))
        self.assertEqual(b.play("d3").discs(), (4, 1))
        self.assertEqual(b.play("d3").legal_moves(), ("c3", "e3", "c5"))
        self.assertEqual(Board.from_obf(b.obf()), b)
        self.assertEqual(b.side, "X")

    def test_perft_reference_counts(self):
        # Game tree from the standard start; no engine search or weights.
        def perft(board, depth):
            if depth == 0 or board.natural_terminal():
                return 1
            return sum(perft(board.play(s), depth - 1) for s in board.legal_moves() or ("pass",))
        self.assertEqual([perft(Board.initial(), d) for d in range(6)], [1, 4, 12, 56, 244, 1396])

    def test_must_flip_all_bracketed_directions(self):
        board = list("-" * 64)
        for dr in (-1, 0, 1):
            for dc in (-1, 0, 1):
                if dr or dc:
                    board[(3 + dr) * 8 + 3 + dc] = "O"
                    board[(3 + dr * 2) * 8 + 3 + dc * 2] = "X"
        self.assertEqual(Board("".join(board), "X").play("d4").discs(), (17, 0))

    def test_no_edge_wrap_or_occupied_move(self):
        b = Board("-------O" + "X" + "-" * 55, "X")
        self.assertNotIn("g1", b.legal_moves())
        for s in ("g1", "h1", "a2", "a0", "j9", "C5", "d3\n", "--", 42):
            with self.subTest(s=s), self.assertRaises(IllegalMove):
                b.play(s)

    def test_forced_pass_and_nonfull_natural_end_replay(self):
        b = replay(Board.initial(), PASS_GAME[:-2])
        self.assertEqual(b.legal_moves(), ())
        self.assertFalse(b.natural_terminal())
        self.assertEqual(b.play("pass").legal_moves(), ("c1",))
        self.assertEqual(b.play("pass").cells, b.cells)
        end = replay(b, PASS_GAME[-2:])
        self.assertTrue(end.natural_terminal())
        self.assertEqual(end.cells[7], "-")
        self.assertEqual(end.discs(), (25, 38))
        self.assertEqual(end.wdl(), "W")
        for token in ("pass", "h1"):
            with self.assertRaises(IllegalMove):
                end.play(token)
        with self.assertRaises(IllegalMove):
            replay(Board.initial(), PASS_GAME + ["pass"])

    def test_draw_wipeout_and_no_premature_wdl(self):
        self.assertEqual(Board("XO" * 32, "O").wdl(), "D")
        self.assertEqual(Board("XXX-" * 16, "O").wdl(), "B")
        with self.assertRaises(ValueError):
            Board.initial().wdl()
        with self.assertRaises(IllegalMove):
            Board.initial().play("pass")

    def test_obf_decode_strict_no_truncation(self):
        p = Board.initial().obf()
        for bad in (p + "\n", p[:-1] + "B", p.replace("-", "."), p.replace(" ", "\t"), None):
            with self.assertRaises(ValueError):
                Board.from_obf(bad)


class Wire(unittest.TestCase):
    g = "0123456789abcdef" * 2

    def setUp(self):
        self.line = wire.encode_reply(self.g, 7, "d3")

    def test_roundtrip_all_phases(self):
        self.assertEqual(wire.parse_hello(wire.encode_hello(self.g, "O", 15_000_000_000, 4, ("d3",))),
                         (self.g, "O", 15_000_000_000, 4, ("d3",)))
        self.assertEqual(wire.parse_ready(wire.encode_ready(self.g), self.g), self.g)
        history = ("d3", "e3")
        b = replay(Board.initial(), history)
        self.assertEqual(wire.parse_turn(wire.encode_turn(self.g, 7, b, 59, history)),
                         (self.g, 7, b, 59, history))
        self.assertEqual(wire.parse_reply(self.line, self.g, 7), "d3")
        self.assertEqual(wire.parse_reply(self.line[:-1] + b"\r\n", self.g, 7), "d3")

    def test_postterminal_advisory_validates_replay_and_no_reply(self):
        b = replay(Board.initial(), PASS_GAME)
        final = wire.encode_final(self.g, b, PASS_GAME)
        self.assertEqual(wire.parse_final(final, self.g), (b, tuple(PASS_GAME)))
        with self.assertRaises(wire.ProtocolError):
            wire.parse_reply(final, self.g, len(PASS_GAME))
        with self.assertRaises(wire.ProtocolError):
            wire.parse_final(final, "f" * 32)
        for updates in ({"obf": b.cells + " O"}, {"history": []},
                        {"history": PASS_GAME + ["pass"]}, {"score": "W"}):
            d = {**json.loads(final), **updates}
            with self.assertRaises(wire.ProtocolError):
                wire.parse_final((json.dumps(d) + "\n").encode(), self.g)
        for candidate, moves in ((Board.initial(), []), (b, PASS_GAME[:-1]),
                                 (b, ["pass"]), (Board("X" * 64, "O"), [])):
            with self.assertRaises(wire.ProtocolError):
                wire.encode_final(self.g, candidate, moves)

    def test_bad_byte_frames(self):
        for bad in (b"", "abc", self.line[:-1], self.line + self.line,
                    b"\r" + self.line, self.line[:-2] + b"\xff}\n",
                    b" " * wire.MAX_LINE_BYTES + self.line, b"banner\n",
                    self.line.replace(b'"v":1', b'"v":1,"v":1'),
                    self.line.replace(b'"seq":7', b'"seq":NaN'),
                    self.line.replace(b'"seq":7', b'"seq":true'),
                    self.line.replace(b'"v":1', b'"v":1.0'),
                    self.line.replace(b'"d3"', b'"D3"'), self.line.replace(b'"d3"', b'"ps"')):
            with self.subTest(sample=repr(bad)[:100]), self.assertRaises(wire.ProtocolError):
                wire.parse_reply(bad, self.g, 7)

    def test_mismatch_or_extra_field(self):
        for bad in (self.line.replace(b'"op":"move"', b'"op":"ready"'),
                    self.line.replace(b'"seq":7', b'"seq":6'),
                    self.line.replace(self.g.encode(), b"f" * 32),
                    self.line.replace(b'"seq":7', b'"seq":7,"score":99')):
            with self.assertRaises(wire.ProtocolError):
                wire.parse_reply(bad, self.g, 7)
        with self.assertRaises(wire.ProtocolError):
            wire.parse_ready(wire.encode_ready("a" * 32), self.g)

    def test_invalid_hello_and_history(self):
        for ns, threads in ((False, 1), (0, 4), (-1, 1), (2**63, 1), (15, True), (15, 0), (15, 2)):
            with self.assertRaises(wire.ProtocolError):
                wire.encode_hello(self.g, "X", ns, threads)
        for h in (None, "d3", [1], ["--"], ["d3"] * 123):
            with self.assertRaises(wire.ProtocolError):
                wire.encode_turn(self.g, 2, Board.initial(), 15, h)
        d = json.loads(wire.encode_turn(self.g, 0, Board.initial(), 1))
        for updates in ({"remaining_ns": 0}, {"seq": 1.5}, {"seq": -1}, {"obf": None},
                        {"history": ["pass", {}]}, {"v": True}):
            with self.assertRaises(wire.ProtocolError):
                wire.parse_turn((json.dumps({**d, **updates}) + "\n").encode())

    def test_no_scalar_ambiguity_and_exhausted_clock(self):
        for bad in (b'[]\n', b'null\n', b'{"v":1}\n'):
            with self.assertRaises(wire.ProtocolError):
                wire.parse_turn(bad)
        for game in (self.g.upper(), "", 1):
            with self.assertRaises(wire.ProtocolError):
                wire.encode_ready(game)
        for ns in (0, -1):
            with self.assertRaises(wire.ProtocolError):
                wire.encode_turn(self.g, 1, Board.initial(), ns)
        self.assertEqual(wire.parse_reply(wire.encode_reply(self.g, 0, "pass"), self.g, 0), "pass")


if __name__ == "__main__":
    unittest.main()
