import argparse
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import tempfile
import unittest

import opcodes


KIT = Path(__file__).resolve().parent
MARK = 0xDEADBEEF
ASSEMBLER = """#![feature(no_core, lang_items, rustc_attrs, asm_experimental_arch, intrinsics, abi_gpu_kernel)]
#![allow(internal_features)]
#![no_core]
#![no_std]
#![crate_type = "rlib"]
#[lang = "pointee_sized"] pub trait PointeeSized {}
#[lang = "meta_sized"] pub trait MetaSized: PointeeSized {}
#[lang = "sized"] pub trait Sized: MetaSized {}
#[lang = "copy"] pub trait Copy {}
#[rustc_builtin_macro] macro_rules! asm { () => {} }
#[unsafe(no_mangle)] #[unsafe(link_section = ".text.shader")]
pub extern "gpu-kernel" fn shader() { unsafe { asm!(r#"
%s
"#) } }
"""
UNSUPPORTED = {
    **{("Sop1", name): "unsupported control flow" for name in ("S_SETPC_B64", "S_SWAPPC_B64", "S_RFE_B64")},
    **{("Sopk", name): "unsupported control flow"
       for name in ("S_CALL_B64", "S_SUBVECTOR_LOOP_BEGIN", "S_SUBVECTOR_LOOP_END")},
    ("Sopp", "S_CODE_END"): "UnsupportedInstruction",
    **{("Vop3", name): "UnsupportedInstruction"
       for name in ("V_DOT2C_F32_F16", "V_DOT4C_I32_I8", "V_FMAMK_F32", "V_FMAAK_F32", "V_FMAMK_F16", "V_FMAAK_F16",
                    "V_PK_FMAC_F16", "V_SWAP_B32", "V_SWAPREL_B32", "V_READFIRSTLANE_B32")},
}
VERTEX = """
struct Out { float4 position : SV_Position; float2 uv : TEXCOORD3; nointerpolation uint id : MATERIAL; };
cbuffer Frame : register(b2, space1) { float4x4 view; };
Out main(float3 position : POSITION, float2 uv : TEXCOORD, uint id : SV_InstanceID) {
    Out result;
    result.position = mul(view, float4(position, 1));
    result.uv = uv;
    result.id = id;
    return result;
}
"""
PIXEL = """
Texture2D<float4> images[4] : register(t3);
SamplerState linearSampler : register(s1);
RWStructuredBuffer<uint> counters : register(u5, space2);
float4 main(float4 position : SV_Position, float2 uv : TEXCOORD3, nointerpolation uint id : MATERIAL,
            out float depth : SV_Depth) : SV_Target1 {
    InterlockedAdd(counters[id], 1);
    depth = position.z * 0.5;
    return images[NonUniformResourceIndex(id)].Sample(linearSampler, uv);
}
"""
COMPUTE = """
ByteAddressBuffer source : register(t0);
RWByteAddressBuffer target : register(u0);
[numthreads(8, 4, 2)]
void main(uint3 id : SV_DispatchThreadID) { target.Store(id.x * 4, source.Load(id.x * 4)); }
"""
EXPECTED = {
    "vs_6_5": [
        "stage Vertex", "state Vertex { position_output: true }",
        "binding ConstantBuffer ConstantBuffer space1 2..=2",
        'input "POSITION" Arbitrary [0] Some((0, 0)) 1x3', 'input "TEXCOORD" Arbitrary [0] Some((1, 0)) 1x2',
        "ISG1 POSITION0 None Float32 register Some(0) mask 7",
        "ISG1 SV_InstanceID0 InstanceId Uint32 register Some(2) mask 1",
        "OSG1 SV_Position0 Position Float32 register Some(0) mask f",
        "OSG1 TEXCOORD3 None Float32 register Some(1) mask 3",
        "bytecode Vertex (6, 5) [42, 43, c0, de]",
    ],
    "ps_6_5": [
        "stage Pixel", "state Pixel { depth_output: true, sample_frequency: false }",
        "binding Sampler Sampler space0 1..=1", "binding TypedRead Texture2D space0 3..=6",
        "binding StructuredWrite StructuredBuffer space2 5..=5",
        'input "TEXCOORD" Arbitrary [3] Some((1, 0)) 1x2',
        "OSG1 SV_Target1 Target Float32 register Some(1) mask f",
        "OSG1 SV_Depth0 Depth Float32 register None mask 1",
        "bytecode Pixel (6, 5) [42, 43, c0, de]",
    ],
    "cs_6_5": [
        "stage Compute", "group Some([8, 4, 2])", "binding RawRead RawBuffer space0 0..=0",
        "binding RawWrite RawBuffer space0 0..=0", "bytecode Compute (6, 5) [42, 43, c0, de]",
    ],
}
PRODUCT = None
DEFINITIONS = None


