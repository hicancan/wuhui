"""Linux-only, unscored transport preflight. Two forced cases, one short ordinary search, one child fault."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import select
import signal
import subprocess
import sys
import time

from .. import protocol
from ..rules import Board, replay


def make_cases():
    # Deterministic public synthetic positions from the standard start; no opening/answer corpus.
    board, hist = Board.initial(), []
    cases = {}
    while not board.natural_terminal():
        moves = board.legal_moves()
        if len(hist) == 3:
            cases['ordinary'] = (tuple(hist), board, moves)
        if not moves and 'pass' not in cases:
            cases['pass'] = (tuple(hist), board, ('pass',))
        if len(moves) == 1 and len(hist) > 10 and 'single' not in cases:
            cases['single'] = (tuple(hist), board, moves)
        m = moves[(5 + 7 * len(hist)) % len(moves)] if moves else 'pass'
        hist.append(m)
        board = board.play(m)
    return cases


def run_case(base, label, position, threads, hashpin, engine, fault=False):
    hist, board, legal = position
    case = base / label
    case.mkdir()
    env = {**os.environ, "GOAL1_AUDIT_DIR": str(case), "GOAL1_COLOR": board.side}
    argv = [sys.executable, '-m', 'tools.goal1_referee.egaroucid_adapter', '--native', str(engine),
            '--native-sha256', hashpin]
    game = hashlib.sha256(label.encode()).hexdigest()[:32]
    def line():
        if not select.select([p.stdout], [], [], 15)[0]:
            raise TimeoutError(label)
        raw = p.stdout.readline(4097)
        rx.write(raw)
        return raw
    def write(raw):
        tx.write(raw); p.stdin.write(raw); p.stdin.flush()
    with (case / 'wire-in.bin').open('xb', buffering=0) as tx, (case / 'wire-out.bin').open('xb', buffering=0) as rx, (case / 'adapter-stderr.bin').open('xb') as err:
        p = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=err, env=env,
                             start_new_session=True, bufsize=0)
        try:
            write(protocol.encode_hello(game, board.side, 15_000_000_000, threads, hist))
            protocol.parse_ready(line(), game)
            nativelog = case / ('egaroucid-' + board.side) / 'events.jsonl'
            if fault:
                pid = next(x['pid'] for x in map(json.loads, nativelog.read_text().splitlines()) if x['kind']=='native-ready')
                start = time.monotonic_ns()
                os.kill(pid, signal.SIGKILL)  # only the child we launched for this synthetic preflight
                # stdin intentionally stays open and no turn is sent; adapter must report native failure.
                rc = p.wait(timeout=3)
                end = time.monotonic_ns()
                tail = line()
                if rc == 0 or tail: raise ValueError('masked native failure')
                return dict(case=label, threads=threads, injected_signal='SIGKILL', rc=rc, latency_ns=end-start, score=None)
            bank = 678_432_109  # intentionally not a whole second; test the actual native receipt
            write(protocol.encode_turn(game, 1, board, bank, hist))
            move = protocol.parse_reply(line(), game, 1)
            if move not in legal: raise ValueError(f'illegal move:{move}')
            final_synced = label in ("single", "pass")
            if final_synced:
                terminal = board.play(move)
                full = tuple(hist)+(move,)
                if not terminal.natural_terminal():
                    only = terminal.legal_moves()
                    if len(only) != 1: raise ValueError("expected public forced final")
                    terminal = terminal.play(only[0])
                    full += only
                write(protocol.encode_final(game, terminal, full))
            p.stdin.close()
            rc = p.wait(timeout=3)
            if rc != 0 or line(): raise ValueError(f'bad shutdown: {rc}')
            details = list(map(json.loads, nativelog.read_text().splitlines()))
            if final_synced and not any(x['kind']=='native-final' and x['obf']==terminal.obf() for x in details):
                raise ValueError('final did not reach native process')
            e = next(x for x in details if x['kind']=='native-reply')
            if not (0 < e['dispatched_ms'] <= 678 and e['referee_bank_ns'] == bank):
                raise ValueError('whole-second rounding or wrong bank')
            return dict(case=label, threads=threads, side=board.side, opening_plies=len(hist), move=move,
                        legal=list(legal), bank_ns=bank, native_ms=e['dispatched_ms'], final_synced=final_synced, rc=rc, score=None)
        finally:
            if p.poll() is None:
                try: os.killpg(p.pid, signal.SIGKILL)
                except ProcessLookupError: pass
                p.wait()
            if not p.stdin.closed: p.stdin.close()
            p.stdout.close()


def main():
    q = argparse.ArgumentParser(description=__doc__)
    q.add_argument('--native', type=Path, required=True)
    q.add_argument('--native-sha256', required=True)
    q.add_argument('--out', type=Path, required=True)
    a = q.parse_args()
    base = a.out.resolve()
    base.mkdir(parents=True, exist_ok=False)
    engine = a.native.resolve(strict=True)
    cases = make_cases()
    rows = []
    for label, n in [('ordinary',1), ('pass',4), ('single',1), ('native-exits-idle',1)]:
        r = run_case(base, label, cases.get(label, cases['ordinary']), n, a.native_sha256, engine,
                     fault=label=='native-exits-idle')
        rows.append(r)
        print(json.dumps(r), flush=True)
    (base / 'summary.json').write_text(json.dumps(dict(formal_games=0, cases=rows), indent=2)+'\n')


if __name__=='__main__':
    main()
