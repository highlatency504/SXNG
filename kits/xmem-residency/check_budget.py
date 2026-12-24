import argparse
from concurrent.futures import ThreadPoolExecutor
import ctypes as c
from ctypes import wintypes as w
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "compat-abi"))
import check_xmem as x


MIB = 1 << 20
QUANTUM = 2 * MIB
PAGE = 4096
STANDARD = 24 * MIB
GRAPHICS = 8 * MIB
ERROR_NOT_ENOUGH_MEMORY = 8
PTR = c.c_void_p


class WorkingSet(c.Structure):
    _fields_ = [
        ("title_limit", x.SIZE_T), ("title_used", x.SIZE_T),
        ("tools_limit", x.SIZE_T), ("tools_used", x.SIZE_T),
        ("stack_used", c.c_uint32), ("physical_pages", c.c_uint32),
        ("gpu_optimal_limit", x.SIZE_T), ("gpu_optimal_used", x.SIZE_T),
        ("tools_gpu_optimal_limit", x.SIZE_T), ("tools_gpu_optimal_used", x.SIZE_T),
        ("kernel_pool_used", c.c_uint32), ("kernel_pool_limit", c.c_uint32),
    ]


class BudgetCheck(unittest.TestCase):
    def test_title_budget_and_tracked_usage(self):
        configure = x.bind("SxngConfigureXMemBudget", c.c_int32, x.SIZE_T, x.SIZE_T)
        working = x.bind("XMemGetWorkingSetStatistics", w.BOOL, w.DWORD, PTR)
        transfer = x.bind("XMemTransferMemory", w.BOOL, w.DWORD, x.SIZE_T)
        self.assertEqual(c.sizeof(WorkingSet), 80)
        guard = c.create_string_buffer(b"\xa5" * 80, 80)
        self.assertFalse(working(0, guard))
        self.assertEqual(c.get_last_error(), x.NOT_SUPPORTED)
        self.assertEqual(guard.raw, b"\xa5" * 80)
        self.assertFalse(transfer(0, 1))
        self.assertEqual(c.get_last_error(), x.NOT_SUPPORTED)
        self.assertEqual(configure(0, 0), x.INVALID_ARGUMENT)
        self.assertEqual(configure((1 << 64) - 1, 1), x.INVALID_ARGUMENT)
        self.assertEqual(configure(STANDARD, GRAPHICS), 0)
        self.assertEqual(configure(STANDARD, GRAPHICS), 0)
        self.assertEqual(configure(STANDARD + 1, GRAPHICS), x.INVALID_ARGUMENT)
        self.assertFalse(working(0, None))
        self.assertEqual(c.get_last_error(), x.INVALID_PARAMETER)
        unaligned = c.create_string_buffer(b"\xa5" * 81, 81)
        self.assertFalse(working(0, c.byref(unaligned, 1)))
        self.assertEqual(c.get_last_error(), x.INVALID_PARAMETER)
        self.assertEqual(unaligned.raw, b"\xa5" * 81)

        def snapshot(which=0):
            output = WorkingSet()
            self.assertTrue(working(which, c.byref(output)), c.get_last_error())
            self.assertEqual(output.gpu_optimal_limit, GRAPHICS)
            self.assertEqual(output.tools_limit, 0)
            self.assertEqual(output.tools_used, 0)
            self.assertEqual(output.gpu_optimal_used, 0)
            return output

        initial = snapshot()
        self.assertEqual(initial.title_limit, STANDARD + GRAPHICS)
        self.assertEqual(snapshot(0x20000001).title_used, initial.title_used)
        allocate = x.bind("XMemAllocDefault", PTR, x.SIZE_T, c.c_uint64)
        free = x.bind("XMemFreeDefault", None, PTR, c.c_uint64)
        virtual = x.bind("XMemVirtualAlloc", PTR, PTR, x.SIZE_T, w.DWORD, c.c_uint64, w.DWORD)
        cpu = allocate(317, 0)
        committed = virtual(None, PAGE + 1, x.MEM_RESERVE_COMMIT, 0, x.PAGE_READWRITE)
        reserved = virtual(None, 3 * PAGE, x.MEM_RESERVE, 0, x.PAGE_READWRITE)
        graphics = x.reserve_graphics(2)
        pages = x.physical_frames(3)
        replacement = None
        try:
            self.assertTrue(cpu and committed and reserved)
            after = x.memory_statistics()
            self.assertEqual(after.virtual_allocations, 2)
            self.assertEqual(after.virtual_committed_bytes, 2 * PAGE)
            self.assertEqual(after.live_physical_pages, 3)
            self.assertEqual(snapshot().title_used, initial.title_used + 317 + 2 * PAGE + 3 * x.PAGE_BYTES)

            self.assertEqual(x.WIN32.VirtualAlloc(reserved + PAGE, PAGE, 0x1000, x.PAGE_READWRITE), reserved + PAGE)
            self.assertEqual(x.memory_statistics().virtual_committed_bytes, 3 * PAGE)
            self.assertEqual(snapshot().title_used, initial.title_used + 317 + 3 * PAGE + 3 * x.PAGE_BYTES)
            self.assertEqual(x.map_frames(graphics, 2, (x.SIZE_T * 2)(pages[0], pages[0])), graphics)
            self.assertEqual(snapshot().title_used, initial.title_used + 317 + 3 * PAGE + 3 * x.PAGE_BYTES)
            self.assertTrue(x.release_frames(pages))
            self.assertEqual(x.memory_statistics().held_physical_pages, 1)
            self.assertEqual(snapshot().title_used, initial.title_used + 317 + 3 * PAGE + x.PAGE_BYTES)
            self.assertEqual(x.map_frames(graphics, 1), graphics)
            self.assertEqual(snapshot().title_used, initial.title_used + 317 + 3 * PAGE + x.PAGE_BYTES)
            self.assertEqual(x.map_frames(graphics + x.PAGE_BYTES, 1), graphics + x.PAGE_BYTES)
            self.assertEqual(snapshot().title_used, initial.title_used + 317 + 3 * PAGE)

            self.assertTrue(x.WIN32.VirtualFree(reserved, 0, x.MEM_RELEASE))
            previous = reserved
            reserved = None
            replacement = x.WIN32.VirtualAlloc(previous, PAGE, x.MEM_RESERVE_COMMIT, x.PAGE_READWRITE)
            self.assertEqual(replacement, previous)
            self.assertEqual(x.memory_statistics().virtual_committed_bytes, 2 * PAGE)
            self.assertEqual(snapshot().title_used, initial.title_used + 317 + 2 * PAGE)
        finally:
            x.map_frames(graphics, 2)
            x.release_frames(pages)
            self.assertTrue(x.release_placeholder(graphics, 2))
            for address in (replacement, reserved, committed):
                if address:
                    self.assertTrue(x.WIN32.VirtualFree(address, 0, x.MEM_RELEASE))
            free(cpu, 0)
        self.assertEqual(snapshot().title_used, initial.title_used)

        self.assertTrue(transfer(0, 1))
        self.assertEqual(snapshot().title_limit, STANDARD + GRAPHICS - QUANTUM)
        self.assertTrue(transfer(0, QUANTUM + 1))
        remaining = STANDARD - 3 * QUANTUM
        self.assertEqual(snapshot().title_limit, remaining + GRAPHICS)
        self.assertFalse(transfer(1, 1))
        self.assertEqual(c.get_last_error(), x.NOT_SUPPORTED)
        self.assertFalse(transfer(0, (1 << 64) - 1))
        self.assertEqual(c.get_last_error(), x.INVALID_PARAMETER)
        self.assertFalse(transfer(0, remaining + 1))
        self.assertEqual(c.get_last_error(), ERROR_NOT_ENOUGH_MEMORY)
        self.assertEqual(configure(STANDARD, GRAPHICS), 0)
        self.assertEqual(snapshot().title_limit, remaining + GRAPHICS)

        def surrender(_):
            value = transfer(0, QUANTUM)
            return value, c.get_last_error()

        requests = remaining // QUANTUM + 3
        with ThreadPoolExecutor(max_workers=8) as workers:
            outcomes = list(workers.map(surrender, range(requests)))
        self.assertEqual(sum(bool(value) for value, _ in outcomes), remaining // QUANTUM)
        self.assertTrue(all(error == ERROR_NOT_ENOUGH_MEMORY for value, error in outcomes if not value))
        self.assertEqual(snapshot().title_limit, GRAPHICS)
        self.assertTrue(transfer(98, 0))
        self.assertEqual(snapshot().title_limit, GRAPHICS)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("xmem", type=Path)
    args = parser.parse_args()
    x.XMEM = c.WinDLL(str(args.xmem.resolve(strict=True)), use_last_error=True)
    unittest.main(argv=[__file__], verbosity=2)
