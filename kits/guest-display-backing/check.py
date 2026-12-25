import argparse
import os
from pathlib import Path
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    product = parser.parse_args().directory.resolve(strict=True)
    compiler = Path.home() / ".cargo/bin/rustc.exe"
    source = Path(__file__).with_name("probe.rs")
    with tempfile.TemporaryDirectory(prefix="sxng-display-backing-") as directory:
        probe = Path(directory) / "probe.exe"
        subprocess.run(
            [compiler, "+1.98.1", "--edition", "2024", "--target", "x86_64-pc-windows-msvc",
             source, "-C", "link-arg=/EXPORT:__XMemAllocationHooks__,DATA", "-o", probe],
            cwd=directory, check=True,
        )
        env = dict(os.environ, PATH=str(product) + os.pathsep + os.environ["PATH"])
        subprocess.run([probe], cwd=directory, env=env, check=True)


if __name__ == "__main__":
    main()
