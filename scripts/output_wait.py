"""Wait for a file that a background thread of the proxy DLL writes.

The proxy writes its log and its traces from its own threads, which die with
the process. A test child must therefore stay alive until the expected text is
on disk: waiting in the parent, after the child has exited, would be too late.
"""

from __future__ import annotations

import pathlib
import time

TIMEOUT_SECONDS = 10.0
# Keeps a child alive a little longer, so that output that must NOT appear
# still has time to be written and noticed.
SETTLE_SECONDS = 0.35
MAX_SHOWN_CHARACTERS = 2000


def read_text(path: pathlib.Path) -> str | None:
    """Return the text, or None while the file cannot be opened."""
    try:
        return path.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return None


def wait_for_text(path: str | pathlib.Path, expected: list[str], timeout: float = TIMEOUT_SECONDS) -> str | None:
    """Wait until `path` holds every `expected` text. Return the problem, or None."""
    path = pathlib.Path(path)
    deadline = time.monotonic() + timeout
    while True:
        # Checked before the last read, so that a stall cannot skip that read.
        expired = time.monotonic() >= deadline
        text = read_text(path)
        missing = [item for item in expected if item not in (text or "")]
        if text is not None and not missing:
            return None
        if expired:
            break
        time.sleep(0.02)
    if text is None:
        return f"{path.name} does not exist after {timeout:g} s, expected {missing}"
    return (
        f"{path.name} still lacks {missing} after {timeout:g} s. "
        f"It has {len(text)} characters, ending with: {text[-MAX_SHOWN_CHARACTERS:]!r}"
    )
