import argparse
import ctypes as c
from ctypes import wintypes as w
import json
from pathlib import Path
from statistics import median
import subprocess
import sys
import time


PAGE = 65536
COUNT = 64
MEM_RELEASE = 0x8000
MEM_COALESCE_PLACEHOLDERS = 1
PTR = c.c_void_p
SIZE = c.c_size_t
PAGE_POINTER = c.POINTER(SIZE)


def bind(dll, name, result, *arguments):
    function = getattr(dll, name)
    function.restype = result
    function.argtypes = arguments
    return function


def check(condition):
    if not condition:
        raise c.WinError(c.get_last_error())


def sample(dll_path, samples):
    xmem = c.WinDLL(str(dll_path), use_last_error=True)
    kernel = c.WinDLL("kernel32", use_last_error=True)
    configure = bind(xmem, "SxngConfigureGraphicsAddressSpace", c.c_int32, PTR, PTR)
    reserve = bind(xmem, "XMemVirtualAlloc", PTR, PTR, SIZE, w.DWORD, c.c_uint64, w.DWORD)
    allocate = bind(xmem, "XMemAllocatePhysicalPages", w.BOOL, c.c_uint64, PAGE_POINTER, PAGE_POINTER)
    release = bind(xmem, "XMemFreePhysicalPages", w.BOOL, SIZE, PAGE_POINTER)
    map_pages = bind(xmem, "XMemMapPhysicalPages", PTR, PTR, SIZE, PAGE_POINTER)
    free = bind(kernel, "VirtualFree", w.BOOL, PTR, SIZE, w.DWORD)
    low, high = c.c_uint64(), c.c_uint64()
    check(configure(c.byref(low), c.byref(high)) == 0)
    base = reserve(None, COUNT * PAGE, 0x42000, 7, 1)
    check(base)
    pages, count = (SIZE * COUNT)(), SIZE(COUNT)
    allocated = False
    try:
        check(allocate(0, c.byref(count), pages))
        allocated = True
        initial = pages
        rotated = (SIZE * COUNT)(*pages[1:], pages[0])
        check(map_pages(base, COUNT, initial) == base)
        for index in range(COUNT):
            c.c_uint8.from_address(base + index * PAGE).value = index

        measurements = {"equivalent": [], "rotating": []}
        for iteration in range(50 + samples):
            for name in ("equivalent", "rotating") if iteration % 2 == 0 else ("rotating", "equivalent"):
                check(map_pages(base, COUNT, initial) == base)
                order = initial if name == "equivalent" else rotated
                begin = time.perf_counter_ns()
                mapped = map_pages(base, COUNT, order)
                elapsed = time.perf_counter_ns() - begin
                check(mapped == base)
                expected = list(range(COUNT))
                if name == "rotating":
                    expected = expected[1:] + expected[:1]
                actual = [c.c_uint8.from_address(base + index * PAGE).value for index in range(COUNT)]
                if actual != expected:
                    raise RuntimeError(f"{name} mapping produced incorrect data")
                if iteration >= 50:
                    measurements[name].append(elapsed)
        return {
            name: {
                "p50_ns": sorted(values)[(len(values) - 1) // 2],
                "p99_ns": sorted(values)[(99 * len(values) + 99) // 100 - 1],
            }
            for name, values in measurements.items()
        }
    finally:
        if allocated:
            check(map_pages(base, COUNT, None) == base)
            check(release(COUNT, pages))
        free(base, COUNT * PAGE, MEM_RELEASE | MEM_COALESCE_PLACEHOLDERS)
        check(free(base, 0, MEM_RELEASE))


def benchmark(baseline, candidate, samples, rounds):
    results = {"baseline": [], "candidate": []}
    for iteration in range(rounds):
        order = [("baseline", baseline), ("candidate", candidate)]
        for label, dll in order if iteration % 2 == 0 else reversed(order):
            output = subprocess.check_output(
                [sys.executable, "-B", __file__, "--sample", str(dll), "--samples", str(samples)],
                text=True, timeout=60,
            )
            results[label].append(json.loads(output))
    for mode in ("equivalent", "rotating"):
        print(json.dumps({
            "mode": mode, "pages": COUNT, "samples": samples, "rounds": rounds,
            **{
                label: {metric: median(trial[mode][metric] for trial in trials)
                        for metric in ("p50_ns", "p99_ns")}
                for label, trials in results.items()
            },
        }), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("baseline", nargs="?", type=Path)
    parser.add_argument("candidate", nargs="?", type=Path)
    parser.add_argument("--sample", type=Path)
    parser.add_argument("--samples", type=int, default=400)
    parser.add_argument("--rounds", type=int, default=5)
    args = parser.parse_args()
    if args.samples < 1 or args.rounds < 1:
        parser.error("samples and rounds must be positive")
    if args.sample:
        print(json.dumps(sample(args.sample.resolve(strict=True), args.samples)))
    elif args.baseline and args.candidate:
        benchmark(args.baseline.resolve(strict=True), args.candidate.resolve(strict=True), args.samples, args.rounds)
    else:
        parser.error("baseline and candidate DLLs are required")
