import argparse
import ctypes as c
import os
from pathlib import Path
import subprocess
import time
import uuid


def threads():
    command = f"(Get-Process -Id {os.getpid()}).Threads.Count"
    output = subprocess.check_output(
        ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", command],
        creationflags=subprocess.CREATE_NO_WINDOW,
    )
    return int(output.strip())


def verify(adapter):
    library = c.WinDLL(str(adapter.resolve(strict=True)))
    get_factory = library.DStorageGetFactory
    pointer = c.c_void_p
    get_factory.argtypes = pointer, c.POINTER(pointer)
    get_factory.restype = c.c_long
    iid = c.create_string_buffer(uuid.UUID("62959d11-d45f-4884-a0a3-f7862ea243ae").bytes_le)
    factory = pointer()
    assert get_factory(iid, c.byref(factory)) == 0 and factory.value
    table = c.cast(factory, c.POINTER(c.POINTER(pointer))).contents
    release = c.WINFUNCTYPE(c.c_uint32, pointer)(table[2])
    stage = c.WINFUNCTYPE(c.c_long, pointer, c.c_uint32)(table[8])
    try:
        before = threads()
        start = time.perf_counter_ns()
        result = stage(factory, 32 << 20)
        elapsed = (time.perf_counter_ns() - start) // 1000
        after = threads()
        assert result == 0
        assert after == before, f"staging added {after - before} threads"
        print(f"DSTORAGE_INIT engine=SXNG before={before} after={after} "
              f"new_threads={after - before} elapsed_us={elapsed}")
    finally:
        release(factory)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("adapter", type=Path)
    verify(parser.parse_args().adapter)
