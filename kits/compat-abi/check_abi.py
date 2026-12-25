import argparse
import ctypes as c
from pathlib import Path
import struct
import tempfile
import unittest
import uuid


DIRECTORY = None
PTR = c.c_void_p
OUT = c.POINTER(PTR)
U32 = c.c_uint32
U64 = c.c_uint64
HR = c.c_long
OK = 0
NOT_IMPLEMENTED = -2147467263
NO_INTERFACE = -2147467262
INVALID_ARGUMENT = -2147024809
OUT_OF_MEMORY = -2147024882
ERROR_NOT_SUPPORTED = 50

EXPORTS = {
    "d3d12_xs": ["D3D12ConfigureVirtualMemoryX", "D3D12SerializeVersionedRootSignature",
                 "D3D12CreateRootSignatureDeserializer", "D3D12XboxCreateDevice"],
    "chad": ["XDspActivate", "XDspConnectWithMaximumStreamLimit", "XDspDeactivate", "XDspDisconnect", "XDspSubmitCommand"],
    "xg_xs": ["XGCreateTextureComputer", "XGSuggestSwizzleMode"],
    "xcrdapi": ["DStorageGetFactory"],
    "xapu": ["XApuConnect", "XApuDequeueResult", "XApuDisconnect", "XApuEnqueueCommand", "XApuGetResultCount"],
    "acphal": ["AcpHalAllocateShapeContexts", "AcpHalCreate", "AcpHalReleaseShapeContexts", "ApuAlloc",
               "ApuCreateHeap", "ApuFree", "ApuIsVirtualAddressValid", "ApuMapApuAddress", "ApuMapVirtualAddress"],
}


class VirtualConfig(c.Structure):
    _fields_ = [("flags", U32), ("table_pages", U32), ("preserved", U32), ("low", U64), ("high", U64)]


class RootDesc(c.Structure):
    _fields_ = [("parameter_count", U32), ("parameters", PTR), ("sampler_count", U32), ("samplers", PTR), ("flags", U32)]


class VersionedRoot(c.Structure):
    _fields_ = [("version", U32), ("desc", RootDesc)]


class TextureDesc(c.Structure):
    _fields_ = [("dimension", U32), ("alignment", U64), ("width", U64), ("height", U32),
                ("array", c.c_uint16), ("mips", c.c_uint16), ("format", U32), ("samples", U32),
                ("quality", U32), ("layout", U32), ("flags", U32)]


def bind(dll, name, result, *arguments):
    function = getattr(dll, name)
    function.restype = result
    function.argtypes = arguments
    return function


def blob_bytes(blob):
    table = c.cast(blob, c.POINTER(c.POINTER(PTR))).contents
    release = c.WINFUNCTYPE(U32, PTR)(table[2])
    pointer = c.WINFUNCTYPE(PTR, PTR)(table[3])
    size = c.WINFUNCTYPE(c.c_size_t, PTR)(table[4])
    try:
        return c.string_at(pointer(blob), size(blob))
    finally:
        release(blob)


