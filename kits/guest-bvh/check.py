import argparse
import ctypes as c
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest

KIT = Path(__file__).resolve().parent
sys.path.insert(0, str(KIT.parent / "compat-abi"))

import check_views as views
from check_abi import HR, PTR, U32, U64, bind
from check_device import method

DIRECTORY = None
SHADER = None


class Strided(c.Structure):
    _fields_ = [("address", U64), ("stride", U64)]


class Triangles(c.Structure):
    _fields_ = [
        ("transform", U64), ("index_format", U32), ("vertex_format", U32),
        ("indices", U32), ("vertices", U32), ("index_address", U64),
        ("vertex_buffer", Strided),
    ]


class Geometry(c.Structure):
    _fields_ = [("kind", U32), ("flags", U32), ("triangles", Triangles)]


class Inputs(c.Structure):
    _fields_ = [("kind", U32), ("flags", U32), ("count", U32),
                ("layout", U32), ("descriptions", U64)]


class Prebuild(c.Structure):
    _fields_ = [("result", U64), ("scratch", U64), ("update", U64)]


class Build(c.Structure):
    _fields_ = [("target", U64), ("inputs", Inputs), ("source", U64), ("scratch", U64)]


class Batched(c.Structure):
    _fields_ = [("build", Build), ("postbuild_count", U32), ("postbuild_padding", U32),
                ("postbuild", PTR), ("reserved", U64 * 2)]


class BuilderAbi:
    def __init__(self):
        dll = c.WinDLL(str(DIRECTORY / "XboxBvhBuilder.dll"), winmode=0x8)
        self.construct = bind(dll, "??0XboxBvhBuilder@@QEAA@PEAUID3D12Device11@@_N@Z",
                              PTR, PTR, PTR, c.c_uint8)
        self.destroy = bind(dll, "??1XboxBvhBuilder@@QEAA@XZ", None, PTR)
        self.morton = bind(dll, "?Set64BitMortonCodes@XboxBvhBuilder@@QEAAX_N@Z",
                           None, PTR, c.c_uint8)
        self.prebuild = bind(
            dll, "?GetRaytracingAccelerationStructurePrebuildInfo@XboxBvhBuilder@@QEAAXPEBU"
            "D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS@@PEBU"
            "D3D12XBOX_XDXR_STREAM_DESC@@PEAU"
            "D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO@@@Z", None, PTR, PTR, PTR, PTR)
        self.build = bind(
            dll, "?BuildRaytracingAccelerationStructureBatched2X@XboxBvhBuilder@@"
            "QEAAXPEAUID3D12GraphicsCommandList6@@IPEBU"
            "D3D12XBOX_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_BATCHED_DESC2@@@Z", None, PTR, PTR, U32, PTR)
        self.copy = bind(
            dll, "?CopyRaytracingAccelerationStructure@XboxBvhBuilder@@"
            "QEAAXPEAUID3D12GraphicsCommandList4@@_K1W4"
            "D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE@@@Z", None, PTR, PTR, U64, U64, U32)
        self.rehydrate = bind(
            dll, "?RehydrateRaytracingAccelerationStructureBatched2X@XboxBvhBuilder@@"
            "QEAAJPEAUID3D12GraphicsCommandList8@@IPEBU"
            "D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC@@PEB_K@Z", HR, PTR, PTR, U32, PTR, PTR)


