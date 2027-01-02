#!/usr/bin/env python3
"""Windows integration tests against the compiled release proxy DLL.

Each case copies the release DLL as `opengl32.dll` into a fresh temp directory
and runs in a fresh child process so global config/dispatch/logger caches never
leak between cases. No Zwift files are touched.
"""

from __future__ import annotations

import argparse
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import textwrap

from output_wait import read_text


ASSERTIONS_REQUIRED = "Proxy DLL integration tests require Python assertions. Remove -O and unset PYTHONOPTIMIZE."
SCRIPTS_DIR = str(pathlib.Path(__file__).resolve().parent)


def run_child(script: str, args: list[str], cwd: pathlib.Path | None = None) -> subprocess.CompletedProcess[str]:
    # Guard before the child opens any DLLs. Some assertions also invoke WGL
    # or Win32 operations, which Python would skip in optimized mode.
    checked_script = (
        f"if not __debug__:\n    raise SystemExit({ASSERTIONS_REQUIRED!r})\n"
        f"import sys\nsys.path.insert(0, {SCRIPTS_DIR!r})\n" + script
    )
    return subprocess.run(
        [sys.executable, "-c", checked_script, *args],
        cwd=str(cwd) if cwd else None,
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )


def expect_output(path: pathlib.Path, *expected: str) -> list[str]:
    """Child arguments: stay alive until `path` holds every `expected` text."""
    return [str(path), json.dumps(expected)]


# Ends every child whose log or trace is read afterwards. Without the arguments
# of expect_output(), it only leaves time for unwanted output to appear.
WAIT_FOR_OUTPUT = textwrap.dedent(
    """
    import json
    import sys
    import time

    from output_wait import SETTLE_SECONDS, wait_for_text

    if len(sys.argv) > 2:
        problem = wait_for_text(sys.argv[2], json.loads(sys.argv[3]))
        if problem:
            raise SystemExit(problem)
    time.sleep(SETTLE_SECONDS)
    """
)


LAST_ERROR_SCRIPT = textwrap.dedent(
    """
    import ctypes as c
    import json
    import sys

    dll = c.WinDLL(sys.argv[1], use_last_error=True)
    swap = dll.wglSwapBuffers
    swap.argtypes = [c.c_void_p]
    swap.restype = c.c_int
    make_cur = dll.wglMakeCurrent
    make_cur.argtypes = [c.c_void_p, c.c_void_p]
    make_cur.restype = c.c_int

    out = {"swap": [], "make_current": []}
    for _ in range(2):
        c.set_last_error(6543)
        r = swap(None)
        out["swap"].append([r, c.get_last_error()])
    for _ in range(2):
        c.set_last_error(7654)
        r = make_cur(None, None)
        out["make_current"].append([r, c.get_last_error()])

    """
) + WAIT_FOR_OUTPUT + "print(json.dumps(out))\n"

FREE_LIBRARY_SCRIPT = textwrap.dedent(
    """
    import ctypes as c
    import sys
    import time

    k32 = c.WinDLL("kernel32", use_last_error=True)
    k32.LoadLibraryW.argtypes = [c.c_wchar_p]
    k32.LoadLibraryW.restype = c.c_void_p
    k32.FreeLibrary.argtypes = [c.c_void_p]
    k32.FreeLibrary.restype = c.c_int

    hmod = k32.LoadLibraryW(sys.argv[1])
    assert hmod, f"LoadLibraryW failed: {c.get_last_error()}"
    dll = c.WinDLL(sys.argv[1], handle=hmod)
    swap = dll.wglSwapBuffers
    swap.argtypes = [c.c_void_p]
    swap.restype = c.c_int
    swap(None)
    time.sleep(0.1)
    assert k32.FreeLibrary(hmod) != 0, f"FreeLibrary failed: {c.get_last_error()}"
    time.sleep(0.2)
    print("OK")
    """
)