def meaningful_encoding(encoding, opcode, encoded):
    words = encoded.split()
    if opcode in ("V_NOP", "V_PIPEFLUSH", "V_CLREXCP"):
        if encoding == "Vop1" and len(words) == 1:
            return (int(words[0], 16) & 0xFE01FE00,)
        if encoding == "Vop3" and len(words) >= 2:
            fields = int(words[1], 16)
            has_literal = any((fields >> shift) & 0x1FF == 0xFF for shift in (0, 9, 18))
            if len(words) == 2 + has_literal:
                return (int(words[0], 16) & 0xFFFF0000, 0)
    return encoded


def rustup():
    return shutil.which("rustup.exe") or str(Path(os.environ["USERPROFILE"]) / ".cargo/bin/rustup.exe")


def toolchain():
    text = (PRODUCT / "Engine/rust-toolchain.toml").read_text(encoding="utf-8")
    return re.search(r'^channel\s*=\s*"([^"]+)"', text, re.MULTILINE)[1]


def run(*command, **options):
    return subprocess.run([rustup(), "run", toolchain(), *map(str, command)], capture_output=True, encoding="utf-8",
                          errors="replace", timeout=600, check=False, **options)


def section(data, wanted):
    table, = struct.unpack_from("<Q", data, 0x28)
    size, count, names = struct.unpack_from("<HHH", data, 0x3A)
    headers = [struct.unpack_from("<IIQQQQIIQQ", data, table + index * size) for index in range(count)]
    base = headers[names][4]
    for header in headers:
        start = base + header[0]
        if data[start:data.index(b"\0", start)].decode() == wanted:
            return data[header[4]:header[4] + header[5]]
    raise ValueError(wanted)


def find_dxc():
    kits = Path(os.environ.get("ProgramFiles(x86)", "C:/Program Files (x86)")) / "Windows Kits/10/bin"
    return shutil.which("dxc.exe") or next(map(str, sorted(kits.glob("10.*/x64/dxc.exe"), reverse=True)), None)


