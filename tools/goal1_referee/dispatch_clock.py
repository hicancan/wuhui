"""Integer transport budgeting; referee still owns the end-to-end deadline."""
import time


def clock_info():
    clock = time.get_clock_info("perf_counter")
    return {"source": "perf_counter_ns", "implementation": clock.implementation,
            "resolution_seconds": clock.resolution}


def available_ns(bank_ns, received_ns, sampled_ns, quantum_ns, *, deadline_ns=None):
    """Consume observed setup time and floor to the native wire quantum."""
    if sampled_ns < received_ns:
        raise ValueError("dispatch clock moved backward")
    if quantum_ns <= 0 or bank_ns < 0:
        raise ValueError("invalid transport budget")
    remaining = max(0, bank_ns - (sampled_ns - received_ns))
    if deadline_ns is not None:
        if not 0 <= deadline_ns-bank_ns <= received_ns:
            raise ValueError("absolute deadline inconsistent with receipt")
        remaining = min(remaining, max(0, deadline_ns-sampled_ns))
    return (remaining // quantum_ns) * quantum_ns
