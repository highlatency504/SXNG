import argparse
import ctypes
from ctypes import wintypes
from pathlib import Path
import statistics


PAGE_COUNT = 8192
PAGE_BYTES = 65536
BYTES = PAGE_COUNT * PAGE_BYTES
SIZE_T = ctypes.c_size_t
PAGE_POINTER = ctypes.POINTER(SIZE_T)
INVALID_HANDLE = ctypes.c_void_p(-1).value


class PerformanceInformation(ctypes.Structure):
    _fields_ = [
        ("cb", wintypes.DWORD),
        *((name, SIZE_T) for name in (
            "commit_total", "commit_limit", "commit_peak", "physical_total",
            "physical_available", "system_cache", "kernel_total", "kernel_paged",
            "kernel_nonpaged", "page_size",
        )),
        ("handle_count", wintypes.DWORD),
        ("process_count", wintypes.DWORD),
        ("thread_count", wintypes.DWORD),
    ]


def bind(dll, name, result, *arguments):
    function = getattr(dll, name)
    function.restype = result
    function.argtypes = arguments
    return function


def measure(commit_bytes, reserve, release):
    before = commit_bytes()
    allocation = reserve()
    try:
        return (commit_bytes() - before) / (1 << 20)
    finally:
        if not release(allocation):
            raise ctypes.WinError(ctypes.get_last_error())


def compare(path):
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    xmem = ctypes.WinDLL(str(path.resolve(strict=True)), use_last_error=True)
    info = bind(kernel, "K32GetPerformanceInfo", wintypes.BOOL,
                ctypes.POINTER(PerformanceInformation), wintypes.DWORD)
    mapping = bind(kernel, "CreateFileMappingW", wintypes.HANDLE, wintypes.HANDLE, wintypes.LPVOID,
                   wintypes.DWORD, wintypes.DWORD, wintypes.DWORD, wintypes.LPCWSTR)
    close = bind(kernel, "CloseHandle", wintypes.BOOL, wintypes.HANDLE)
    allocate = bind(xmem, "XMemAllocatePhysicalPages", wintypes.BOOL, ctypes.c_uint64, PAGE_POINTER, PAGE_POINTER)
    free = bind(xmem, "XMemFreePhysicalPages", wintypes.BOOL, SIZE_T, PAGE_POINTER)
    memory = PerformanceInformation()
    pages = (SIZE_T * PAGE_COUNT)()
    count = SIZE_T(PAGE_COUNT)

    def commit_bytes():
        if not info(ctypes.byref(memory), ctypes.sizeof(memory)):
            raise ctypes.WinError(ctypes.get_last_error())
        return memory.commit_total * memory.page_size

    def eager():
        handle = mapping(INVALID_HANDLE, None, 0x08000004, BYTES >> 32, BYTES & 0xFFFFFFFF, None)
        if not handle:
            raise ctypes.WinError(ctypes.get_last_error())
        return handle

    def deferred():
        if not allocate(0x280, ctypes.byref(count), pages):
            raise ctypes.WinError(ctypes.get_last_error())
        return pages

    variants = [("win32_sec_commit", eager, close), ("sxng_sec_reserve", deferred, lambda p: free(PAGE_COUNT, p))]
    results = {name: [] for name, _, _ in variants}
    for name, reserve, release in variants:
        measure(commit_bytes, reserve, release)
    for repetition in range(3):
        order = variants if repetition % 2 == 0 else reversed(variants)
        for name, reserve, release in order:
            results[name].append(measure(commit_bytes, reserve, release))
    for name, values in results.items():
        print(f"{name} pages={PAGE_COUNT} commit_mib={values} median_mib={statistics.median(values):.3f}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("xmem", type=Path)
    compare(parser.parse_args().xmem)