class GuestBuilderCheck(views.DescriptorCompute):
    def address(self, resource):
        address = method(resource, 11, U64)(resource)
        self.assertNotEqual(address, 0)
        return address

    def construct_builder(self):
        self.abi = BuilderAbi()
        self.storage = PTR()
        self.assertEqual(self.abi.construct(c.byref(self.storage), self.device, 1),
                         c.addressof(self.storage))
        self.assertTrue(self.storage.value)
        self.builder = c.byref(self.storage)
        self.addCleanup(self.abi.destroy, self.builder)
        self.abi.morton(self.builder, 0)

    def sizes(self, inputs):
        sizes = Prebuild()
        self.abi.prebuild(self.builder, c.byref(inputs), None, c.byref(sizes))
        self.assertGreater(sizes.result, 0)
        self.assertGreater(sizes.scratch, 0)
        return sizes

    def guest_invalid_batch_is_rejected(self):
        self.construct_builder()
        self.recorder()
        result = self.abi.rehydrate(self.builder, self.commands, 1, None, None)
        self.assertEqual(result & 0xFFFFFFFF, 0x80070057)

    def guest_build_clone_rehydrate_and_trace(self):
        self.assertEqual(tuple(map(c.sizeof, (Inputs, Build, Batched))), (24, 48, 80))
        self.construct_builder()
        self.recorder()
        vertices = self.buffer(36, 2, 0xAC3)
        self.write_upload(vertices, 0, struct.pack("<9f", -1, -1, 2, 1, -1, 2, 0, 1, 2))
        geometry = Geometry(0, 1, Triangles(0, 0, 6, 0, 3, 0, Strided(0, 12)))
        bottom = Inputs(1, 0, 1, 0, c.addressof(geometry))
        early = self.sizes(bottom)
        geometry.triangles.vertex_buffer.address = self.address(vertices)
        self.assertEqual(bytes(self.sizes(bottom)), bytes(early))
        blas = self.buffer(early.result, 1, 0)
        self.abi.build(self.builder, self.commands, 1,
                       c.byref(Batched(Build(self.address(blas), bottom, 0, 0))))
        cloned = self.buffer(early.result, 1, 0)
        self.abi.copy(self.builder, self.commands, self.address(cloned), self.address(blas), 0)

        instance = self.buffer(64, 2, 0xAC3)
        matrix = (1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0)
        self.write_upload(instance, 0, struct.pack("<12fIIQ", *matrix, 0xFF000005, 0, self.address(cloned)))
        top = Inputs(0, 0, 1, 0, self.address(instance))
        top_sizes = self.sizes(top)
        tlas = self.buffer(top_sizes.result, 1, 0)
        tlas_address = self.address(tlas)
        hydrated = Build(tlas_address, top, 0, 0)
        self.assertEqual(self.abi.rehydrate(self.builder, self.commands, 1, c.byref(hydrated), None), 0)

        root = self.root_signature((((0, 1, 0), (1, 1, 0)),))
        code = c.create_string_buffer(SHADER)
        pipeline = self.create_object(11, views.PIPELINE, (PTR,),
                                      c.byref(views.ComputeDesc(root, c.addressof(code), len(SHADER))))
        heap = self.heap(2, True)
        start = method(heap, 9, views.ADDRESS)(heap)
        gpu = method(heap, 10, views.ADDRESS)(heap)
        result = self.buffer(8, 1, 0, 4)
        self.transition(result, 0, 8)
        srv = (U32 * 6)(0, 11, views.DEFAULT_COMPONENT_MAPPING, 0,
                        tlas_address & 0xFFFFFFFF, tlas_address >> 32)
        method(self.device, 18, None, PTR, PTR, views.ADDRESS)(
            self.device, None, c.byref(srv), start)
        uav = (U32 * 10)(views.R32_UINT, 1, 0, 0, 2)
        method(self.device, 19, None, PTR, PTR, PTR, views.ADDRESS)(
            self.device, result, None, c.byref(uav), start + views.STRIDE)
        method(self.commands, 25, None, PTR)(self.commands, pipeline)
        method(self.commands, 32, None, U32, PTR)(self.commands, 1, (PTR * 1)(heap))
        method(self.commands, 33, None, PTR)(self.commands, root)
        method(self.commands, 35, None, U32, views.ADDRESS)(self.commands, 0, gpu)
        method(self.commands, 14, None, U32, U32, U32)(self.commands, 1, 1, 1)

        readback = self.buffer(8, 3, 0x400)
        self.transition(result, 8, 0x800)
        self.copy_buffer(readback, result, 8)
        self.abi.destroy(self.builder)
        self.assertIsNone(self.storage.value)
        for obj in (pipeline, vertices, instance, tlas, cloned, blas):
            self.drop(obj)
        dispatch = method(self.commands, 14, None, U32, U32, U32)
        self.assert_diagnostic(dispatch, self.commands, 1, 1, 1)
        self.submit(1)
        self.finish(1)
        self.assertEqual(struct.unpack("<2I", self.read(readback, 8)), (0x00020005, 0xffffffff))


def default_dxc():
    kits = Path(os.environ["ProgramFiles(x86)"]) / "Windows Kits/10/bin"
    return next((child / "x64/dxc.exe" for child in sorted(kits.glob("10.*"), reverse=True)
                 if (child / "x64/dxc.exe").is_file()), None)


def main():
    global DIRECTORY, SHADER
    cli = argparse.ArgumentParser()
    cli.add_argument("directory", type=Path)
    cli.add_argument("--dxc", type=Path)
    args = cli.parse_args()
    DIRECTORY = views.DIRECTORY = args.directory.resolve(strict=True)
    dxc = args.dxc or default_dxc()
    if not dxc:
        cli.error("install the Windows SDK with DXC or pass --dxc")
    with tempfile.TemporaryDirectory(prefix="sxng-guest-bvh-") as directory:
        output = Path(directory) / "trace.dxil"
        subprocess.run([dxc, "-nologo", "-T", "cs_6_5", "-E", "main", "-Fo", output, KIT / "trace.hlsl"],
                       check=True, timeout=30)
        SHADER = output.read_bytes()
    loader = unittest.TestLoader()
    loader.testMethodPrefix = "guest_"
    result = unittest.TextTestRunner(verbosity=2).run(loader.loadTestsFromTestCase(GuestBuilderCheck))
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    raise SystemExit(main())