class ShaderIrCheck(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temporary = tempfile.TemporaryDirectory(prefix="sxng-shader-ir-")
        cls.addClassCleanup(temporary.cleanup)
        cls.root = Path(temporary.name)
        library = PRODUCT / "Engine/compat/shader-ir/src/lib.rs"
        sources = [KIT / "check.rs", KIT / "tool.rs"]
        cls.build("rustfmt", "--check", "--edition", "2024", library, *sources)
        rlib = cls.root / "libshader_ir.rlib"
        lint = ("clippy-driver", "--edition", "2024", "-D", "warnings", "-O")
        cls.build(*lint, "--crate-type", "rlib", "--crate-name", "shader_ir", library, "-o", rlib)
        cls.build(*lint, "--extern", f"shader_ir={rlib}", "--test", sources[0], "-o", cls.root / "check.exe")
        cls.build(*lint, "--extern", f"shader_ir={rlib}", sources[1], "-o", cls.root / "tool.exe")

    @staticmethod
    def build(*command):
        result = run(*command)
        if result.returncode:
            raise AssertionError(result.stdout + result.stderr)

    def tool(self, *arguments):
        result = subprocess.run([self.root / "tool.exe", *arguments], capture_output=True, encoding="utf-8",
                                timeout=300, check=False)
        self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout.splitlines()

    def assemble(self, lines, wave):
        source, output = self.root / "oracle.rs", self.root / "oracle.o"
        text = "\n".join(f"{line}\n.long {MARK:#x}, {index}" for index, line in enumerate(["s_code_end", *lines]))
        source.write_text(ASSEMBLER % text, encoding="utf-8")
        features = ["-C", "target-feature=+wavefrontsize64,-wavefrontsize32"] if wave == 64 else []
        result = run("rustc", "--edition", "2024", "--target", "amdgcn-amd-amdhsa", "-C", "target-cpu=gfx1030",
                     "-C", "panic=abort", "-C", "opt-level=1", "--emit", "obj", source, "-o", output, *features,
                     env={**os.environ, "RUSTC_BOOTSTRAP": "1"})
        self.assertEqual(result.returncode, 0, result.stderr[:4000])
        data = section(output.read_bytes(), ".text.shader")
        words = struct.unpack(f"<{len(data) // 4}I", data)
        encoded, start = [], 0
        for index, word in enumerate(words):
            if word == MARK and words[index + 1] == len(encoded):
                encoded.append(" ".join(f"{value:08x}" for value in words[start:index]))
                start = index + 2
        self.assertEqual(len(encoded), len(lines) + 1)
        return encoded[1:]

    def test_synthetic_containers_programs_and_errors(self):
        result = subprocess.run([self.root / "check.exe"], capture_output=True, encoding="utf-8", timeout=300,
                                check=False)
        print(result.stdout, flush=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def round_trip(self, wave):
        rows = [line.split("\t") for line in self.tool("sweep", str(wave))]
        rejected = {(row[0], row[1]): row[3] for row in rows if not row[2]}
        self.assertEqual(rejected.keys(), UNSUPPORTED.keys())
        for key, reason in UNSUPPORTED.items():
            self.assertIn(reason, rejected[key])
        rows = [row for row in rows if row[2]]
        differences = []
        disassembled = self.assemble([row[3] for row in rows], wave)
        for row, got in zip(rows, disassembled, strict=True):
            encoding, opcode, original, _ = row
            if meaningful_encoding(encoding, opcode, original) != meaningful_encoding(encoding, opcode, got):
                differences.append((*row, got))
        self.assertEqual(differences[:20], [])
        opcodes = {(row[0], row[1]) for row in rows}
        print(f"wave{wave}: {len(rows)} encodings, {len(opcodes)} format/opcode pairs", flush=True)

    def test_wave32_encodings_match_the_assembler(self):
        self.round_trip(32)

    def test_wave64_encodings_match_the_assembler(self):
        self.round_trip(64)

    def test_opcode_tables_match_the_assembler_definitions(self):
        if DEFINITIONS is None:
            self.skipTest("--llvm was not given")
        definitions = opcodes.load(DEFINITIONS)
        rows = [line.split("\t") for line in self.tool("names")]
        different = [row for row in rows if row[2] not in definitions.get((row[0], int(row[1])), ())]
        self.assertEqual(different, [])
        print(f"{len(rows)} operations match", flush=True)

    def test_compiled_containers_match_their_source(self):
        compiler = find_dxc()
        if compiler is None:
            self.skipTest("dxc.exe is not available")
        for profile, source in (("vs_6_5", VERTEX), ("ps_6_5", PIXEL), ("cs_6_5", COMPUTE)):
            with self.subTest(profile=profile):
                shader, output = self.root / f"{profile}.hlsl", self.root / f"{profile}.bin"
                shader.write_text(source, encoding="utf-8")
                result = subprocess.run([compiler, "-nologo", "-T", profile, "-E", "main", shader, "-Fo", output],
                                        capture_output=True, encoding="utf-8", errors="replace", timeout=120,
                                        check=False)
                self.assertEqual(result.returncode, 0, result.stderr)
                lines = self.tool("inspect", str(output))
                self.assertEqual([line for line in EXPECTED[profile] if line not in lines], [], "\n".join(lines))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("product", type=Path)
    parser.add_argument("--llvm", type=Path)
    options, remaining = parser.parse_known_args()
    PRODUCT = options.product.resolve()
    DEFINITIONS = options.llvm and options.llvm.resolve()
    unittest.main(argv=[__file__, *remaining], verbosity=2)
