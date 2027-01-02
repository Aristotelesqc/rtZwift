#!/usr/bin/env python3
"""Run every OpenGL check of the compiled proxy DLL on this PC's GPU, outside
Zwift, and write one summary that can be posted.

--out receives summary.md, which has no GPU name, path or machine data, and the
full logs, reports and images, which may have some and must stay local. The
directory must be new or empty, so that no result of another build is mixed in.

This is level A evidence for the driver it ran on. It never touches Zwift.

Exit codes: 0 all checks passed, 1 a check failed, 2 invalid usage, 6 nothing
failed but some cases could not run on this driver.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import pathlib
import subprocess
import sys
import time

SCRIPTS = pathlib.Path(__file__).resolve().parent
TIMEOUT_SECONDS = 1800


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("proxy_dll", type=pathlib.Path, help="path to the built rtzwift.dll")
    parser.add_argument("--expected-sha", required=True, help="revision that the DLL was built from")
    parser.add_argument("--out", type=pathlib.Path, required=True, metavar="DIR", help="new or empty directory")
    parser.add_argument("--size", default="3840x2160", metavar="WxH", help="size of the lab (default: 3840x2160)")
    parser.add_argument("--jobs", default="4", help="parallel child processes of the two test scripts")
    parser.add_argument("--allow-software", action="store_true", help="accept a software driver, to try this script")
    parser.add_argument("--child-python", help="passed on to the scripts (for Wine, on Linux)")
    return parser.parse_args(argv)


def run(name: str, command: list[str], out: pathlib.Path) -> int:
    print(f"running {name}...", flush=True)
    with (out / f"{name}.log").open("w", encoding="utf-8") as log:
        try:
            return subprocess.run(command, stdout=log, stderr=subprocess.STDOUT, timeout=TIMEOUT_SECONDS, check=False).returncode
        except subprocess.TimeoutExpired:
            log.write("\nstopped: no end in sight\n")
            return 1


def load(path: pathlib.Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8")) if path.exists() else {}


def suite_row(name: str, code: int, report: dict) -> tuple[str, list[str], bool]:
    """The table row, the cases to name, and whether coverage is missing."""
    counts = ", ".join(f"{count} {status}" for status, count in report.get("counts", {}).items() if count)
    odd = {case["case"]: case["status"] for case in report.get("cases", []) if case["status"] != "passed"}
    notes = [f"- `{name}` / `{case}`: {status}" for case, status in odd.items()]
    gap = bool(report.get("incomplete_cases")) or "unavailable" in odd.values()
    result = "FAILED" if code not in (0, 6) else "passed, with gaps" if gap else "passed"
    return f"| `{name}` | {result} | {counts or 'no report'} |", notes, gap


def main(argv: list[str]) -> int:
    args = parse_args(argv)
    if not args.proxy_dll.is_file():
        print(f"proxy DLL not found: {args.proxy_dll}", file=sys.stderr)
        return 2
    args.out.mkdir(parents=True, exist_ok=True)
    if any(args.out.iterdir()):
        print(f"not empty: {args.out}", file=sys.stderr)
        return 2

    started = time.monotonic()
    common = ["--child-python", args.child_python] if args.child_python else []
    rows, notes, codes, gaps, reports = [], [], [], False, []
    for name in ("test_gl_host", "test_gl_proof"):
        report_path = args.out / f"{name}.json"
        command = [sys.executable, "-B", str(SCRIPTS / f"{name}.py"), str(args.proxy_dll), *common]
        codes.append(run(name, [*command, "--expected-sha", args.expected_sha, "--jobs", args.jobs, "--json", str(report_path)], args.out))
        reports.append(load(report_path))
        row, more, gap = suite_row(name, codes[-1], reports[-1])
        rows.append(row)
        notes += more
        gaps |= gap
    lab_command = [sys.executable, "-B", str(SCRIPTS / "gl_lab.py"), str(args.proxy_dll), *common]
    codes.append(run("gl_lab-self-test", [*lab_command, "--self-test"], args.out))
    rows.append(f"| `gl_lab --self-test` | {'FAILED' if codes[-1] else 'passed'} | |")
    codes.append(run("gl_lab", [*lab_command, "--expected-sha", args.expected_sha, "--size", args.size, "--out", str(args.out / "lab")], args.out))
    lab = load(args.out / "lab" / "report.json")
    rows.append(f"| `gl_lab` at {args.size} | {'FAILED' if codes[-1] else 'passed'} | {'' if lab else 'no report'} |")

    times = []
    for name, mode in lab.get("modes", {}).items():
        if measured := mode.get("costs"):
            values = [f"{measured[key]['mean']:g}" if key in measured else "missing" for key in ("gpu_us", "guard_cpu_us", "checks_cpu_us")]
            times.append(f"| `{name}` | {' | '.join(values)} |")
        notes += [f"- `{name}`, cost: {warning}" for warning in mode.get("warnings", [])]
    failed = any(code not in (0, 6) for code in codes)
    software = lab.get("software_renderer", True)
    if software and not args.allow_software:
        failed = True
        notes.append("- FAILED: this is not a hardware driver, or the lab wrote no report")
    exit_code = 1 if failed else 6 if gaps else 0
    versions = sorted({version for report in reports for version in report.get("gl_versions", [])})
    lines = [
        f"## GPU check: {'FAILED' if failed else 'passed, with gaps' if gaps else 'passed'}",
        "",
        f"Level A, outside Zwift, {'software' if software else 'hardware'} driver. OpenGL: {'; '.join(versions) or 'unknown'}.",
        f"Revision `{args.expected_sha}`, DLL SHA-256 `{hashlib.sha256(args.proxy_dll.read_bytes()).hexdigest()}`, {time.monotonic() - started:.0f} s.",
        "",
        "| Check | Result | Cases |",
        "| --- | --- | --- |",
        *rows,
    ]
    if times:
        lines += ["", "| Pass, mean in µs, VSync off | GPU | Guard, CPU | Checks, CPU |", "| --- | ---: | ---: | ---: |", *times]
    if notes:
        lines += ["", "Cases that did not pass, and warnings:", "", *notes]
    text = "\n".join(lines) + "\n"
    (args.out / "summary.md").write_text(text, encoding="utf-8")
    sys.stdout.reconfigure(encoding="utf-8")
    print("\n" + text)
    return exit_code


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
