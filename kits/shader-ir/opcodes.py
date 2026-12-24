import hashlib
from pathlib import Path
import re
import sys
from urllib.request import urlopen


REVISION = "ca7933e47d3a3451d81e72ac174dcb5aa28b59d1"
LOCATION = f"https://raw.githubusercontent.com/llvm/llvm-project/{REVISION}/llvm/lib/Target/AMDGPU"
SOURCES = {
    "BUFInstructions.td": "6042381a5dc1fb790c94e710639744ac40b8fe9cb10d5d48903d6a6634e7a08f",
    "DSInstructions.td": "00e7c7d9dbd741e2d7171523cf76fe383176d362c8f67a05d1fe09e8f8c16db3",
    "FLATInstructions.td": "b82b8ce795cdd8335b56852c51e60826533412a8514dfe452118cdf563371b65",
    "MIMGInstructions.td": "6ec4a188b85f5e7874abdd78d4d7e5fa6f584c21321a1ebf295ea37120f373ed",
    "SIInstructions.td": "118b1fbd59b0768b8001f5d4401237cd1c46a358c22fe96c7eb3deac63a40922",
    "SMInstructions.td": "31be8617c338fe248fe3b0e59b1fe68a919af1eaa60685c9ad3e51902e9cf164",
    "SOPInstructions.td": "a63b8ae20e235443dd45b3b962afa58219dd6e78ee2e4ad1bdfb77aec6b712d5",
    "VOP1Instructions.td": "df77dbaccbb95c6772a18fdaa9ffcaa48409194ea3da031718a3262ae1fd0b34",
    "VOP2Instructions.td": "85d1812ae77f89072b8f76fb7dab246dee367d527faddfc15a2df121930d1ce4",
    "VOP3Instructions.td": "67c9ce1b620f0322899baf5ec9b22eb2af6a499895ee0031b9d1f0acfb555eac",
    "VOP3PInstructions.td": "313d8cb1dcae705a9a3110ed05a3495f1b67ee9ed9da823abc1ff9c7e9ed4107",
    "VOPCInstructions.td": "3672b331d721631effc93999aad281e808b2c9a3fc53c35fb7d153350906289f",
}
CLASSES = (
    ("VOP3P", "Vop3p"), ("VOP3", "Vop3"), ("VOPC", "Vopc"), ("VOP2", "Vop2"), ("VOP1", "Vop1"), ("SOP1", "Sop1"),
    ("SOP2", "Sop2"), ("SOPK", "Sopk"), ("SOPC", "Sopc"), ("SOPP", "Sopp"), ("SM", "Smem"), ("DS_", "Ds"),
    ("MUBUF", "Mubuf"), ("MTBUF", "Mtbuf"),
)
DEFINITION = re.compile(r"\bdefm?\s+(\w+)\s*:\s*([^;{]*)[;{]")
ENCODING = re.compile(r"(\w+_gfx10\w*)\s*<\s*(0x[0-9a-fA-F]+|\d+)((?:[^<>]|<[^<>]*>)*)>")
IMAGE = re.compile(r"mimgopc<([^>]*)>(.*)", re.DOTALL)
INTERPOLATION = re.compile(r"VINTRP_m\s*<\s*(0x[0-9a-fA-F]+)")


def read(directory, source):
    data = (Path(directory) / source).read_bytes()
    if hashlib.sha256(data).hexdigest() != SOURCES[source]:
        raise ValueError(f"{source} does not match revision {REVISION}")
    return data.decode("utf-8")


def fetch(directory):
    Path(directory).mkdir(parents=True, exist_ok=True)
    for source in SOURCES:
        with urlopen(f"{LOCATION}/{source}", timeout=60) as response:
            (Path(directory) / source).write_bytes(response.read())
        read(directory, source)


def load(directory):
    names = {}

    def add(encoding, code, name):
        names.setdefault((encoding, int(code, 0)), set()).add(re.sub(r"_GFX10$", "", name.upper()))

    for source in SOURCES:
        text = re.sub(r"//[^\n]*", "", read(directory, source))
        for name, body in DEFINITION.findall(text):
            if match := IMAGE.search(body):
                code = match[1].split(",")[2].strip()
                renamed = re.search(r'"(image_\w+)"', match[2])
                if code.startswith("0x"):
                    add("Mimg", code, renamed[1] if renamed else name)
                continue
            for family, code, arguments in ENCODING.findall(body):
                mnemonics = [] if "Renamed" in family else re.findall(r'"([a-z0-9_]+)"', arguments)
                encoding = next((value for prefix, value in CLASSES if family.startswith(prefix)), None)
                if family.startswith("FLAT"):
                    encoding = name.split("_")[0].capitalize()
                if encoding:
                    add(encoding, code, mnemonics[-1] if mnemonics else name)
        for name, code in re.findall(r"multiclass\s+(\w+)_m\s*:\s*VINTRP_m\s*<\s*(0x[0-9a-fA-F]+)", text):
            add("Vintrp", code, name)
        for name, body in DEFINITION.findall(text):
            if match := INTERPOLATION.match(body):
                add("Vintrp", match[1], name)
    return names


if __name__ == "__main__":
    fetch(sys.argv[1])