WGL_FORWARDING_SCRIPT = textwrap.dedent(
    """
    import ctypes as c
    from ctypes import wintypes as w
    import sys

    class PIXELFORMATDESCRIPTOR(c.Structure):
        _fields_ = [
            ("nSize", w.WORD),
            ("nVersion", w.WORD),
            ("dwFlags", w.DWORD),
            ("iPixelType", c.c_ubyte),
            ("cColorBits", c.c_ubyte),
            ("cRedBits", c.c_ubyte),
            ("cRedShift", c.c_ubyte),
            ("cGreenBits", c.c_ubyte),
            ("cGreenShift", c.c_ubyte),
            ("cBlueBits", c.c_ubyte),
            ("cBlueShift", c.c_ubyte),
            ("cAlphaBits", c.c_ubyte),
            ("cAlphaShift", c.c_ubyte),
            ("cAccumBits", c.c_ubyte),
            ("cAccumRedBits", c.c_ubyte),
            ("cAccumGreenBits", c.c_ubyte),
            ("cAccumBlueBits", c.c_ubyte),
            ("cAccumAlphaBits", c.c_ubyte),
            ("cDepthBits", c.c_ubyte),
            ("cStencilBits", c.c_ubyte),
            ("cAuxBuffers", c.c_ubyte),
            ("iLayerType", c.c_ubyte),
            ("bReserved", c.c_ubyte),
            ("dwLayerMask", w.DWORD),
            ("dwVisibleMask", w.DWORD),
            ("dwDamageMask", w.DWORD),
        ]

    user32 = c.WinDLL("user32", use_last_error=True)
    gdi32 = c.WinDLL("gdi32", use_last_error=True)
    gl = c.WinDLL(sys.argv[1], use_last_error=True)

    user32.CreateWindowExW.restype = w.HWND
    user32.CreateWindowExW.argtypes = [
        w.DWORD, w.LPCWSTR, w.LPCWSTR, w.DWORD,
        c.c_int, c.c_int, c.c_int, c.c_int,
        w.HWND, w.HMENU, w.HINSTANCE, c.c_void_p,
    ]
    user32.GetDC.argtypes = [w.HWND]
    user32.GetDC.restype = w.HDC
    user32.ReleaseDC.argtypes = [w.HWND, w.HDC]
    user32.DestroyWindow.argtypes = [w.HWND]

    gdi32.ChoosePixelFormat.argtypes = [w.HDC, c.POINTER(PIXELFORMATDESCRIPTOR)]
    gdi32.ChoosePixelFormat.restype = c.c_int
    gdi32.SetPixelFormat.argtypes = [w.HDC, c.c_int, c.POINTER(PIXELFORMATDESCRIPTOR)]
    gdi32.SetPixelFormat.restype = w.BOOL

    gl.wglCreateContext.argtypes = [w.HDC]
    gl.wglCreateContext.restype = c.c_void_p
    gl.wglMakeCurrent.argtypes = [w.HDC, c.c_void_p]
    gl.wglMakeCurrent.restype = w.BOOL
    gl.wglDeleteContext.argtypes = [c.c_void_p]
    gl.wglDeleteContext.restype = w.BOOL
    gl.wglSwapBuffers.argtypes = [w.HDC]
    gl.wglSwapBuffers.restype = w.BOOL
    gl.wglSwapLayerBuffers.argtypes = [w.HDC, w.DWORD]
    gl.wglSwapLayerBuffers.restype = w.BOOL
    gl.wglSwapMultipleBuffers.argtypes = [w.UINT, c.c_void_p]
    gl.wglSwapMultipleBuffers.restype = w.DWORD
    gl.glClearColor.argtypes = [c.c_float, c.c_float, c.c_float, c.c_float]
    gl.glClearColor.restype = None
    gl.glGetFloatv.argtypes = [c.c_uint, c.POINTER(c.c_float)]
    gl.glGetFloatv.restype = None
    gl.glGetError.argtypes = []
    gl.glGetError.restype = c.c_uint
    gl.glEnable.argtypes = [c.c_uint]
    gl.glDisable.argtypes = [c.c_uint]
    gl.glViewport.argtypes = [c.c_int, c.c_int, c.c_int, c.c_int]
    gl.glScissor.argtypes = [c.c_int, c.c_int, c.c_int, c.c_int]
    gl.glClear.argtypes = [c.c_uint]
    gl.glDepthFunc.argtypes = [c.c_uint]
    gl.glDepthMask.argtypes = [c.c_ubyte]
    gl.glDepthRange.argtypes = [c.c_double, c.c_double]
    gl.glClearDepth.argtypes = [c.c_double]
    gl.glReadBuffer.argtypes = [c.c_uint]
    gl.glDrawBuffer.argtypes = [c.c_uint]
    gl.glStencilFunc.argtypes = [c.c_uint, c.c_int, c.c_uint]
    gl.glStencilOp.argtypes = [c.c_uint, c.c_uint, c.c_uint]
    gl.glStencilMask.argtypes = [c.c_uint]
    gl.glBlendFunc.argtypes = [c.c_uint, c.c_uint]
    gl.glGenTextures.argtypes = [c.c_int, c.POINTER(c.c_uint)]
    gl.glBindTexture.argtypes = [c.c_uint, c.c_uint]
    gl.glDeleteTextures.argtypes = [c.c_int, c.POINTER(c.c_uint)]
    gl.glCopyTexImage2D.argtypes = [c.c_uint, c.c_int, c.c_uint, c.c_int, c.c_int, c.c_int, c.c_int, c.c_int]
    gl.glCopyTexSubImage2D.argtypes = [c.c_uint, c.c_int, c.c_int, c.c_int, c.c_int, c.c_int, c.c_int, c.c_int]
    gl.glBegin.argtypes = [c.c_uint]
    gl.glEnd.argtypes = []
    gl.glNewList.argtypes = [c.c_uint, c.c_uint]
    gl.glEndList.argtypes = []
    gl.glCallList.argtypes = [c.c_uint]
    gl.glCallLists.argtypes = [c.c_int, c.c_uint, c.c_void_p]
    gl.glDeleteLists.argtypes = [c.c_uint, c.c_int]
    gl.glPushAttrib.argtypes = [c.c_uint]
    gl.glPopAttrib.argtypes = []
    gl.glDrawArrays.argtypes = [c.c_uint, c.c_int, c.c_int]
    gl.glDrawElements.argtypes = [c.c_uint, c.c_int, c.c_uint, c.c_void_p]

    hwnd = user32.CreateWindowExW(0, "STATIC", "rtz-test", 0, 0, 0, 64, 64, None, None, None, None)
    assert hwnd, f"CreateWindowExW failed: {c.get_last_error()}"
    hdc = user32.GetDC(hwnd)
    assert hdc, "GetDC failed"

    pfd = PIXELFORMATDESCRIPTOR()
    pfd.nSize = c.sizeof(pfd)
    pfd.nVersion = 1
    pfd.dwFlags = 0x00000004 | 0x00000020 | 0x00000001  # DRAW_TO_WINDOW | SUPPORT_OPENGL | DOUBLEBUFFER
    pfd.iPixelType = 0
    pfd.cColorBits = 32
    pfd.cDepthBits = 24
    pfd.cStencilBits = 8

    pf = gdi32.ChoosePixelFormat(hdc, c.byref(pfd))
    assert pf != 0, "ChoosePixelFormat failed"
    assert gdi32.SetPixelFormat(hdc, pf, c.byref(pfd)) != 0, "SetPixelFormat failed"

    hglrc = gl.wglCreateContext(hdc)
    assert hglrc, "wglCreateContext failed"
    assert gl.wglMakeCurrent(hdc, hglrc) != 0, "wglMakeCurrent failed"

    # Exercise both cold (first call) and warm (cached thunk) forwarding.
    for attempt in range(2):
        gl.glClearColor(0.25, 0.5, 0.75, 1.0)
        buf = (c.c_float * 4)()
        gl.glGetFloatv(0x0C22, buf)  # GL_COLOR_CLEAR_VALUE
        vals = [round(buf[i], 4) for i in range(4)]
        assert vals == [0.25, 0.5, 0.75, 1.0], f"attempt {attempt}: got {vals}"
        err = gl.glGetError()
        assert err == 0, f"attempt {attempt}: glGetError() = {err}"

    # Exercise all 23 promoted GL 1.1 hooks under GDI 1.1.
    gl.glPushAttrib(0x000FFFFF)  # GL_ALL_ATTRIB_BITS
    gl.glEnable(0x0B71)          # GL_DEPTH_TEST
    gl.glViewport(0, 0, 64, 64)
    gl.glScissor(0, 0, 64, 64)
    gl.glDepthFunc(0x0201)       # GL_LESS
    gl.glDepthMask(1)
    gl.glDepthRange(0.0, 1.0)
    gl.glClearDepth(1.0)
    gl.glReadBuffer(0x0405)      # GL_BACK
    gl.glDrawBuffer(0x0405)      # GL_BACK
    gl.glStencilFunc(0x0207, 0, 0xFF)
    gl.glStencilOp(0x1E00, 0x1E00, 0x1E00)
    gl.glStencilMask(0xFF)
    gl.glBlendFunc(1, 0)         # GL_ONE, GL_ZERO
    gl.glClear(0x4000 | 0x0100)  # COLOR | DEPTH

    tex = c.c_uint(0)
    gl.glGenTextures(1, c.byref(tex))
    gl.glBindTexture(0x0DE1, tex.value)
    gl.glCopyTexImage2D(0x0DE1, 0, 0x1908, 0, 0, 16, 16, 0)
    gl.glCopyTexSubImage2D(0x0DE1, 0, 0, 0, 0, 0, 8, 8)
    gl.glBindTexture(0x0DE1, 0)
    gl.glDeleteTextures(1, c.byref(tex))

    gl.glNewList(1, 0x1300)      # GL_COMPILE
    gl.glEndList()
    gl.glCallList(1)
    list_ids = (c.c_int * 1)(1)
    gl.glCallLists(1, 0x1404, list_ids)  # GL_INT
    gl.glDeleteLists(1, 1)

    gl.glBegin(0x0004)           # GL_TRIANGLES
    gl.glEnd()
    gl.glDrawArrays(0x0004, 0, 0)
    gl.glDrawElements(0x0004, 0, 0x1403, None)  # GL_UNSIGNED_SHORT
    gl.glDisable(0x0B71)
    gl.glPopAttrib()
    err = gl.glGetError()
    assert err == 0, f"promoted GL 1.1 hooks left glGetError() = {err}"

    assert gl.wglSwapBuffers(hdc) != 0, "wglSwapBuffers failed"
    assert gl.glGetError() == 0, "wglSwapBuffers left GL error"
    assert gl.wglSwapLayerBuffers(hdc, 1) != 0, "wglSwapLayerBuffers(WGL_SWAP_MAIN_PLANE) failed"
    assert gl.glGetError() == 0, "wglSwapLayerBuffers left GL error"
    # Exercise wglSwapMultipleBuffers twice to verify warning is logged once.
    gl.wglSwapMultipleBuffers(0, None)
    gl.wglSwapMultipleBuffers(0, None)
    assert gl.wglMakeCurrent(None, None) != 0, "release context failed"
    assert gl.wglDeleteContext(hglrc) != 0, "wglDeleteContext failed"
    user32.ReleaseDC(hwnd, hdc)
    user32.DestroyWindow(hwnd)
    """
) + WAIT_FOR_OUTPUT + 'print("OK")\n'

