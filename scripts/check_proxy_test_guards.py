#!/usr/bin/env python3
"""Check that the Windows proxy integration runner rejects unsafe test inputs."""

from __future__ import annotations

import os
import subprocess
import sys
from unittest.mock import patch

import test_proxy_dll


def require_rejection(result: subprocess.CompletedProcess[str], diagnostic: str) -> None:
    if result.returncode == 0 or diagnostic not in result.stderr or "verified SHA" in result.stdout:
        raise AssertionError(
            f"Expected rejection with {diagnostic!r}, got exit {result.returncode}\n"
            f"stdout: {result.stdout}\nstderr: {result.stderr}"
        )


def main() -> int:
    if len(sys.argv) != 3:
        print("Usage: check_proxy_test_guards.py <proxy_dll> <system_dll>", file=sys.stderr)
        return 2

    env = os.environ.copy()
    env.pop("PYTHONOPTIMIZE", None)
    args = [test_proxy_dll.__file__, *sys.argv[1:], "--expected-sha", "incorrect-build-revision"]
    options = {"capture_output": True, "text": True, "timeout": 30}
    require_rejection(
        subprocess.run([sys.executable, "-O", *args], env=env, **options),
        test_proxy_dll.ASSERTIONS_REQUIRED,
    )

    with patch.dict(os.environ, PYTHONOPTIMIZE="1"):
        require_rejection(subprocess.run([sys.executable, *args], **options), test_proxy_dll.ASSERTIONS_REQUIRED)
        child = test_proxy_dll.run_child("print('child operations started')", [])
        require_rejection(child, test_proxy_dll.ASSERTIONS_REQUIRED)
        if child.stdout:
            raise AssertionError(f"Optimized child executed its test script: {child.stdout}")

    require_rejection(
        subprocess.run([sys.executable, *args], env=env, **options),
        "expected build revision '(incorrect-build-revision)'",
    )
    print("OK: proxy tests reject optimized Python, reject optimized child scripts, and reject an incorrect SHA")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
