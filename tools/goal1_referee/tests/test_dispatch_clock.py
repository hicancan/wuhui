"""Fixed native wire budget assertions, independent of host clock resolution."""
from decimal import Decimal
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[3]))
from tools.goal1_referee import alpha_adapter, edax_adapter
from tools.goal1_referee.dispatch_clock import available_ns, clock_info
from tools.goal1_referee.rules import Board


class DispatchClock(unittest.TestCase):
    def test_qpc_transports_always_floor_after_elapsed(self):
        for q in (1,1_000_000):
            for bank, elapsed in ((678_432_109,3_490_500),(321_987_654,519_300),
                                  (1_000_000,1),(1_000_000,1_000_000),
                                  (4,5),(678_432_109,0)):
                with self.subTest(q=q, bank=bank, elapsed=elapsed):
                    n=available_ns(bank,10,10+elapsed,q)
                    self.assertEqual(n,(max(0,bank-elapsed)//q)*q)
                    self.assertLessEqual(n,max(0,bank-elapsed))
                    s=alpha_adapter.seconds(n) if q==1 else edax_adapter.seconds_field(n//q)
                    self.assertEqual(Decimal(s)*1_000_000_000,n)
        with self.assertRaises(ValueError):
            available_ns(100,10,9,1)
        self.assertEqual(clock_info()["source"],"perf_counter_ns")

    def test_edax_skips_zero_quantum_and_expiry_while_awaiting_ack(self):
        for bank, samples, expected in ((999_999,(5,6),[]),
                                         (2_000_000,(0,1_000_001),["time_left black 0.002 0"])):
            commands=[]
            b=Board.initial()
            fake=SimpleNamespace(sync=lambda h:None,board=b,event=lambda *args,**kw:None,
                                 expect=lambda command:commands.append(command))
            with patch.object(edax_adapter,"perf_counter_ns",side_effect=samples):
                self.assertIsNone(edax_adapter.Edax.choose(fake,b,(),bank,0,0))
            self.assertEqual(commands,expected)