TRACE_FRAME_SCRIPT = textwrap.dedent(
    """
    import ctypes as c
    from ctypes import wintypes as w
    import sys

    class PIXELFORMATDESCRIPTOR(c.Structure):
        _fields_ = [
            ("nSize", w.WORD),
            ("nVersion", w.WORD),
            ("dwFlags", w.DWORD),
            ("iPixelType", c.c_ubyte),
            ("cColorBits", c.c_ubyte),
            ("cRedBits", c.c_ubyte),
            ("cRedShift", c.c_ubyte),
            ("cGreenBits", c.c_ubyte),
            ("cGreenShift", c.c_ubyte),
            ("cBlueBits", c.c_ubyte),
            ("cBlueShift", c.c_ubyte),
            ("cAlphaBits", c.c_ubyte),
            ("cAlphaShift", c.c_ubyte),
            ("cAccumBits", c.c_ubyte),
            ("cAccumRedBits", c.c_ubyte),
            ("cAccumGreenBits", c.c_ubyte),
            ("cAccumBlueBits", c.c_ubyte),
            ("cAccumAlphaBits", c.c_ubyte),
            ("cDepthBits", c.c_ubyte),
            ("cStencilBits", c.c_ubyte),
            ("cAuxBuffers", c.c_ubyte),
            ("iLayerType", c.c_ubyte),
            ("bReserved", c.c_ubyte),
            ("dwLayerMask", w.DWORD),
            ("dwVisibleMask", w.DWORD),
            ("dwDamageMask", w.DWORD),
        ]

    user32 = c.WinDLL("user32", use_last_error=True)
    gdi32 = c.WinDLL("gdi32", use_last_error=True)
    gl = c.WinDLL(sys.argv[1], use_last_error=True)

    user32.CreateWindowExW.restype = w.HWND
    user32.CreateWindowExW.argtypes = [
        w.DWORD, w.LPCWSTR, w.LPCWSTR, w.DWORD,
        c.c_int, c.c_int, c.c_int, c.c_int,
        w.HWND, w.HMENU, w.HINSTANCE, c.c_void_p,
    ]
    user32.GetDC.argtypes = [w.HWND]
    user32.GetDC.restype = w.HDC
    user32.ReleaseDC.argtypes = [w.HWND, w.HDC]
    user32.DestroyWindow.argtypes = [w.HWND]

    gdi32.ChoosePixelFormat.argtypes = [w.HDC, c.POINTER(PIXELFORMATDESCRIPTOR)]
    gdi32.ChoosePixelFormat.restype = c.c_int
    gdi32.SetPixelFormat.argtypes = [w.HDC, c.c_int, c.POINTER(PIXELFORMATDESCRIPTOR)]
    gdi32.SetPixelFormat.restype = w.BOOL

    gl.wglCreateContext.argtypes = [w.HDC]
    gl.wglCreateContext.restype = c.c_void_p
    gl.wglMakeCurrent.argtypes = [w.HDC, c.c_void_p]
    gl.wglMakeCurrent.restype = w.BOOL
    gl.wglDeleteContext.argtypes = [c.c_void_p]
    gl.wglDeleteContext.restype = w.BOOL
    gl.wglSwapBuffers.argtypes = [w.HDC]
    gl.wglSwapBuffers.restype = w.BOOL
    gl.glGetError.argtypes = []
    gl.glGetError.restype = c.c_uint
    gl.glEnable.argtypes = [c.c_uint]
    gl.glDisable.argtypes = [c.c_uint]
    gl.glViewport.argtypes = [c.c_int, c.c_int, c.c_int, c.c_int]
    gl.glClear.argtypes = [c.c_uint]
    gl.glBegin.argtypes = [c.c_uint]
    gl.glEnd.argtypes = []
    gl.glPushAttrib.argtypes = [c.c_uint]
    gl.glPopAttrib.argtypes = []
    gl.glDrawArrays.argtypes = [c.c_uint, c.c_int, c.c_int]
    gl.glNewList.argtypes = [c.c_uint, c.c_uint]
    gl.glNewList.restype = None
    gl.glEndList.argtypes = []
    gl.glEndList.restype = None
    gl.glCallList.argtypes = [c.c_uint]
    gl.glCallList.restype = None
    gl.glDeleteLists.argtypes = [c.c_uint, c.c_int]
    gl.glDeleteLists.restype = None

    hwnd = user32.CreateWindowExW(0, "STATIC", "rtz-trace", 0, 0, 0, 64, 64, None, None, None, None)
    assert hwnd
    hdc = user32.GetDC(hwnd)
    assert hdc

    pfd = PIXELFORMATDESCRIPTOR()
    pfd.nSize = c.sizeof(pfd)
    pfd.nVersion = 1
    pfd.dwFlags = 0x00000004 | 0x00000020 | 0x00000001
    pfd.iPixelType = 0
    pfd.cColorBits = 32
    pfd.cDepthBits = 24
    pf = gdi32.ChoosePixelFormat(hdc, c.byref(pfd))
    assert pf != 0 and gdi32.SetPixelFormat(hdc, pf, c.byref(pfd)) != 0

    hglrc = gl.wglCreateContext(hdc)
    assert hglrc and gl.wglMakeCurrent(hdc, hglrc) != 0

    # Swap 1 arms and begins capturing frame 2.
    assert gl.wglSwapBuffers(hdc) != 0
    gl.glPushAttrib(0x000FFFFF)
    gl.glViewport(0, 0, 64, 64)
    gl.glEnable(0x0B71)
    gl.glClear(0x4000)
    gl.glNewList(1, 0x1300)  # GL_COMPILE
    gl.glDrawArrays(0x0004, 0, 0)
    gl.glClear(0x4000)
    gl.glEndList()
    gl.glBegin(0x0004)
    gl.glEnd()
    gl.glDrawArrays(0x0004, 0, 0)
    gl.glDisable(0x0B71)
    gl.glPopAttrib()
    err = gl.glGetError()
    assert err == 0, f"trace frame left glGetError() = {err}"

    # Swap 2 finalizes frame 2 and submits trace to background TraceWriter.
    assert gl.wglSwapBuffers(hdc) != 0
    err_after_swap2 = gl.glGetError()
    assert err_after_swap2 == 0, f"post-final-swap left glGetError() = {err_after_swap2}"
    gl.glCallList(1)
    err_after_replay = gl.glGetError()
    assert err_after_replay == 0, f"display-list replay left glGetError() = {err_after_replay}"
    gl.glDeleteLists(1, 1)
    assert gl.wglMakeCurrent(None, None) != 0
    assert gl.wglDeleteContext(hglrc) != 0
    user32.ReleaseDC(hwnd, hdc)
    user32.DestroyWindow(hwnd)
    """
) + WAIT_FOR_OUTPUT + 'print("OK")\n'


