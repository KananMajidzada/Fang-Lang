"""Compare compiled Fang binaries on the same generated source and linker inputs."""

import argparse
from pathlib import Path
import statistics
import subprocess
import tempfile
import time


def source(count):
    lines = ["struct Item { value: i32 }", "fn read(x: Item) -> i32 { return x.value }"]
    for index in range(count):
        lines.extend(
            [
                f"fn f_{index}(x: i32) -> i32 {{",
                "let item = Item.{ value: x }",
                "if x < 0 { return 0 }",
                f"return read(item) + {index}",
                "}",
            ]
        )
    lines.append("fn main() -> i32 { return f_0(42) }")
    return "\n".join(lines) + "\n"


def benchmark(compilers, runs):
    with tempfile.TemporaryDirectory(prefix="fang-benchmark-") as directory:
        for command, count in [("check", 2000), ("build", 400)]:
            path = Path(directory, f"{command}.fang")
            path.write_text(source(count), encoding="utf-8")
            args = [command, path.name]
            if command == "build":
                args.extend(["-o", "program"])
            samples = [[] for _ in compilers]
            for iteration in range(runs + 1):
                order = range(len(compilers))
                if iteration % 2:
                    order = reversed(order)
                for index in order:
                    start = time.perf_counter_ns()
                    subprocess.run([compilers[index], *args], cwd=directory, check=True)
                    if iteration:
                        samples[index].append((time.perf_counter_ns() - start) / 1e6)
                    if command == "build":
                        result = subprocess.run([Path(directory, "program")], cwd=directory)
                        if result.returncode != 42:
                            raise RuntimeError(f"built program exited {result.returncode}")
            print(f"{command} — {count} functions, {path.stat().st_size} bytes")
            for compiler, values in zip(compilers, samples):
                print(
                    f"  {compiler}: median {statistics.median(values):.2f} ms "
                    f"(min {min(values):.2f}, max {max(values):.2f})"
                )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compilers", nargs="+", type=lambda path: Path(path).resolve(strict=True))
    parser.add_argument("--runs", type=int, default=15)
    arguments = parser.parse_args()
    if arguments.runs < 1:
        parser.error("--runs must be positive")
    benchmark(arguments.compilers, arguments.runs)
