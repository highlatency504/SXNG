import argparse
import ctypes as c
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import sys
import unittest

KITS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(KITS / "compat-abi"))
sys.path.insert(0, str(KITS / "first-frame"))
import check as frame
import check_gpu_readback as fixture
from check_abi import HR, PTR, U32, U64
from check_device import FENCE, method

views = fixture.views
SIGNATURE = "c36a797c-ec80-4f0a-8985-a7b2475082d1"
COPY_DESTINATION = 0x400
INDIRECT_ARGUMENT = 0x200
DXC = None
MESH_TRIANGLE = b"""
struct Vertex { float4 position : SV_Position; };

[outputtopology("triangle")]
[numthreads(1, 1, 1)]
void main(out vertices Vertex vertices[3], out indices uint3 indices[1])
{
    SetMeshOutputCounts(3, 1);
    vertices[0].position = float4(-0.5, 0.6, 0, 1);
    vertices[1].position = float4(0.5, 0.6, 0, 1);
    vertices[2].position = float4(-0.5, -0.6, 0, 1);
    indices[0] = uint3(0, 1, 2);
}
"""
PRODUCER = b"""
RWBuffer<uint> arguments : register(u0);

[numthreads(1, 1, 1)]
void main()
{
    arguments[0] = 0xAA1166BB;
    arguments[1] = 2;
    arguments[2] = 1;
    arguments[3] = 1;
    arguments[4] = 0xAA1166BB;
    arguments[5] = 3;
    arguments[6] = 1;
    arguments[7] = 1;
    arguments[8] = 0xAA1166BB;
    arguments[9] = COMMAND_COUNT;
}
"""
CONSUMER = b"""
RWBuffer<uint> result : register(u0);

[numthreads(1, 1, 1)]
void main()
{
    uint previous;
    InterlockedAdd(result[0], 1, previous);
}
"""


class SignatureLayout(c.Structure):
    _fields_ = [("stride", U32), ("count", U32), ("arguments", PTR), ("nodes", U32)]


def signature(test, kind, stride):
    action = (U32 * 4)(kind)
    desc = SignatureLayout(stride, 1, c.addressof(action), 0)
    return test.create_object(41, SIGNATURE, (PTR, PTR), c.byref(desc), None)


def execute(test, commands, signature, maximum, source, offset, count=None, count_offset=0):
    method(commands, 61, None, PTR, U32, PTR, U64, PTR, U64)(
        commands, signature, maximum, source, offset, count, count_offset,
    )


