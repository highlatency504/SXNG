import ctypes as c
from ctypes import wintypes as w
import uuid

PTR = c.c_void_p
OUT = c.POINTER(PTR)
U8, U16, U32, U64 = c.c_uint8, c.c_uint16, c.c_uint32, c.c_uint64
HR = c.c_long

FACTORY_IID = "62959d11-d45f-4884-a0a3-f7862ea243ae"
FILE_IID = "43704f9f-27c6-4a9f-8815-d16527894df4"
UNKNOWN_IID = "00000000-0000-0000-c000-000000000046"
SYNTHETIC_IID = "7a1f0c52-3b0e-4d57-9d0c-5f6f0a7be101"

LOW, NORMAL, HIGH, REALTIME = -1, 0, 1, 2
FILE_SOURCE, MEMORY_SOURCE = 0, 1
AUTO_SUBMIT_DISABLED = 1
ZLIB = 1
MEMORY = 1 << 22


def hresult(value):
    return c.c_int32(value).value


def win32(code):
    return hresult(0x80070000 | code)


OK = 0
PENDING = hresult(0x8000000A)
NOT_IMPLEMENTED = hresult(0x80004001)
NO_INTERFACE = hresult(0x80004002)
UNEXPECTED = hresult(0x8000FFFF)
INVALID_ARGUMENT = hresult(0x80070057)
INVALID_HANDLE = win32(6)
INVALID_DATA = win32(13)
NO_ACCESS = win32(998)
LOCK_VIOLATION = win32(33)
END_OF_FILE = win32(38)


class Request(c.Structure):
    _fields_ = [("options", U64), ("destination", PTR), ("page_offset", U64), ("destination_size", U32),
                ("source", PTR), ("file_offset", U64), ("source_size", U32), ("intermediate_size", U32),
                ("tag", U64), ("name", c.c_char_p)]


class QueueDesc(c.Structure):
    _fields_ = [("source_type", U64), ("capacity", U16), ("priority", c.c_int8), ("name", c.c_char_p)]


class QueueDesc1(c.Structure):
    _fields_ = [("base", QueueDesc), ("options", U64)]


class QueueInfo(c.Structure):
    _fields_ = [("desc", QueueDesc), ("empty_slots", U16), ("until_auto_submit", U16)]


class QueueInfo1(c.Structure):
    _fields_ = [("desc", QueueDesc1), ("empty_slots", U16), ("until_auto_submit", U16)]


class RequestFailure(c.Structure):
    _fields_ = [("options", U64), ("destination", PTR), ("destination_size", U32), ("filename", c.c_wchar * 260),
                ("file_offset", U64), ("source", PTR), ("source_size", U32), ("tag", U64), ("name", c.c_char * 64)]


class StatusFailure(c.Structure):
    _fields_ = [("array", PTR), ("index", U32)]


class SignalFailure(c.Structure):
    _fields_ = [("fence", PTR), ("value", U64)]


class FailureDetail(c.Union):
    _fields_ = [("request", RequestFailure), ("status", StatusFailure), ("signal", SignalFailure)]


class FirstFailure(c.Structure):
    _fields_ = [("hresult", c.c_int32), ("command", c.c_int32), ("detail", FailureDetail)]


class ErrorRecord(c.Structure):
    _fields_ = [("count", U32), ("first", FirstFailure)]


class PriorityStats(c.Structure):
    _fields_ = [("queues", U32), ("max_queues", U32), ("opened_queues", U32), ("statuses", U32), ("fences", U32),
                ("pending", U32), ("requests", U32), ("source_bytes", U64), ("destination_bytes", U64)]


class Stats(c.Structure):
    _fields_ = [("priorities", PriorityStats * 4), ("disks", U8), ("max_disks", U8), ("opened_disks", U32),
                ("storage_pending", U32), ("storage_requests", U32), ("storage_retries", U32),
                ("storage_errors", U32), ("decompression_pending", U32), ("decompressions", U32),
                ("decompression_errors", U32), ("staging_stalls", U32), ("files", U32), ("max_files", U32),
                ("opened_files", U32), ("memory", U32), ("max_memory", U32), ("errors", U32)]


kernel = c.WinDLL("kernel32", use_last_error=True)
kernel.CreateEventW.restype = w.HANDLE
kernel.CreateEventW.argtypes = PTR, w.BOOL, w.BOOL, w.LPCWSTR
kernel.VirtualAlloc.restype = PTR
kernel.VirtualAlloc.argtypes = PTR, c.c_size_t, w.DWORD, w.DWORD
kernel.VirtualFree.argtypes = PTR, c.c_size_t, w.DWORD
kernel.WaitForSingleObject.argtypes = w.HANDLE, w.DWORD
kernel.CloseHandle.argtypes = w.HANDLE,
kernel.LockFileEx.argtypes = w.HANDLE, w.DWORD, w.DWORD, w.DWORD, w.DWORD, PTR
kernel.UnlockFileEx.argtypes = w.HANDLE, w.DWORD, w.DWORD, w.DWORD, PTR


class Overlapped(c.Structure):
    _fields_ = [("internal", c.c_size_t), ("internal_high", c.c_size_t), ("offset", U32), ("offset_high", U32),
                ("event", w.HANDLE)]