class CompatibilityAbiCheck(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.dll = {name: c.WinDLL(str(DIRECTORY / f"{name}.dll"), use_last_error=True) for name in EXPORTS}

    def test_exact_guest_symbols(self):
        for module, symbols in EXPORTS.items():
            for symbol in symbols:
                with self.subTest(module=module, symbol=symbol):
                    self.assertIsNotNone(getattr(self.dll[module], symbol))

    def test_root_signature_matches_the_desktop_serializer(self):
        self.assertEqual(c.sizeof(VersionedRoot), 48)
        desktop = c.WinDLL("d3d12.dll", winmode=0x800)
        desc = VersionedRoot(2, RootDesc(0, None, 0, None, 1))
        blobs = []
        for dll in (self.dll["d3d12_xs"], desktop):
            serialize = bind(dll, "D3D12SerializeVersionedRootSignature", HR, c.POINTER(VersionedRoot), OUT, OUT)
            blob = PTR()
            message = PTR()
            self.assertEqual(serialize(c.byref(desc), c.byref(blob), c.byref(message)), OK)
            self.assertFalse(message.value)
            blobs.append(blob_bytes(blob))
        self.assertTrue(blobs[0].startswith(b"DXBC"))
        self.assertEqual(blobs[0], blobs[1])

    def test_deserializer_round_trip(self):
        dll = self.dll["d3d12_xs"]
        serialize = bind(dll, "D3D12SerializeVersionedRootSignature", HR, c.POINTER(VersionedRoot), OUT, OUT)
        desc = VersionedRoot(1, RootDesc(0, None, 0, None, 1))
        blob = PTR()
        self.assertEqual(serialize(c.byref(desc), c.byref(blob), None), OK)
        buffer = blob_bytes(blob)
        iid = c.create_string_buffer(uuid.UUID("34ab647b-3cc8-46ac-841b-c0965645c046").bytes_le)
        deserializer = PTR()
        deserialize = bind(dll, "D3D12CreateRootSignatureDeserializer", HR, PTR, c.c_size_t, PTR, OUT)
        self.assertEqual(deserialize(buffer, len(buffer), iid, c.byref(deserializer)), OK)
        self.assertTrue(deserializer.value)
        table = c.cast(deserializer, c.POINTER(c.POINTER(PTR))).contents
        release = c.WINFUNCTYPE(U32, PTR)(table[2])
        get_desc = c.WINFUNCTYPE(c.POINTER(RootDesc), PTR)(table[3])
        try:
            restored = get_desc(deserializer).contents
            self.assertEqual((restored.parameter_count, restored.sampler_count, restored.flags), (0, 0, 1))
        finally:
            release(deserializer)
        rejected = PTR(1)
        self.assertEqual(deserialize(None, 0, iid, c.byref(rejected)), INVALID_ARGUMENT)
        self.assertIsNone(rejected.value)

    def test_graphics_failures_do_not_return_a_desktop_device(self):
        dll = self.dll["d3d12_xs"]
        config = VirtualConfig()
        configure = bind(dll, "D3D12ConfigureVirtualMemoryX", HR, c.POINTER(VirtualConfig))
        self.assertEqual(configure(c.byref(config)), OK)
        self.assertGreater(config.low, 0)
        self.assertGreater(config.high, config.low)
        config.table_pages = 1
        config.low = 17
        self.assertEqual(configure(c.byref(config)), NOT_IMPLEMENTED)
        self.assertEqual(config.low, 17)
        out = PTR(1)
        create = bind(dll, "D3D12XboxCreateDevice", HR, PTR, PTR, PTR, OUT)
        self.assertEqual(create(None, None, None, c.byref(out)), INVALID_ARGUMENT)
        self.assertIsNone(out.value)
        serialize = bind(dll, "D3D12SerializeVersionedRootSignature", HR, c.POINTER(VersionedRoot), OUT, OUT)
        desc = VersionedRoot(2, RootDesc(0, None, 0, None, 0x80000000))
        out = PTR(1)
        self.assertEqual(serialize(c.byref(desc), c.byref(out), None), NOT_IMPLEMENTED)
        self.assertIsNone(out.value)

    def test_graphics_configuration_and_xmem_share_an_address_space(self):
        xmem = c.WinDLL(str(DIRECTORY / "xmem.dll"), use_last_error=True)
        configure = bind(self.dll["d3d12_xs"], "D3D12ConfigureVirtualMemoryX", HR, c.POINTER(VirtualConfig))
        allocate = bind(xmem, "XMemVirtualAlloc", PTR, PTR, c.c_size_t, U32, U64, U32)
        free = bind(c.WinDLL("kernel32", use_last_error=True), "VirtualFree", c.c_int, PTR, c.c_size_t, U32)
        config = VirtualConfig(0, 4, 0)
        self.assertEqual(configure(c.byref(config)), OK)
        self.assertEqual((config.flags, config.table_pages, config.preserved), (0, 4, 0))
        repeat = VirtualConfig(0, 4, 0)
        self.assertEqual(configure(c.byref(repeat)), OK)
        self.assertEqual((repeat.low, repeat.high), (config.low, config.high))
        for flags, kind, protection, alignment, low, high in (
            (3, 0x3000, 4, 65536, 1 << 32, 1 << 40),
            (7, 0x3000, 4, 65536, config.low, 1 << 32),
            (0x1003, 0x3000, 4, 65536, 1 << 32, 1 << 46),
            (0x183, 0x20003000, 0x22004, 1 << 21, 1 << 32, 1 << 40),
            (0x283, 0x20003000, 0x2404, 1 << 21, 1 << 32, 1 << 40),
        ):
            with self.subTest(flags=flags):
                address = allocate(None, 4096, kind, flags, protection)
                self.assertTrue(address, c.get_last_error())
                try:
                    self.assertGreaterEqual(address, low)
                    self.assertLess(address + 4095, high)
                    self.assertGreaterEqual(address, config.low)
                    self.assertLessEqual(address + 4095, config.high)
                    self.assertEqual(address % alignment, 0)
                    c.c_uint32.from_address(address).value = 0x534E4758
                    self.assertEqual(c.c_uint32.from_address(address).value, 0x534E4758)
                finally:
                    self.assertTrue(free(address, 0, 0x8000))

    def test_large_graphics_window_stays_uncommitted(self):
        xmem = c.WinDLL(str(DIRECTORY / "xmem.dll"), use_last_error=True)
        configure = bind(self.dll["d3d12_xs"], "D3D12ConfigureVirtualMemoryX", HR, c.POINTER(VirtualConfig))
        allocate = bind(xmem, "XMemVirtualAlloc", PTR, PTR, c.c_size_t, U32, U64, U32)
        query = bind(xmem, "XMemVirtualQuery", c.c_int, PTR, PTR, PTR)
        free = bind(c.WinDLL("kernel32", use_last_error=True), "VirtualFree", c.c_int, PTR, c.c_size_t, U32)
        config = VirtualConfig(0, 4, 0)
        self.assertEqual(configure(c.byref(config)), OK)
        size = 32 << 30
        reservation = allocate(None, size, 0x20402000, 0x21, 4)
        self.assertTrue(reservation, c.get_last_error())
        try:
            self.assertGreaterEqual(reservation, 1 << 32)
            self.assertLessEqual(reservation + size - 1, config.high)
            for address in (reservation, reservation + size - 65536):
                result = c.create_string_buffer(64)
                self.assertEqual(query(PTR(-1), address, result), 1)
                self.assertEqual(struct.unpack_from("<Q", result, 8)[0], reservation)
                self.assertEqual(struct.unpack_from("<I", result, 32)[0], 0x2000)
        finally:
            self.assertTrue(free(reservation, 0, 0x8000))

    def test_commit_only_reserves_writable_graphics_memory(self):
        xmem = c.WinDLL(str(DIRECTORY / "xmem.dll"), use_last_error=True)
        configure = bind(self.dll["d3d12_xs"], "D3D12ConfigureVirtualMemoryX", HR, c.POINTER(VirtualConfig))
        allocate = bind(xmem, "XMemVirtualAlloc", PTR, PTR, c.c_size_t, U32, U64, U32)
        query = bind(xmem, "XMemVirtualQuery", c.c_int, PTR, PTR, PTR)
        free = bind(c.WinDLL("kernel32", use_last_error=True), "VirtualFree", c.c_int, PTR, c.c_size_t, U32)
        config = VirtualConfig(0, 4, 0)
        self.assertEqual(configure(c.byref(config)), OK)
        size = 0x10000
        address = allocate(None, size, 0x20401000, 0x283, 0x42404)
        self.assertTrue(address, c.get_last_error())
        try:
            self.assertEqual(address % size, 0)
            self.assertGreaterEqual(address, max(config.low, 1 << 32))
            self.assertLessEqual(address + size - 1, min(config.high, (1 << 40) - 1))
            info = c.create_string_buffer(64)
            for offset, byte in ((0, b"a"), (size - 1, b"z")):
                location = address + offset
                self.assertEqual(query(PTR(-1), location, info), 1)
                self.assertEqual(struct.unpack_from("<Q", info, 8)[0], address)
                self.assertEqual(struct.unpack_from("<II", info, 32), (0x1000, 4))
                self.assertEqual(c.string_at(location, 1), b"\x00")
                c.memmove(location, byte, 1)
                self.assertEqual(c.string_at(location, 1), byte)
            self.assertIsNone(allocate(address, size, 0x20401000, 0x283, 0x42404))
            self.assertEqual(c.get_last_error(), ERROR_NOT_SUPPORTED)
        finally:
            self.assertTrue(free(address, 0, 0x8000))

    def test_directstorage_xbox_and_unknown_interface(self):
        factory = bind(self.dll["xcrdapi"], "DStorageGetFactory", HR, PTR, OUT)
        iid = c.create_string_buffer(uuid.UUID("62959d11-d45f-4884-a0a3-f7862ea243ae").bytes_le)
        unknown = c.create_string_buffer(uuid.UUID("5c1e696b-a3fe-4f3d-b8bf-cb0bbb38058d").bytes_le)
        identity = c.create_string_buffer(uuid.UUID("00000000-0000-0000-c000-000000000046").bytes_le)
        out = PTR(1)
        self.assertEqual(factory(None, c.byref(out)), INVALID_ARGUMENT)
        self.assertIsNone(out.value)
        self.assertEqual(factory(iid, c.byref(out)), OK)
        self.assertTrue(out.value)
        table = c.cast(out, c.POINTER(c.POINTER(PTR))).contents
        query = c.WINFUNCTYPE(HR, PTR, PTR, OUT)(table[0])
        add_ref = c.WINFUNCTYPE(U32, PTR)(table[1])
        release = c.WINFUNCTYPE(U32, PTR)(table[2])
        try:
            same = PTR()
            self.assertEqual(query(out, identity, c.byref(same)), OK)
            self.assertEqual(same.value, out.value)
            release(same)
            refused = PTR(1)
            self.assertEqual(query(out, unknown, c.byref(refused)), NO_INTERFACE)
            self.assertIsNone(refused.value)
            self.assertEqual(factory(unknown, c.byref(refused)), NO_INTERFACE)
            self.assertEqual(add_ref(out), 2)
            self.assertEqual(release(out), 1)
        finally:
            self.assertEqual(release(out), 0)
        self.assertEqual(factory(iid, c.byref(out)), OK)
        self.assertEqual(release(out), 0)

    def test_directstorage_staging_and_invalid_queue(self):
        factory = bind(self.dll["xcrdapi"], "DStorageGetFactory", HR, PTR, OUT)
        iid = c.create_string_buffer(uuid.UUID("62959d11-d45f-4884-a0a3-f7862ea243ae").bytes_le)
        out = PTR()
        self.assertEqual(factory(iid, c.byref(out)), OK)
        table = c.cast(out, c.POINTER(c.POINTER(PTR))).contents
        release = c.WINFUNCTYPE(U32, PTR)(table[2])
        staging = c.WINFUNCTYPE(HR, PTR, U32)(table[8])
        try:
            self.assertEqual(staging(out, 0), OK)
            self.assertEqual(staging(out, 32 << 20), OK)
            self.assertEqual(staging(out, 15), INVALID_ARGUMENT)
            method = c.WINFUNCTYPE(HR, PTR, PTR, PTR, OUT)(table[10])
            result = PTR(1)
            self.assertIn(method(out, None, iid, c.byref(result)), (INVALID_ARGUMENT, NOT_IMPLEMENTED))
            self.assertIsNone(result.value)
        finally:
            release(out)

    def test_directstorage_open_file_is_read_only_and_owns_its_handle(self):
        create = bind(self.dll["xcrdapi"], "DStorageGetFactory", HR, PTR, OUT)
        kernel = c.WinDLL("kernel32", use_last_error=True)
        read = bind(kernel, "ReadFile", c.c_int, PTR, PTR, U32, c.POINTER(U32), PTR)
        write = bind(kernel, "WriteFile", c.c_int, PTR, PTR, U32, c.POINTER(U32), PTR)
        close_handle = bind(kernel, "CloseHandle", c.c_int, PTR)
        factory_iid = c.create_string_buffer(uuid.UUID("62959d11-d45f-4884-a0a3-f7862ea243ae").bytes_le)
        file_iid = c.create_string_buffer(uuid.UUID("43704f9f-27c6-4a9f-8815-d16527894df4").bytes_le)
        factory = PTR()
        self.assertEqual(create(factory_iid, c.byref(factory)), OK)
        table = c.cast(factory, c.POINTER(c.POINTER(PTR))).contents
        open_file = c.WINFUNCTYPE(HR, PTR, c.c_wchar_p, PTR, OUT)(table[4])
        set_staging = c.WINFUNCTYPE(HR, PTR, U32)(table[8])
        release_factory = c.WINFUNCTYPE(U32, PTR)(table[2])
        with tempfile.TemporaryDirectory(prefix="sxng-dstorage-io-") as directory:
            path = Path(directory) / "fixture.bin"
            original = b"sxng\x00archive\xff"
            path.write_bytes(original)
            try:
                obj = PTR(1)
                self.assertEqual(open_file(factory, str(path) + ".missing", file_iid, c.byref(obj)), -2147024894)
                self.assertIsNone(obj.value)
                self.assertEqual(open_file(factory, str(path), factory_iid, c.byref(obj)), NO_INTERFACE)
                self.assertIsNone(obj.value)
                self.assertEqual(open_file(factory, str(path), file_iid, c.byref(obj)), OK)
                methods = c.cast(obj, c.POINTER(c.POINTER(PTR))).contents
                release_file = c.WINFUNCTYPE(U32, PTR)(methods[2])
                close_file = c.WINFUNCTYPE(None, PTR)(methods[3])
                get_handle = c.WINFUNCTYPE(PTR, PTR)(methods[4])
                try:
                    self.assertEqual(set_staging(factory, 32 << 20), -2147418113)
                    handle = get_handle(obj)
                    self.assertNotIn(handle, (None, PTR(-1).value))
                    try:
                        close_file(obj)
                        close_file(obj)
                        self.assertEqual(get_handle(obj), PTR(-1).value)
                        buffer = c.create_string_buffer(len(original))
                        transferred = U32()
                        self.assertTrue(read(handle, buffer, len(original), c.byref(transferred), None))
                        self.assertEqual((buffer.raw, transferred.value), (original, len(original)))
                        self.assertFalse(write(handle, buffer, 1, c.byref(transferred), None))
                        self.assertEqual(c.get_last_error(), 5)
                    finally:
                        self.assertTrue(close_handle(handle))
                finally:
                    self.assertEqual(release_file(obj), 0)
                self.assertEqual(set_staging(factory, 32 << 20), OK)
                self.assertEqual(path.read_bytes(), original)
            finally:
                release_factory(factory)

    def test_audio_connection_validation(self):
        active = hasattr(self.dll["acphal"], "ApuHeapGetState")
        invalid_connection = INVALID_ARGUMENT if active else NOT_IMPLEMENTED
        dsp = bind(self.dll["chad"], "XDspConnectWithMaximumStreamLimit", HR, PTR, U32, U32, U32, U32, OUT)
        handle = PTR(1)
        self.assertEqual(dsp(None, 0, 0, 0, 0, c.byref(handle)), invalid_connection)
        self.assertIsNone(handle.value)
        apu = bind(self.dll["xapu"], "XApuConnect", HR, PTR, PTR, OUT)
        handle = PTR(1)
        response = c.create_string_buffer(16)
        c.memset(response, 0xff, 16)
        self.assertEqual(apu(None, response, c.byref(handle)), INVALID_ARGUMENT)
        self.assertIsNone(handle.value)
        self.assertEqual(response.raw, bytes(16) if active else bytes([0xff]) * 16)
        count = bind(self.dll["xapu"], "XApuGetResultCount", U32, PTR, c.POINTER(U32))
        total = U32(42)
        self.assertEqual(count(None, c.byref(total)), 0)
        self.assertEqual(total.value, 42)
        self.assertEqual(c.get_last_error(), 6)
        hal = bind(self.dll["acphal"], "AcpHalCreate", HR, OUT)
        handle = PTR()
        self.assertEqual(hal(c.byref(handle)), OK if active else NOT_IMPLEMENTED)
        if active:
            self.assertIsNotNone(handle.value)
            methods = c.cast(handle, c.POINTER(c.POINTER(PTR))).contents
            release = c.WINFUNCTYPE(None, PTR)(methods[5])
            release(handle)
        else:
            self.assertIsNone(handle.value)

    def test_apu_heap_maps_live_buffers_and_reuses_space(self):
        dll = self.dll["acphal"]
        create = bind(dll, "ApuCreateHeap", HR, U32, U32)
        allocate = bind(dll, "ApuAlloc", HR, OUT, c.POINTER(U32), U32, U32, U32)
        release = bind(dll, "ApuFree", None, PTR)
        map_to_apu = bind(dll, "ApuMapVirtualAddress", U32, PTR)
        map_to_host = bind(dll, "ApuMapApuAddress", PTR, U32)
        valid = bind(dll, "ApuIsVirtualAddressValid", c.c_bool, PTR, U32)
        self.assertEqual(create(0, 0), INVALID_ARGUMENT)
        if hasattr(dll, "ApuHeapGetState"):
            self.assertEqual(create(160, 64), OK)
        else:
            self.assertEqual(create(160, 64), NOT_IMPLEMENTED)
            self.assertEqual(create(160, 0), OK)
        first, second, reused = PTR(), PTR(), PTR()
        first_apu, second_apu, reused_apu = U32(), U32(), U32()
        try:
            self.assertEqual(allocate(c.byref(first), c.byref(first_apu), 48, 32, 0), OK)
            self.assertEqual(allocate(c.byref(second), c.byref(second_apu), 32, 64, 0), OK)
            self.assertEqual(first_apu.value % 32, 0)
            self.assertEqual(second_apu.value % 64, 0)
            self.assertEqual(c.string_at(first.value, 48), bytes(48))
            c.memmove(first.value + 8, b"SXNG", 4)
            self.assertEqual(c.string_at(map_to_host(first_apu.value + 8), 4), b"SXNG")
            self.assertEqual(map_to_apu(first.value + 8), first_apu.value + 8)
            self.assertIsNone(map_to_host(first_apu.value + 48))
            self.assertFalse(valid(first.value + 1, 4))
            self.assertTrue(valid(first, 32))
            self.assertEqual(allocate(c.byref(reused), c.byref(reused_apu), 160, 16, 0), OUT_OF_MEMORY)
            self.assertIsNone(reused.value)
            release(first)
            first = PTR()
            self.assertIsNone(map_to_host(first_apu.value))
            self.assertEqual(allocate(c.byref(reused), c.byref(reused_apu), 48, 32, 0), OK)
            self.assertEqual(reused_apu.value, first_apu.value)
        finally:
            for pointer in (first, second, reused):
                release(pointer)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("dll_directory", type=Path)
    DIRECTORY = parser.parse_args().dll_directory.resolve(strict=True)
    import check_xg
    check_xg.DIRECTORY = DIRECTORY
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(CompatibilityAbiCheck)
    suite.addTests(unittest.defaultTestLoader.loadTestsFromTestCase(check_xg.XgTextureCheck))
    raise SystemExit(0 if unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful() else 1)