class IndirectDispatch(fixture.GpuReadback):
    def bind_program(self, commands, root, pipeline, output, elements):
        heap = self.heap(1, True)
        start = method(heap, 10, views.ADDRESS)(heap)
        desc = (U32 * 10)(views.R32_UINT, views.BUFFER, 0, 0, elements)
        method(self.device, 19, None, PTR, PTR, PTR, views.ADDRESS)(
            self.device, output, None, c.byref(desc), start,
        )
        method(commands, 25, None, PTR)(commands, pipeline)
        method(commands, 32, None, U32, PTR)(commands, 1, (PTR * 1)(heap))
        method(commands, 33, None, PTR)(commands, root)
        method(commands, 35, None, U32, views.ADDRESS)(commands, 0, start)

    def transfer(self, commands, target, source, size):
        method(commands, 15, None, PTR, U64, PTR, U64, U64)(
            commands, target, 0, source, 0, size,
        )

    def submit_closed(self, queue, commands):
        self.assertEqual(method(commands, 9, HR)(commands), 0)
        method(queue, 10, None, U32, PTR)(queue, 1, (PTR * 1)(commands))

    def exercise_indirect(self, command_count, mapped):
        root = self.root_signature((((1, 1, 0),),))
        producer = self.pipeline_for(root, PRODUCER.replace(b"COMMAND_COUNT", str(command_count).encode()))
        consumer = self.pipeline_for(root, CONSUMER)
        signature_object = signature(self, 105, 16)

        producer_queue, _, produce = self.queue_and_list(fixture.COMPUTE)
        consumer_queue, _, consume = self.queue_and_list(fixture.DIRECT)
        output = self.buffer(4, 1, fixture.COMMON, flags=4)
        readback = self.buffer(4, 3, COPY_DESTINATION)
        zero = self.buffer(4, 2, 0xAC3)
        self.write_upload(zero, 0, bytes(4))

        guest = None
        if mapped:
            guest, arguments = self.address_output()
        else:
            arguments = self.buffer(40, 1, fixture.COMMON, flags=4)
            self.transition(produce, arguments, fixture.COMMON, fixture.UNORDERED_ACCESS)
        self.bind_program(produce, root, producer, arguments, 10)
        method(produce, 14, None, U32, U32, U32)(produce, 1, 1, 1)
        if not mapped:
            self.transition(produce, arguments, fixture.UNORDERED_ACCESS, INDIRECT_ARGUMENT)

        self.transition(consume, output, fixture.COMMON, COPY_DESTINATION)
        self.transfer(consume, output, zero, 4)
        self.transition(consume, output, COPY_DESTINATION, fixture.UNORDERED_ACCESS)
        self.bind_program(consume, root, consumer, output, 1)
        self.assert_diagnostic(execute, self, consume, signature_object, 2, arguments, 2, arguments, 36)
        if not mapped:
            self.assert_diagnostic(execute, self, consume, signature_object, 3, arguments, 4, arguments, 36)
            self.assert_diagnostic(execute, self, consume, signature_object, 2, arguments, 4, arguments, 40)
        execute(self, consume, signature_object, 2, arguments, 4, arguments, 36)
        self.transition(consume, output, fixture.UNORDERED_ACCESS, fixture.COPY_SOURCE)
        self.transfer(consume, readback, output, 4)
        self.drop(signature_object)
        self.drop(arguments)

        gate, ready, done = (self.create_object(36, FENCE, (U64, U32), 0, 0) for _ in range(3))
        event, wait_event = self.completion_event()
        self.assertEqual(method(done, 9, HR, U64, PTR)(done, 1, event), 0)
        wait = lambda queue, fence: method(queue, 17, HR, PTR, U64)(queue, fence, 1)
        self.assertEqual(wait(producer_queue, gate), 0)
        try:
            self.submit_closed(producer_queue, produce)
            self.signal(producer_queue, ready, 1)
            self.assertEqual(wait(consumer_queue, ready), 0)
            self.submit_closed(consumer_queue, consume)
            self.signal(consumer_queue, done, 1)
            self.assertEqual(wait_event(event, 10), 258)
        finally:
            self.assertEqual(method(gate, 10, HR, U64)(gate, 1), 0)
        self.assertEqual(wait_event(event, 10000), 0)
        self.assertEqual(method(self.device, 37, HR)(self.device), 0)
        self.assertEqual(struct.unpack("<I", self.read(readback, 4)), (5 if command_count else 0,))
        if guest is not None:
            self.assertEqual(struct.unpack_from("<I", guest.contents(), guest.GUARD + 36), (command_count,))

    def indirect_dispatch_reads_gpu_written_arguments_and_counter(self):
        for mapped in (False, True):
            with self.subTest(mapped=mapped):
                self.exercise_indirect(2, mapped)

    def indirect_dispatch_observes_zero_counter(self):
        self.exercise_indirect(0, True)


class IndexedView(c.Structure):
    _fields_ = [("address", U64), ("size", U32), ("format", U32)]


