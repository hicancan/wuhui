"""Synthetic setup, idle, exact-cutoff and dispatch-quantum regressions."""
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import patch
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[3]))
from tools.goal1_referee import alpha_adapter as alpha, edax_adapter as edax
from tools.goal1_referee import egaroucid_adapter as ega, referee as ref
from tools.goal1_referee.protocol import encode_phase_fault


class RecoveredBoundaries(TestCase):
    def test_alpha_and_ega_floor_to_same_millisecond(self):
        for ns, want in ((1, 0), (999_999, 0), (1_000_000, 1), (1_999_999, 1), (678_432_109, 678)):
            with self.subTest(ns=ns):
                sent = []
                native = SimpleNamespace(ack=sent.append, rpc=lambda cmd: (sent.append(cmd), "d3")[1],
                                         note=lambda *args, **kw: None)
                token = alpha.dispatch_move(native, "black", ns, 0, 0, now=lambda: 0)
                ms, frame = ega.decision_prefix(0, ns, 0, 0)
                self.assertEqual((ms, frame), (want, f"0 {want} ".encode() if want else None))
                self.assertEqual(token, "d3" if want else None)
                self.assertEqual(sent, [f"time_left black {alpha.seconds(want*1_000_000)} 0",
                                        "genmove black"] if want else [])

    def test_edax_exact_one_millisecond_dispatch(self):
        b = edax.Board.initial()
        sent = []
        fake = SimpleNamespace(sync=lambda h: None, board=b, history=(), p=SimpleNamespace(poll=lambda: None), expect=sent.append,
                               event=lambda *_a, **_kw: None, cmd=lambda cmd: (sent.append(cmd), "d3")[1])
        with patch.object(edax, "perf_counter_ns", return_value=0):
            self.assertEqual(edax.Edax.choose(fake, b, (), 1_000_000, 0, 0), "d3")
        self.assertEqual(sent, ["time_left black 0.001 0", "genmove black"])

    def test_exact_deadline_accepted_and_late_is_timeout(self):
        for at, accepted in ((200, True), (201, False)):
            with self.subTest(at=at):
                tmp = self.enterContext(TemporaryDirectory())
                with patch.object(ref, "now", return_value=100):
                    g = ref.Game({"opening": [], "clock_ms": 1, "observer_lag_ms": 1}, Path(tmp))
                    self.addCleanup(g.log.close)
                    written = []
                    g.seats["black"] = SimpleNamespace(command=written.append, p=SimpleNamespace(poll=lambda: None))
                    g.banks["black"] = 100
                    g.events.put((at, "black", "line", {"line": b"decision\n", "capture_batch": 1}))
                    if accepted:
                        self.assertEqual(g.exchange("black", b"turn", lambda x: x), b"decision\n")
                    else:
                        with self.assertRaises(ref.Fault) as ctx:
                            g.exchange("black", b"turn", lambda x: x)
                        self.assertEqual(ctx.exception.status, "timeout")
                    self.assertEqual(written, [b"turn"])
                    self.assertEqual(g.banks["black"], 0)

    def test_zero_bank_never_dispatches_required_placement_or_erases_terminal(self):
        for board, natural in ((ref.Board.initial(), False), (ref.Board("X"*64, "X"), True)):
            with self.subTest(natural=natural):
                tmp = self.enterContext(TemporaryDirectory())
                g = ref.Game({"opening": [], "clock_ms": 1, "threads": 1, "black": [], "white": []}, Path(tmp))
                self.addCleanup(g.log.close)
                g.banks["black"] = 0
                # Setup ordinarily needs a positive hello; bypass setup serialization only,
                # then confirm the real play loop branches before emitting a decision.
                with patch.object(ref, "Seat", return_value=SimpleNamespace(p=SimpleNamespace(pid=1))), \
                     patch.object(ref, "encode_hello", return_value=b"hello"), \
                     patch.object(g, "exchange") as send:
                    if natural:
                        self.assertEqual(g.play(board), board)
                        self.assertTrue((Path(tmp) / "terminal.json").exists())
                    else:
                        with self.assertRaises(ref.Fault) as ctx:
                            g.play(board)
                        self.assertEqual((ctx.exception.status, ctx.exception.offender), ("timeout", "black"))
                    self.assertEqual(send.call_count, 2)
                    self.assertTrue(all(call.kwargs.get("setup") for call in send.call_args_list))

    def test_native_codes_preserved_for_setup_and_other_seat_idle(self):
        for phase, status, rc in (("setup", "setup_error", 2), ("idle", "abnormal_exit", -9)):
            with self.subTest(phase=phase):
                tmp = self.enterContext(TemporaryDirectory())
                g = ref.Game({"opening": [], "clock_ms": 15000}, Path(tmp))
                self.addCleanup(g.log.close)
                g.hello_sent.add("white")
                if phase == "idle":
                    g.ready.add("white")
                line = encode_phase_fault(g.game, phase, "native_exit", "child exited", rc)
                with self.assertRaises(ref.Fault) as ctx:
                    g.phase_fault((101, "white", "line", {"line": line}), 200, ("black", 100))
                exc = ctx.exception
                self.assertEqual((exc.status, exc.offender), (status, "white"))
                self.assertEqual(exc.details["native_fault"]["native_exit_code"], rc)
                self.assertEqual(g.banks["black"], 15_000_000_000)