class Event:
    def __init__(self, handle=None):
        self.handle = handle or kernel.CreateEventW(None, True, False, None)
        assert self.handle

    def wait(self, milliseconds=0):
        return kernel.WaitForSingleObject(self.handle, milliseconds) == 0

    def close(self):
        kernel.CloseHandle(self.handle)


def guid(text):
    return c.create_string_buffer(uuid.UUID(text).bytes_le, 16)


class Object:
    def __init__(self, pointer):
        self.pointer = pointer
        self.table = c.cast(pointer, c.POINTER(c.POINTER(PTR))).contents

    def call(self, slot, result, types=(), *arguments):
        return c.WINFUNCTYPE(result, PTR, *types)(self.table[slot])(self.pointer, *arguments)

    def query(self, iid):
        out = PTR()
        return self.call(0, HR, (PTR, OUT), guid(iid), c.byref(out)), out

    def retain(self):
        return self.call(1, U32)

    def release(self):
        return self.call(2, U32)


class StorageFile(Object):
    def close(self):
        self.call(3, None)

    def handle(self):
        return self.call(4, w.HANDLE)


class StatusArray(Object):
    def complete(self, index):
        return self.call(3, c.c_bool, (U32,), index)

    def result(self, index):
        return self.call(4, c.c_int32, (U32,), index)


class Queue(Object):
    def __init__(self, pointer):
        super().__init__(pointer)
        self.requests = []

    def enqueue(self, request):
        self.requests.append(request)
        self.call(3, None, (PTR,), c.byref(request))

    def status(self, array, index):
        self.call(4, None, (PTR, U32), array.pointer if array else None, index)

    def signal(self, fence, value):
        self.call(5, None, (PTR, U64), fence, value)

    def submit(self):
        self.call(6, None)

    def cancel(self, mask, value):
        self.call(7, None, (U64, U64), mask, value)

    def close(self):
        self.call(8, None)

    def error_event(self):
        return Event(self.call(9, w.HANDLE))

    def error(self):
        record = ErrorRecord()
        self.call(10, None, (PTR,), c.byref(record))
        return record

    def info(self):
        info = QueueInfo()
        self.call(11, None, (PTR,), c.byref(info))
        return info

    def event(self, handle):
        self.call(12, None, (w.HANDLE,), handle)

    def info1(self):
        info = QueueInfo1()
        self.call(13, None, (PTR,), c.byref(info))
        return info


class Factory(Object):
    def __init__(self, library):
        get = library.DStorageGetFactory
        get.restype, get.argtypes = HR, (PTR, OUT)
        out = PTR()
        assert get(guid(FACTORY_IID), c.byref(out)) == OK
        super().__init__(out)

    def create_queue(self, source=FILE_SOURCE, capacity=128, priority=NORMAL, name=None, iid=SYNTHETIC_IID):
        out = PTR(1)
        desc = QueueDesc(source, capacity, priority, name)
        return self.call(3, HR, (PTR, PTR, OUT), c.byref(desc), guid(iid), c.byref(out)), out

    def create_queue1(self, source=FILE_SOURCE, capacity=128, priority=NORMAL, options=0, name=None):
        out = PTR(1)
        desc = QueueDesc1(QueueDesc(source, capacity, priority, name), options)
        return self.call(10, HR, (PTR, PTR, OUT), c.byref(desc), guid(SYNTHETIC_IID), c.byref(out)), out

    def open_file(self, path):
        out = PTR(1)
        return self.call(4, HR, (c.c_wchar_p, PTR, OUT), str(path), guid(FILE_IID), c.byref(out)), out

    def create_status_array(self, capacity):
        out = PTR(1)
        return self.call(5, HR, (U32, c.c_char_p, PTR, OUT), capacity, b"synthetic", guid(SYNTHETIC_IID),
                         c.byref(out)), out

    def staging(self, size):
        return self.call(8, HR, (U32,), size)

    def stats(self):
        stats = Stats()
        self.call(9, None, (PTR,), c.byref(stats))
        return stats


class RangeLock:
    def __init__(self, file, offset, length):
        self.handle = file.handle()
        self.length = length
        self.overlapped = Overlapped(offset=offset & 0xFFFFFFFF, offset_high=offset >> 32)
        exclusive_immediate = 3
        assert kernel.LockFileEx(self.handle, exclusive_immediate, 0, length, 0, c.byref(self.overlapped))

    def release(self):
        assert kernel.UnlockFileEx(self.handle, 0, self.length, 0, c.byref(self.overlapped))
        kernel.CloseHandle(self.handle)


FENCE_SIGNAL = c.WINFUNCTYPE(HR, PTR, U64)
REFERENCE = c.WINFUNCTYPE(U32, PTR)


class Fence:
    def __init__(self, result=OK):
        self.values = []
        self.references = 1
        self.result = result
        self.on_signal = None
        self.methods = (REFERENCE(self._retain), REFERENCE(self._release), FENCE_SIGNAL(self._signal))
        self.table = (PTR * 12)()
        for slot, method in zip((1, 2, 10), self.methods):
            self.table[slot] = c.cast(method, PTR)
        self.object = PTR(c.addressof(self.table))
        self.pointer = PTR(c.addressof(self.object))

    def _retain(self, _):
        self.references += 1
        return self.references

    def _release(self, _):
        self.references -= 1
        return self.references

    def _signal(self, _, value):
        if self.on_signal:
            self.on_signal(value)
        self.values.append(value)
        return self.result
