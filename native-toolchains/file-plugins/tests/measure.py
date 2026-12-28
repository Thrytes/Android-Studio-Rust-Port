"""Windows process counters and warm startup latency. Run with python -B."""
import ctypes as ct
import json
import platform
import statistics
from pathlib import Path
from wire import Client

class Counters(ct.Structure):
    _fields_ = [("cb",ct.c_uint32), ("faults",ct.c_uint32)] + [
        (field,ct.c_size_t) for field in
        "peak working_set peak_pool pool peak_nonpaged nonpaged pagefile peak_pagefile private".split()
    ]

def memory(client,stage):
    data=Counters()
    data.cb=ct.sizeof(data)
    handle=ct.c_void_p(int(client.proc._handle))
    if not ct.windll.psapi.GetProcessMemoryInfo(handle,ct.byref(data),data.cb):
        raise ct.WinError()
    print(stage, "working set",data.working_set,"private",data.private,"bytes")

print(platform.platform(),platform.processor())
runs=[]
for _ in range(9):
    with Client() as c:
        runs.append(c.elapsed)
print("initialize ms",runs,"median",statistics.median(runs))
with Client() as c:
    memory(c,"initialized")
    sizes={}
    for name in json.loads(Path("tests/cases.json").read_text(encoding="utf8")):
        data=Path("fixtures",name).read_bytes()
        sizes[name]=len(data)
        assert not c.update("didOpen","file:///D:/demo/"+name,version=1,text=data.decode())
    memory(c,"open")
    for name in sizes:
        assert not c.update("didClose","file:///D:/demo/"+name)
    memory(c,"closed")
    print("fixture bytes",sizes,sum(sizes.values()))