class IndirectGraphics(frame.FirstFrame):
    def issue_triangle(self, commands):
        if self.action == 10:
            words = (1, 1, 1)
        elif self.action == 1:
            words = (3, 1, 0, 0, 0)
            indices = self.buffer(6, 2, 0xAC3)
            self.write_upload(indices, 0, struct.pack("<3H", 0, 1, 2))
            address = method(indices, 11, U64)(indices)
            view = IndexedView(address, 6, 57)
            method(commands, 47, None, PTR)(commands, c.byref(view))
            self.drop(indices)
        else:
            words = (3, 1, 0, 0)
        data = struct.pack(f"<{len(words)}I", *words)
        arguments = self.buffer(len(data), 2, 0xAC3)
        self.write_upload(arguments, 0, data)
        command_signature = signature(self, self.action, len(data))
        execute(self, commands, command_signature, 1, arguments, 0)
        self.drop(arguments)
        self.drop(command_signature)

    def indirect_draw_matches_the_direct_triangle(self):
        for action in (0, 1):
            with self.subTest(action=action):
                self.action = action
                self.frame_f05_guest_graphics_pipeline_draws_a_triangle()

    def indirect_rectangles_match_the_direct_rectangle(self):
        for action in (0, 1):
            with self.subTest(action=action):
                self.action = action
                self.frame_f17_rectangle_list_renders_both_halves()

    def indirect_dxil_rectangles_match_the_direct_rectangle(self):
        if DXC is None:
            self.skipTest("DXC is required for the DXIL rectangle comparison")
        self.action = 0
        vertex = compile_dxil(frame.RECT_VERTEX_SHADER, "vs_6_0")
        pixel = compile_dxil(frame.RECT_PIXEL_SHADER, "ps_6_0")
        self.draw_rectangles(vertex, pixel)

    def indirect_mesh_matches_the_direct_triangle(self):
        if DXC is None:
            self.skipTest("DXC is required for the mesh comparison")
        self.action = 10
        root = self.root_signature((((2, 1, 0),),))
        mesh = compile_dxil(MESH_TRIANGLE, "ms_6_5")
        pixel = compile_dxil(frame.PIXEL_SHADER, "ps_6_5")
        desc = frame.triangle_description(root, mesh, pixel)
        stream = b"".join(frame.pipeline_subobject(tag, value) for tag, value in (
            (0, root), (24, desc.vs), (2, desc.ps), (8, desc.blend), (9, U32(desc.sample_mask)),
            (10, desc.rasterizer), (11, desc.depth), (14, U32(desc.topology)),
            (15, frame.TargetFormats(desc.formats, 1)), (17, desc.samples),
        ))
        packet = c.create_string_buffer(stream)
        self.draw_triangle(86, (U64 * 2)(len(stream), c.addressof(packet)), root, topology=False)


def compile_dxil(source, target):
    with tempfile.TemporaryDirectory(prefix="sxng-indirect-") as directory:
        root = Path(directory)
        shader, output = root / "shader.hlsl", root / "shader.dxil"
        shader.write_bytes(source)
        subprocess.run([DXC, "-nologo", "-T", target, "-E", "main", "-Fo", output, shader],
                       check=True, timeout=30)
        return c.create_string_buffer(output.read_bytes())


def find_dxc():
    kits = Path(os.environ["ProgramFiles(x86)"]) / "Windows Kits/10/bin"
    for version in sorted(kits.glob("10.*"), reverse=True):
        candidate = version / "x64/dxc.exe"
        if candidate.is_file():
            return candidate
    return None


def main():
    global DXC
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    parser.add_argument("--dxc", type=Path)
    args = parser.parse_args()
    DXC = args.dxc or find_dxc()
    if DXC:
        compiler = DXC.resolve().with_name("dxcompiler.dll")
        if compiler.is_file():
            os.environ.setdefault("SXNG_DXCOMPILER_PATH", str(compiler))
    frame.REQUIRE_FRAME = True
    views.DIRECTORY = fixture.DIRECTORY = args.directory.resolve(strict=True)
    loader = unittest.TestLoader()
    loader.testMethodPrefix = "indirect_"
    suite = unittest.TestSuite(loader.loadTestsFromTestCase(test)
                               for test in (IndirectDispatch, IndirectGraphics))
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    raise SystemExit(main())
