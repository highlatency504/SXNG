import argparse
import json
from pathlib import Path
import shutil
from statistics import median
import subprocess
import tempfile


def measure(benchmark, dll, api, workers, samples):
    result = subprocess.check_output(
        [benchmark, dll, api, str(workers), str(samples)], text=True, timeout=30,
    )
    pairs, wall_ns, batch_pairs, p50, p99 = map(int, result.split())
    return {"million_pairs_per_second": pairs * 1000 / wall_ns,
            "batch_p50_ns": p50, "batch_p99_ns": p99, "pairs_per_batch": batch_pairs}


def summarize(trials):
    return {metric: round(median(trial[metric] for trial in trials), 3) for metric in trials[0]}


def main(args):
    baseline = args.baseline.resolve(strict=True)
    candidate = args.candidate.resolve(strict=True)
    source = Path(__file__).with_name("bench_xmem.rs").resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="sxng-xmem-benchmark-") as temporary:
        benchmark = Path(temporary) / "bench-xmem.exe"
        subprocess.run([
            args.rustup, "run", "1.98.1", "rustc", "--edition=2024", "-Copt-level=3",
            "--target=x86_64-pc-windows-msvc", source, "-o", benchmark,
        ], cwd=temporary, check=True, timeout=60)
        for api in ("default", "guest"):
            for workers in (1, 4, 8):
                trials = {"baseline": [], "candidate": []}
                for index in range(args.rounds):
                    order = [("baseline", baseline), ("candidate", candidate)]
                    for label, dll in (order if index % 2 == 0 else reversed(order)):
                        trials[label].append(measure(benchmark, dll, api, workers, args.samples))
                print(json.dumps({"api": api, "workers": workers,
                                  **{label: summarize(data) for label, data in trials.items()}}), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--rustup", default=shutil.which("rustup") or Path.home() / ".cargo/bin/rustup.exe")
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--samples", type=int, default=96)
    args = parser.parse_args()
    if args.rounds < 1 or args.samples < 1:
        parser.error("rounds and samples must be positive")
    main(args)
