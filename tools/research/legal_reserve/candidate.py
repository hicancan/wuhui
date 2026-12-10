"""Opt-in scheduling policy for a cooperative iterative search; no I/O or clocks owned.
Offer only a validated completed current-turn move at a quiescent iteration boundary.
A native that publishes no such boundary cannot use this optimisation. In particular
an Edax GTP client cannot invent a move from an ACK; by itself GTP has no snapshots.
All times are absolute monotonic ns in ONE time domain; the outer referee still owns
the real clock/capture, and an optimistic bound must not turn an overrun into a win.
"""
from dataclasses import dataclass
from typing import FrozenSet, Optional

@dataclass(frozen=True)
class Turn:
    game: str
    seq: int
    board: str  # absolute board including side-to-move

@dataclass(frozen=True)
class Snapshot:
    turn: Turn
    move: str
    completed_depth: int
    completed_at_ns: int

class LegalReserve:
    def __init__(self, turn: Turn, legal: FrozenSet[str], start_ns: int,
                 deadline_ns: int, finish_bound_ns: int):
        if not legal or "pass" in legal: raise ValueError("only turns requiring placement")
        if min(start_ns, finish_bound_ns) < 0 or deadline_ns < start_ns: raise ValueError("clock")
        self.turn,self.legal,self.start,self.deadline=turn,frozenset(legal),start_ns,deadline_ns
        self.finish=finish_bound_ns
        self.last_ns=start_ns
        self.best:Optional[Snapshot]=None
        self.sent=False

    def _tick(self, now_ns):
        if self.sent or now_ns < self.last_ns: raise ValueError("finished or stale time")
        self.last_ns=now_ns

    def completed(self, snap:Snapshot, now_ns:int):
        self._tick(now_ns)
        if (snap.turn!=self.turn or snap.move not in self.legal or snap.completed_depth < 1
            or not self.start<=snap.completed_at_ns<=now_ns
            or (self.best and (snap.completed_depth<=self.best.completed_depth
                              or snap.completed_at_ns<self.best.completed_at_ns))):
            raise ValueError("invalid completed snapshot")
        self.best=snap

    def boundary(self, now_ns:int, next_bound_ns:Optional[int], *, quiescent:bool):
        """After native search has joined, choose START, PUBLISH, or NO_SNAPSHOT.
        A proven next-work/stop bound is optional. Unknown never authorizes another
        iteration once a completed move exists. No ongoing worker is detached.
        PUBLISH means attempt now, NOT that the frame will arrive in time.
        """
        self._tick(now_ns)
        if not quiescent: raise ValueError("not a completed boundary")
        if next_bound_ns is not None and next_bound_ns<0: raise ValueError("negative bound")
        # A late decision is never a timely publication. Only the referee can flag.
        if now_ns>self.deadline: return "EXPIRED",None
        if next_bound_ns is not None and now_ns+next_bound_ns+self.finish<=self.deadline:
            return "START",None
        if self.best is None: return "NO_SNAPSHOT",None
        self.sent=True
        return "PUBLISH",self.best.move
