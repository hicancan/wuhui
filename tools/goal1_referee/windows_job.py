"""Windows adapter group custody. Construct only on Windows. No shell or taskkill.

Spawn suspended, assign to a kill-on-close job *before* allowing native descendants to
start. Refuse to run on hosts where job assignment or resume cannot be verified.
Formal Windows qualification requires an independently leased Windows host.
"""
import ctypes as C
from ctypes import wintypes as W
import subprocess


class WinJob:
    def __init__(self):
        if C.sizeof(C.c_void_p)!=8:raise OSError("only 64-bit Windows job ABI is supported")
        self.k=C.WinDLL("kernel32",use_last_error=True)
        ptr=C.c_void_p;U=W.DWORD
        def fn(name,args,ret):
            f=getattr(self.k,name); f.argtypes=args; f.restype=ret; return f
        self.create=fn("CreateJobObjectW",[ptr,W.LPCWSTR],W.HANDLE)
        self.set=fn("SetInformationJobObject",[W.HANDLE,C.c_int,ptr,U],W.BOOL)
        self.assign=fn("AssignProcessToJobObject",[W.HANDLE,W.HANDLE],W.BOOL)
        self.terminate=fn("TerminateJobObject",[W.HANDLE,W.UINT],W.BOOL)
        self.close_handle=fn("CloseHandle",[W.HANDLE],W.BOOL)
        self.thread_snap=fn("CreateToolhelp32Snapshot",[U,U],W.HANDLE)
        self.first=fn("Thread32First",[W.HANDLE,ptr],W.BOOL)
        self.next=fn("Thread32Next",[W.HANDLE,ptr],W.BOOL)
        self.open_thread=fn("OpenThread",[U,W.BOOL,U],W.HANDLE)
        self.resume_thread=fn("ResumeThread",[W.HANDLE],U)
        self.query=fn("QueryInformationJobObject",[W.HANDLE,C.c_int,ptr,U,ptr],W.BOOL)
        self.handle=self.create(None,None)
        if not self.handle:raise C.WinError(C.get_last_error())
        # JOBOBJECT_EXTENDED_LIMIT_INFORMATION; on Win64 LimitFlags is at offset 16,
        # struct is 144 bytes. Zeroing leaves other limits unset.
        ext=C.create_string_buffer(144)
        U.from_buffer(ext,16).value=0x2000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        if not self.set(self.handle,9,ext,144):
            err=C.get_last_error();self.close();raise C.WinError(err)

    def start(self,argv,**kwargs):
        p=subprocess.Popen(argv,creationflags=0x4,**kwargs) # CREATE_SUSPENDED
        try:
            if not self.assign(self.handle,int(p._handle)):raise C.WinError(C.get_last_error())
            class ThreadEntry(C.Structure):
                _fields_=[("size",W.DWORD),("usage",W.DWORD),("tid",W.DWORD),
                          ("pid",W.DWORD),("base",W.LONG),("delta",W.LONG),("flags",W.DWORD)]
            e=ThreadEntry();e.size=C.sizeof(e)
            snap=self.thread_snap(4,0) # TH32CS_SNAPTHREAD
            if snap==C.c_void_p(-1).value:raise C.WinError(C.get_last_error())
            ids=[]
            try:
                ok=self.first(snap,C.byref(e))
                while ok:
                    if e.pid==p.pid:ids.append(e.tid)
                    e.size=C.sizeof(e);ok=self.next(snap,C.byref(e))
            finally:self.close_handle(snap)
            if len(ids)!=1:raise OSError("cannot identify exactly one suspended primary thread")
            t=self.open_thread(2,False,ids[0]) # THREAD_SUSPEND_RESUME
            if not t:raise C.WinError(C.get_last_error())
            try:
                if self.resume_thread(t)!=1:raise OSError("unexpected primary thread suspend count")
            finally:self.close_handle(t)
        except BaseException:
            p.kill();p.wait()
            for f in (p.stdin,p.stdout):
                if f is not None:f.close()
            raise
        return p

    def active(self):
        # JOBOBJECT_BASIC_ACCOUNTING_INFORMATION: 4 LARGE_INTEGERs then
        # page faults, total processes, active processes, total terminated.
        data=C.create_string_buffer(48)
        if not self.query(self.handle,1,data,48,None):raise C.WinError(C.get_last_error())
        return W.DWORD.from_buffer(data,40).value

    def kill(self):
        if self.handle and not self.terminate(self.handle,1):raise C.WinError(C.get_last_error())

    def close(self):
        if self.handle:self.close_handle(self.handle);self.handle=None