def make_case_dir(root: pathlib.Path, name: str, proxy_dll: pathlib.Path, cfg_bytes: bytes | None) -> pathlib.Path:
    case_dir = root / name
    case_dir.mkdir(parents=True, exist_ok=True)
    shutil.copy2(proxy_dll, case_dir / "opengl32.dll")
    if cfg_bytes is not None:
        (case_dir / "config.toml").write_bytes(cfg_bytes)
    return case_dir


def main(argv: list[str]) -> int:
    if not __debug__:
        print(ASSERTIONS_REQUIRED, file=sys.stderr)
        return 2

    parser = argparse.ArgumentParser(
        description="Run isolated Windows integration tests against the compiled release proxy DLL."
    )
    parser.add_argument("proxy_dll", help="Path to rtzwift.dll")
    parser.add_argument("system_dll", help="Path to system opengl32.dll")
    parser.add_argument(
        "--expected-sha",
        default=os.environ.get("RTZ_GIT_SHA") or None,
        help="Expected embedded build revision string in rtzwift.log startup banners",
    )
    args = parser.parse_args(argv[1:])

    proxy_dll = pathlib.Path(args.proxy_dll).resolve()
    system_dll = pathlib.Path(args.system_dll).resolve()
    expected_sha: str | None = args.expected_sha.strip() if args.expected_sha else None

    def check_sha(case_name: str, log_text: str) -> None:
        if expected_sha is not None:
            marker = f"({expected_sha})"
            assert marker in log_text, (
                f"case {case_name}: expected build revision {marker!r} in log: {log_text}"
            )

    with tempfile.TemporaryDirectory(prefix="rtzwift-it-") as tmp:
        root = pathlib.Path(tmp)

        # 1. System control for GetLastError() parity
        ctrl_proc = run_child(LAST_ERROR_SCRIPT, [str(system_dll)])
        assert ctrl_proc.returncode == 0, f"system control failed: {ctrl_proc.stderr}"
        control = json.loads(ctrl_proc.stdout.strip())
        print(f"control GetLastError: {control}")

        # 2. Cold & warm GetLastError() parity + fail-closed config matrix
        # Not hexadecimal: the log holds a revision, which could contain it.
        invalid_cfg = b'enabled = false\nlog_level = "SYNTH_LEVEL" # RIDER_SYNTH_725\n'
        misspelled_cfg = b"enabeld = false\n"
        utf16_cfg = b"\xff\xfe" + "enabled = false\n".encode("utf-16-le")

        # The last item is what the child waits for in rtzwift.log. The reason for
        # a fail-closed start is a second line, where a secret could leak.
        disabled_line = "disabled by configuration"
        matrix: list[tuple[str, bytes | None, list[str]]] = [
            ("disabled", b"enabled = false\n", []),
            ("enabled", b"enabled = true\n", ["initialized (enabled=true"]),
            ("missing", None, [disabled_line, "config.toml not found"]),
            ("invalid", invalid_cfg, [disabled_line, "config.toml: "]),
            ("misspelled", misspelled_cfg, [disabled_line, "config.toml: "]),
            ("utf16", utf16_cfg, [disabled_line, "could not be read as UTF-8"]),
        ]

        for name, cfg_bytes, expected in matrix:
            case_dir = make_case_dir(root, name, proxy_dll, cfg_bytes)
            log_path = case_dir / "rtzwift.log"
            wait_args = expect_output(log_path, *expected) if expected else []
            proc = run_child(LAST_ERROR_SCRIPT, [str(case_dir / "opengl32.dll"), *wait_args], cwd=case_dir)
            assert proc.returncode == 0, f"case {name} failed (rc={proc.returncode}): {proc.stderr}"
            result = json.loads(proc.stdout.strip())
            assert result == control, (
                f"case {name}: GetLastError mismatch vs system control: "
                f"got {result}, expected {control}"
            )

            log_text = read_text(log_path)
            if name == "disabled":
                assert log_text is None, f"clean disabled must not create a log: {log_text!r}"
            elif name == "enabled":
                assert log_text is not None, "enabled case must create rtzwift.log"
                assert "initialized (enabled=true" in log_text, log_text
                assert "frame=1" not in log_text, f"failed swap must not consume frame=1: {log_text}"
                check_sha(name, log_text)
            elif name == "missing":
                assert log_text is not None, "missing config must log fail-closed reason"
                assert "disabled by configuration" in log_text, log_text
                assert "config.toml not found" in log_text, log_text
                assert "enabled=true" not in log_text, log_text
                check_sha(name, log_text)
            elif name == "invalid":
                assert log_text is not None, "invalid config must log fail-closed reason"
                assert "disabled by configuration" in log_text, log_text
                assert "enabled=true" not in log_text, log_text
                for secret in ("RIDER_SYNTH_725", "SYNTH_LEVEL"):
                    assert secret not in log_text, f"log leaked {secret!r}: {log_text}"
                check_sha(name, log_text)
            elif name == "misspelled":
                assert log_text is not None, "misspelled config must log fail-closed reason"
                assert "disabled by configuration" in log_text, log_text
                assert "enabled=true" not in log_text, log_text
                assert "enabeld" not in log_text, log_text
                check_sha(name, log_text)
            elif name == "utf16":
                assert log_text is not None, "utf16 config must log fail-closed reason"
                assert "disabled by configuration" in log_text, log_text
                assert "could not be read as UTF-8" in log_text, log_text
                assert "enabled=true" not in log_text, log_text
                check_sha(name, log_text)

            print(f"OK: case '{name}' (GetLastError parity + config/log checks)")

        # 3. Dynamic LoadLibraryW -> wglSwapBuffers -> FreeLibrary survival
        unload_dir = make_case_dir(root, "unload", proxy_dll, b"enabled = true\n")
        unload_proc = run_child(FREE_LIBRARY_SCRIPT, [str(unload_dir / "opengl32.dll")], cwd=unload_dir)
        assert unload_proc.returncode == 0, (
            f"FreeLibrary survival test failed (rc={unload_proc.returncode}): {unload_proc.stderr}"
        )
        print("OK: dynamic LoadLibraryW -> wglSwapBuffers -> FreeLibrary survived")

        # 4. Multi-argument forwarding and real WGL context lifecycle
        wgl_dir = make_case_dir(root, "wgl", proxy_dll, b"enabled = true\nswap_log_interval = 1\n")
        wgl_log_path = wgl_dir / "rtzwift.log"
        wgl_wait = expect_output(
            wgl_log_path,
            "GL context (made current)",
            "GL context (presenting)",
            "wglSwapBuffers frame=1 result=1",
            "wglSwapLayerBuffers frame=2 result=1",
            "wglSwapMultipleBuffers called; multi-buffer presentation is unsupported",
        )
        wgl_proc = run_child(WGL_FORWARDING_SCRIPT, [str(wgl_dir / "opengl32.dll"), *wgl_wait], cwd=wgl_dir)
        assert wgl_proc.returncode == 0, (
            f"WGL forwarding test failed (rc={wgl_proc.returncode}): {wgl_proc.stderr}"
        )
        wgl_log = read_text(wgl_log_path)
        assert wgl_log is not None, "WGL case must produce rtzwift.log"
        check_sha("wgl", wgl_log)
        assert "GL context (made current)" in wgl_log, wgl_log
        assert "GL context (presenting)" in wgl_log, wgl_log
        assert "wglSwapBuffers frame=1 result=1" in wgl_log, wgl_log
        assert "wglSwapLayerBuffers frame=2 result=1" in wgl_log, wgl_log
        assert wgl_log.count("wglSwapMultipleBuffers called; multi-buffer presentation is unsupported") == 1, wgl_log
        sha_note = f", verified SHA={expected_sha}" if expected_sha else ""
        print(f"OK: WGL lifecycle + 23 GL 1.1 hooks + wglSwapLayer/MultipleBuffers{sha_note}")

        # 5. Deterministic one-shot frame trace (trace_on_frame = 2 captures swap 1 -> swap 2)
        trace_dir = make_case_dir(root, "trace_f2", proxy_dll, b"enabled = true\ntrace_on_frame = 2\n")
        trace_path = trace_dir / "rtzwift-frame-trace-f2.txt"
        # [coverage] is the last section of a trace.
        trace_wait = expect_output(trace_path, "[coverage]", "unwrapped_wgl_proc_count=")
        trace_proc = run_child(TRACE_FRAME_SCRIPT, [str(trace_dir / "opengl32.dll"), *trace_wait], cwd=trace_dir)
        assert trace_proc.returncode == 0, (
            f"trace_on_frame=2 test failed (rc={trace_proc.returncode}): {trace_proc.stderr}"
        )
        trace_text = read_text(trace_path)
        assert trace_text is not None, "trace_on_frame=2 must produce rtzwift-frame-trace-f2.txt"
        assert "# rtZwift frame trace" in trace_text, trace_text
        check_sha("trace_f2", trace_text)
        for marker in (
            "[initial_snapshot]",
            "[events]",
            "[coverage]",
            "skipped=",
            "scope=capture_frame_includes_readbacks",
            "unhooked_gl11_count=",
            "unwrapped_wgl_proc_count=",
            "Viewport",
            "Enable",
            "Clear",
            "BeginPrimitive",
            "PopAttrib",
            "DrawArrays",
        ):
            assert marker in trace_text, f"trace missing {marker!r}: {trace_text}"
        user = os.environ.get("USERNAME", "")
        if len(user) >= 4:
            assert user.lower() not in trace_text.lower(), f"trace leaked username: {trace_text}"
        assert "c:\\users\\" not in trace_text.lower(), f"trace leaked user path: {trace_text}"
        print(f"OK: trace_on_frame=2 off-thread trace file + zero GL errors + PII scrub{sha_note}")

    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
