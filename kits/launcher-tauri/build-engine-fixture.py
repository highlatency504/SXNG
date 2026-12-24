import importlib.util
from pathlib import Path
import sys


def main():
    directory = Path(sys.argv[1]).resolve()
    directory.mkdir(parents=True, exist_ok=True)
    source = Path(__file__).resolve().parents[1] / "guest-execution" / "check.py"
    spec = importlib.util.spec_from_file_location("guest_execution_check", source)
    kit = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(kit)
    kit.build_guest(
        directory,
        "sample.exe",
        kit.msvc_environment(),
        source=kit.EXE_SOURCE,
        dll=False,
    )


if __name__ == "__main__":
    main()
