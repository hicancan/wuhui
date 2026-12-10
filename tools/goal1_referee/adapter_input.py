"""Cancellable, bounded, single-owner adapter input reader.

No process-wide stdin stream lock and no daemon thread. The application supplies
queue-only callbacks: on_line(bytes including LF, or b'' on EOF), on_error(exc).
"""
import os
import threading


class AdapterInput:
    def __init__(self,on_line,on_error,fd=0,max_line=4096,on_chunk=None):
        self._on_chunk=on_chunk
        self._on_line=on_line
        self._on_error=on_error
        self._fd=os.dup(fd)
        self._limit=max_line
        self._stop=threading.Event()
        self._r=self._w=None
        if os.name=="posix":
            self._r,self._w=os.pipe()
        self._thread=threading.Thread(target=self._run,name="adapter-input",daemon=False)
        self._started=False

    def start(self):
        if self._started or self._stop.is_set():raise RuntimeError("reader is single-use")
        self._thread.start()
        self._started=True
        return self

    def stop(self):
        if self._stop.is_set():return
        self._stop.set()
        if self._w is not None:os.write(self._w,b"s")
        if self._started:self._thread.join()
        for fd in (self._fd,self._r,self._w):
            if fd is not None:os.close(fd)

    def join(self,timeout=None):
        """True when the pump reached EOF, failed, or was stopped before timeout."""
        if self._started:self._thread.join(timeout)
        return not self._thread.is_alive()

    def _chunks(self):
        if os.name=="posix":
            from selectors import PollSelector, EVENT_READ
            with PollSelector() as p:
                p.register(self._fd,EVENT_READ)
                p.register(self._r,EVENT_READ)
                while not self._stop.is_set():
                    ready=p.select()
                    if self._stop.is_set():return
                    if any(k.fd==self._fd for k,_ in ready):
                        chunk=os.read(self._fd,16384)
                        yield chunk
                        if not chunk:return
            return
        if os.name!="nt":raise OSError("unsupported adapter input platform")
        import ctypes as C
        import msvcrt
        from ctypes import wintypes as W
        k=C.WinDLL("kernel32",use_last_error=True)
        peek=k.PeekNamedPipe
        peek.argtypes=[W.HANDLE,C.c_void_p,W.DWORD,C.c_void_p,C.POINTER(W.DWORD),C.c_void_p]
        peek.restype=W.BOOL
        handle=msvcrt.get_osfhandle(self._fd)
        while not self._stop.is_set():
            count=W.DWORD()
            if not peek(handle,None,0,None,C.byref(count),None):
                code=C.get_last_error()
                if code in (109,232,233):
                    yield b""
                    return
                raise C.WinError(code)
            if not count.value:
                self._stop.wait(.002)
                continue
            # Sole consumer. Read at most the number of bytes already available.
            chunk=os.read(self._fd,min(count.value,16384))
            yield chunk
            if not chunk:return

    def _run(self):
        buf=bytearray()
        framing_error=False
        try:
            for chunk in self._chunks():
                if self._stop.is_set():return
                if not chunk:
                    if buf and not framing_error:raise ValueError("partial adapter input at EOF")
                    self._on_line(b"")
                    return
                if self._on_chunk is not None:self._on_chunk(chunk)
                if framing_error:continue
                buf.extend(chunk)
                while not self._stop.is_set():
                    end=buf.find(b"\n")
                    if end>=self._limit or (end<0 and len(buf)>=self._limit):
                        self._on_error(ValueError("oversize adapter input"))
                        framing_error=True;buf.clear()
                        if self._on_chunk is None:return
                        break
                    if end<0:break
                    self._on_line(bytes(buf[:end+1]))
                    del buf[:end+1]
        except Exception as exc:
            if not self._stop.is_set():self._on_error(exc)
