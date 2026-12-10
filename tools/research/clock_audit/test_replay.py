"""Adversarial ledger/clock tests for the checked-in public recordings."""
import copy,json,pathlib,unittest
import replay
P=pathlib.Path(__file__).parent
class ClockControls(unittest.TestCase):
    @classmethod
    def setUpClass(cls): cls.games=json.loads((P/'public-fixture.json').read_bytes())
    def test_increment_removed(self):
        x=copy.deepcopy(self.games[0]); x['increment_ns']=0
        with self.assertRaisesRegex(ValueError,'credit'): replay.replay(x)
    def test_increment_invented_for_zero(self):
        for game in self.games[1:]:
            with self.subTest(game=game['id']):
                x=copy.deepcopy(game); x['increment_ns']=replay.S
                with self.assertRaisesRegex(ValueError,'bank'): replay.replay(x)
    def test_forced_pass_and_placement_do_not_credit(self):
        x=self.games[0]
        for move in ('pass','a2'):
            g=copy.deepcopy(x)
            r=next(r for r in g['rows'] if r['move']==move and r['observed_legal_count'] in (0,1))
            r['observed_credit_ns']=replay.S
            with self.assertRaisesRegex(ValueError,'credit'): replay.replay(g)
    def test_not_total_cpu_wall_or_other_seat_charge(self):
        g=copy.deepcopy(self.games[1]); g['rows'][0]['turn']['debit_ns']+=1
        with self.assertRaisesRegex(ValueError,'debit'): replay.replay(g)
    def test_balance_floor_and_late_boundaries(self):
        self.assertIsNone(replay.sample_hint(4_999_999,4_000_000))
        self.assertEqual(replay.sample_hint(5_000_000,4_000_000),replay.MS)
        self.assertIsNone(replay.sample_hint(0,1))
        self.assertTrue(replay.on_time(12,12))
        self.assertFalse(replay.on_time(13,12))
    def test_historical_no_epoch_adjusted_and_no_wdl_inference(self):
        counts=[]; diff=[]
        for game in self.games:
            _,rows=replay.replay(game)
            r=[x for x in rows if x['wire_ns'] is not None]
            counts.append(sum(x['wire_excess_ns']>0 for x in r))
            for x in r:
                self.assertGreaterEqual(x['asof_remaining_ns'],x['ceiling_wire_ns'])
                self.assertIsInstance(x['ceiling_wire_ns'],int)
                self.assertEqual(x['ceiling_wire_ns']%replay.MS,0)
                diff.append(x['wire_ns']-x['ceiling_wire_ns'])
        self.assertEqual(counts,[7,9,10])
        self.assertEqual(sorted(diff),[0]*130+[replay.MS]*26)
if __name__=='__main__': unittest.main(verbosity=2)
