"""Run independent CI commands in parallel and report every failure cleanly."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import os
import shutil
import subprocess
import sys
import time


def parse_task(raw: str) -> tuple[str, str]:
    if "=" not in raw:
        raise argparse.ArgumentTypeError(f"Task must be formatted as NAME=COMMAND: {raw!r}")
    name, command = raw.split("=", 1)
    name = name.strip()
    command = command.strip()
    if not name or not command:
        raise argparse.ArgumentTypeError(f"Task name and command must be non-empty: {raw!r}")
    return name, command


def run_task(task: tuple[str, str]) -> dict[str, object]:
    name, command = task
    bash = shutil.which("bash")
    start = time.monotonic()
    completed = subprocess.run(
        ["bash", "-eo", "pipefail", "-c", command] if bash else command,
        shell=bash is None,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        errors="replace",
    )
    elapsed = time.monotonic() - start
    return {
        "name": name,
        "command": command,
        "returncode": completed.returncode,
        "output": completed.stdout,
        "elapsed": elapsed,
    }


def run_parallel(tasks: list[tuple[str, str]], stream=None) -> int:
    out = stream if stream is not None else sys.stdout
    in_actions = os.environ.get("GITHUB_ACTIONS") == "true"
    wall_start = time.monotonic()

    with ThreadPoolExecutor(max_workers=len(tasks)) as pool:
        results = list(pool.map(run_task, tasks))

    wall_elapsed = time.monotonic() - wall_start
    failures = []

    for result in results:
        name = result["name"]
        rc = result["returncode"]
        elapsed = result["elapsed"]
        output = result["output"]
        status = "PASS" if rc == 0 else f"FAIL (exit {rc})"

        if in_actions:
            out.write(f"::group::{name} — {status} ({elapsed:.2f}s)\n")
        else:
            out.write(f"=== {name} — {status} ({elapsed:.2f}s) ===\n")

        if output:
            out.write(output)
            if not output.endswith("\n"):
                out.write("\n")

        if in_actions:
            out.write("::endgroup::\n")
            if rc != 0:
                out.write(f"::error::{name} failed with exit code {rc}\n")

        if rc != 0:
            failures.append(result)

    out.write(
        f"Parallel summary: {len(results) - len(failures)}/{len(results)} passed "
        f"in {wall_elapsed:.2f}s wall time.\n"
    )
    if failures:
        failed_names = ", ".join(f"{r['name']} (exit {r['returncode']})" for r in failures)
        out.write(f"Failed tasks: {failed_names}\n")
        return 1
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Run CI tasks in parallel.")
    parser.add_argument(
        "--task",
        action="append",
        required=True,
        type=parse_task,
        help="Task specified as NAME=COMMAND (repeatable).",
    )
    args = parser.parse_args(argv)
    return run_parallel(args.task)


if __name__ == "__main__":
    sys.exit(main())
