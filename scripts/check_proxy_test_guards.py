#!/usr/bin/env python3
"""Check that the Windows proxy integration runner rejects unsafe test inputs."""

from __future__ import annotations

import os
import pathlib
import subprocess
import sys
import tempfile
from unittest.mock import patch

import test_proxy_dll
from output_wait import wait_for_text


def require_rejection(result: subprocess.CompletedProcess[str], diagnostic: str) -> None:
    if result.returncode == 0 or diagnostic not in result.stderr or "verified SHA" in result.stdout:
        raise AssertionError(
            f"Expected rejection with {diagnostic!r}, got exit {result.returncode}\n"
            f"stdout: {result.stdout}\nstderr: {result.stderr}"
        )


def check_lost_output(proxy_dll: str) -> None:
    """A log line that never reaches the file must fail, and show the file."""
    with tempfile.TemporaryDirectory(prefix="rtzwift-guard-") as tmp:
        root = pathlib.Path(tmp)
        # The start is logged. The failed swap of this script never is.
        written, lost = "initialized (enabled=true", "wglSwapBuffers frame=1"
        case_dir = test_proxy_dll.make_case_dir(root, "lost", pathlib.Path(proxy_dll), b"enabled = true\n")
        wait = test_proxy_dll.expect_output(case_dir / "rtzwift.log", written, lost)
        child = test_proxy_dll.run_child(
            test_proxy_dll.LAST_ERROR_SCRIPT, [str(case_dir / "opengl32.dll"), *wait], cwd=case_dir
        )
        require_rejection(child, f"rtzwift.log still lacks ['{lost}']")
        require_rejection(child, written)

        empty = root / "empty.log"
        empty.touch()
        for path, diagnostic in ((empty, "It has 0 characters"), (root / "absent.log", "does not exist")):
            problem = wait_for_text(path, [written], timeout=0.1)
            if problem is None or diagnostic not in problem:
                raise AssertionError(f"Expected {diagnostic!r} for {path.name}, got {problem!r}")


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
    check_lost_output(sys.argv[1])
    print(
        "OK: proxy tests reject optimized Python, reject optimized child scripts, "
        "reject an incorrect SHA, and reject a lost log line"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
