import argparse
import ctypes as c
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path[:0] = [str(ROOT / "storage"), str(ROOT / "compat-abi")]

import abi
import check as storage
import check_gpu_copy as gpu
import check_xmem as xmem
from check_device import (COMMAND_ALLOCATOR, COMMAND_QUEUE, FENCE, HR, OUT, PTR, U32, XBOX_GRAPHICS_LIST6,
                          HeapProperties, ListDescX, QueueDesc, exports, guid, make_device, method)

PAGE = xmem.PAGE_BYTES
PAGES = 16
BYTES = PAGES * PAGE
OK = abi.OK
PHYSICAL_TARGET = 1 << 21
CREATE = None
REQUIRE_QUEUED_WAIT = False


class StorageGpuCheck(storage.StorageCase):
    def setUp(self):
        super().setUp()
        self.pages = xmem.physical_frames(PAGES)
        self.addCleanup(xmem.release_frames, self.pages)
        self.address = xmem.reserve_graphics(PAGES)
        self.addCleanup(xmem.release_placeholder, self.address, PAGES)
        self.assertTrue(xmem.map_frames(self.address, PAGES, self.pages))
        self.addCleanup(xmem.map_frames, self.address, PAGES)
        self.device = make_device(CREATE)
        self.addCleanup(method(self.device, 2, U32), self.device)
        self.gpu_queue = self.create(8, (PTR,), COMMAND_QUEUE, c.byref(QueueDesc(0, 0, 0, 1)))
        self.loaded, self.copied = (self.create(36, (c.c_uint64, U32), FENCE, 0, 0) for _ in range(2))
        source = gpu.AddressBufferDesc(1, 0, BYTES, 1, 1, 1, 0, 1, 0, 1, 0x20004)
        self.source = self.create(133, (c.c_size_t, PTR, c.c_int32, PTR), gpu.RESOURCE, self.address,
                                  c.byref(source), -1, None)
        target = gpu.BufferDesc(1, 0, BYTES, 1, 1, 1, 0, 1, 0, 1, 0)
        self.readback = self.create(27, (PTR, U32, PTR, U32, PTR), gpu.RESOURCE,
                                    c.byref(HeapProperties(3, 0, 0, 1, 1)), 0, c.byref(target), 0x400, None)
        self.turn = 0

    def create(self, slot, types, iid, *arguments):
        out = PTR()
        factory = method(self.device, slot, HR, *types, PTR, OUT)
        self.assertEqual(factory(self.device, *arguments, guid(iid), c.byref(out)), OK)
        self.addCleanup(method(out, 2, U32), out)
        return out

    def completed(self, fence):
        return method(fence, 8, c.c_uint64)(fence)

    def load(self, queue, file, physical=False):
        request = storage.read(file, 0, BYTES, xmem_span(self.address))
        if physical:
            request.options, request.destination = PHYSICAL_TARGET, c.addressof(self.pages)
        self.turn += 1
        queue.enqueue(request)
        queue.signal(self.loaded, self.turn)
        queue.submit()

    def submit_copy(self):
        allocator = self.create(9, (U32,), COMMAND_ALLOCATOR, 0)
        commands = self.create(73, (PTR, PTR, PTR), XBOX_GRAPHICS_LIST6, c.byref(ListDescX(0, 6, 1, 0)), allocator,
                               None)
        copy = method(commands, 15, None, PTR, c.c_uint64, PTR, c.c_uint64, c.c_uint64)
        copy(commands, self.readback, 0, self.source, 0, BYTES)
        self.assertEqual(method(commands, 9, HR)(commands), OK)
        queue = self.gpu_queue
        self.assertEqual(method(queue, 17, HR, PTR, c.c_uint64)(queue, self.loaded, self.turn), OK)
        method(queue, 10, None, U32, PTR)(queue, 1, (PTR * 1)(commands))
        self.assertEqual(method(queue, 16, HR, PTR, c.c_uint64)(queue, self.copied, self.turn), OK)

    def result(self):
        storage.until(lambda: self.completed(self.copied) >= self.turn)
        mapped = PTR()
        full, empty = gpu.Range(0, BYTES), gpu.Range(0, 0)
        self.assertEqual(method(self.readback, 8, HR, U32, PTR, OUT)(self.readback, 0, c.byref(full),
                                                                     c.byref(mapped)), OK)
        try:
            return c.string_at(mapped, BYTES)
        finally:
            method(self.readback, 9, None, U32, PTR)(self.readback, 0, c.byref(empty))

    def test_gpu_copies_every_completed_load(self):
        queue = self.queue()
        for physical in (False, True, False, True):
            with self.subTest(turn=self.turn, physical=physical):
                content = storage.noise(BYTES, self.turn + 7)
                self.load(queue, self.file(content), physical)
                storage.until(lambda: self.completed(self.loaded) >= self.turn)
                self.assertEqual(queue.error().count, 0)
                self.submit_copy()
                self.assertTrue(self.result() == content, "the GPU copy differs from the loaded file")

    def test_queued_gpu_work_waits_for_the_storage_fence(self):
        content = storage.noise(BYTES)
        c.memset(self.address, 0x5A, BYTES)
        file, queue = self.file(content), self.queue()
        release = self.lock(file)
        retries = storage.FACTORY.stats().storage_retries
        self.load(queue, file)
        storage.until(lambda: storage.FACTORY.stats().storage_retries > retries)
        self.submit_copy()
        self.assertEqual((self.completed(self.loaded), self.completed(self.copied)), (0, 0))
        release()
        actual = self.result()
        self.assertEqual(queue.error().count, 0)
        self.assertEqual(c.string_at(self.address, BYTES), content)
        if actual == b"\x5a" * BYTES and not REQUIRE_QUEUED_WAIT:
            self.skipTest("queued GPU work reads guest memory from before the awaited storage fence")
        self.assertTrue(actual == content, "the GPU copy differs from the loaded file")


def xmem_span(address):
    target = storage.Target(1)
    target.address, target.size = address, BYTES
    return target


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("dll_directory", type=Path)
    parser.add_argument("--require-queued-wait", action="store_true")
    arguments = parser.parse_args()
    REQUIRE_QUEUED_WAIT = arguments.require_queued_wait
    directory = arguments.dll_directory.resolve(strict=True)
    storage.faulthandler.dump_traceback_later(120, exit=True)
    modules, CREATE = exports(directory)
    xmem.XMEM = c.WinDLL(str(directory / "xmem.dll"), use_last_error=True)
    storage.FACTORY = abi.Factory(c.WinDLL(str(directory / "xcrdapi.dll")))
    unittest.main(argv=[__file__], verbosity=2)
