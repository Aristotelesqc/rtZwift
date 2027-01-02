#!/usr/bin/env python3
"""Run the compiled proxy DLL on a real modern OpenGL driver, outside Zwift.

Every case runs in fresh child processes, once per mode:

* stock:    the system opengl32.dll alone (the reference)
* disabled: the proxy with `enabled = false`
* idle:     the proxy enabled, with nothing to do
* trace:    the proxy capturing frame 2

The proxy must leave GL errors, pixels and GL state exactly as stock does, and
the captured trace must contain the presented image. This is level A evidence
for the driver it ran on (docs/agents/hybrid-development.md). It proves nothing
about Zwift. It never installs a driver and never touches Zwift files.

Exit codes: 0 all checks ran and passed, 1 a check failed, 2 invalid usage,
6 nothing failed but some checks could not run on this driver.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import ctypes as c
import hashlib
import json
import os
import pathlib
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass, field

from output_wait import SETTLE_SECONDS, wait_for_text

REPORT_VERSION = 1
SIZE = 64
CORE, COMPAT = 1, 2
FORWARD_COMPATIBLE = 2
CANARY = "RtzCanary"
RESULT_PREFIX = "RTZ-RESULT "
MODES = {
    "stock": None,
    "disabled": "enabled = false\n",
    "idle": "enabled = true\n",
    "trace": "enabled = true\ntrace_on_frame = 2\n",
}

# What the proxy must have written before a child exits. The writer threads die
# with the process. [coverage] is the last section of a trace.
STARTUP_LOG = ("rtzwift.log", ["initialized (enabled=true"])
EXPECTED_OUTPUT = {
    "idle": [STARTUP_LOG],
    "trace": [STARTUP_LOG, ("rtzwift-frame-trace-f2.txt", ["[coverage]", "unwrapped_wgl_proc_count="])],
}

# --------------------------------------------------------------------------
# Cases
# --------------------------------------------------------------------------


@dataclass(frozen=True)
class KnownFailure:
    """A defect that is tracked elsewhere. Any other symptom still fails."""

    check: str
    symptom: str
    issue: str


@dataclass(frozen=True)
class Case:
    name: str
    scene: str
    version: tuple[int, int] = (4, 5)
    profile: int = COMPAT
    flags: int = 0
    # Mesa-only settings. On another driver the case is reported unavailable.
    mesa_env: dict[str, str] = field(default_factory=dict)
    # The trace must hold the image presented by frame 2.
    presents: bool = True
    # How many samples of the window the trace may hold, if that matters.
    window_samples: int | None = None
    # An extension that must be missing for the case to mean anything.
    without_extension: str | None = None
    # The case fails when its known failure stops happening.
    known_failure: KnownFailure | None = None
    # How often the tracer must leave a window that stopped presenting while a
    # capture is running there, which abandons that capture.
    window_switches: int = 0
    # Accepted numbers of switches to the last window after the trace is
    # complete. A capture runs from swap 1 to swap 2, so a switch that abandons
    # nothing can only come later.
    late_switches: tuple[int, ...] = (0,)
    # Added to config.toml in trace mode.
    trace_config: str = ""
    # Timestamp pairs that the traced context lost to an abandoned capture.
    missed_timings: int = 0


GL33 = {"MESA_GL_VERSION_OVERRIDE": "3.3COMPAT"}
DSA = "GL_ARB_direct_state_access"
NO_DSA = {**GL33, "MESA_EXTENSION_OVERRIDE": f"-{DSA}"}

CASES = [
    Case("window", "window"),
    Case("fbo-compatibility", "fbo"),
    Case("fbo-core", "fbo", profile=CORE),
    Case("blit-to-window", "blit"),
    Case("msaa-resolve", "msaa"),
    Case("twenty-targets", "many"),
    Case(
        "twenty-targets-then-leave",
        "many_leave",
    ),
    Case(
        "twenty-targets-deleted-binding",
        "many_deleted",
    ),
    # An FBO stays bound at the swap, so a GL_DOUBLEBUFFER query describes that
    # FBO. The tracer must still read the back buffer.
    Case(
        "fifteen-draws-then-named-blit",
        "named_blit",
    ),
    Case("window-redrawn-then-leave", "redrawn_leave"),
    Case("window-cleared-then-leave", "cleared_leave"),
    Case("window-clear-buffer-then-leave", "clear_buffer_leave"),
    Case("window-cleared-after-deleted-binding", "cleared_deleted"),
    Case("window-drawn-before-reused-name", "reused_name"),
    Case("window-cleared-between-targets", "clear_loop", window_samples=1),
    Case("delete-bound-fbo", "delete_bound", profile=CORE),
    Case("split-read-and-draw-fbo", "split"),
    Case("display-list", "display_list"),
    Case("display-list-msaa", "display_list_msaa"),
    Case("conditional-render", "conditional"),
    Case("hostile-readback-state", "hostile"),
    Case("private-labels", "labels"),
    Case("overlay-plane-swap", "overlay_swap"),
    Case("replaced-window", "replaced_window", window_switches=1, missed_timings=1),
    Case("replaced-window-and-context", "replaced_context", window_switches=1),
    # Whether the tracer still watches presents after the trace depends on when
    # the driver returns the GPU timing, so a late switch may or may not happen.
    Case("kept-window", "kept_window", late_switches=(0, 1)),
    # With a hotkey set, the tracer always watches presents. Nobody presses F24.
    Case("kept-window-watched", "kept_window", late_switches=(1,), trace_config='trace_hotkey = "F24"\n'),
    Case("forward-compatible-3.1", "fbo", (3, 1), 0, FORWARD_COMPATIBLE, {"MESA_GL_VERSION_OVERRIDE": "3.1"}),
    Case("array-layer-3.3", "array", (3, 3), mesa_env=GL33),
    Case("cube-face-3.3", "cube", (3, 3), mesa_env=GL33),
    Case("cube-face-without-dsa", "cube", (3, 3), mesa_env=NO_DSA, without_extension=DSA),
    Case("depth-samples", "depth", presents=False),
]

# --------------------------------------------------------------------------
# Child process: one scene on one DLL
# --------------------------------------------------------------------------

UINT, INT, PTR, FLOAT, BYTE = c.c_uint, c.c_int, c.c_void_p, c.c_float, c.c_ubyte

EXPORTS = {
    "wglCreateContext": (PTR, PTR),
    "wglMakeCurrent": (INT, PTR, PTR),
    "wglDeleteContext": (INT, PTR),
    "wglSwapBuffers": (INT, PTR),
    "wglSwapLayerBuffers": (INT, PTR, UINT),
    "wglGetProcAddress": (PTR, c.c_char_p),
    "glGetError": (UINT,),
    "glGetString": (c.c_char_p, UINT),
    "glGetIntegerv": (None, UINT, PTR),
    "glGetFloatv": (None, UINT, PTR),
    "glIsEnabled": (BYTE, UINT),
    "glEnable": (None, UINT),
    "glDisable": (None, UINT),
    "glClear": (None, UINT),
    "glClearColor": (None, FLOAT, FLOAT, FLOAT, FLOAT),
    "glDrawArrays": (None, UINT, INT, INT),
    "glViewport": (None, INT, INT, INT, INT),
    "glScissor": (None, INT, INT, INT, INT),
    "glGenTextures": (None, INT, PTR),
    "glBindTexture": (None, UINT, UINT),
    "glTexImage2D": (None, UINT, INT, INT, INT, INT, INT, UINT, UINT, PTR),
    "glTexParameteri": (None, UINT, UINT, INT),
    "glNewList": (None, UINT, UINT),
    "glEndList": (None,),
    "glCallList": (None, UINT),
    "glReadBuffer": (None, UINT),
    "glReadPixels": (None, INT, INT, INT, INT, UINT, UINT, PTR),
    "glPixelStorei": (None, UINT, INT),
    "glPixelTransferf": (None, UINT, FLOAT),
    "glDrawBuffer": (None, UINT),
    "glClearDepth": (None, c.c_double),
}
MODERN = {
    "wglCreateContextAttribsARB": (PTR, PTR, PTR, PTR),
    "glGetStringi": (c.c_char_p, UINT, UINT),
    "glCreateShader": (UINT, UINT),
    "glShaderSource": (None, UINT, INT, PTR, PTR),
    "glCompileShader": (None, UINT),
    "glCreateProgram": (UINT,),
    "glAttachShader": (None, UINT, UINT),
    "glLinkProgram": (None, UINT),
    "glGetProgramiv": (None, UINT, UINT, PTR),
    "glUseProgram": (None, UINT),
    "glGetUniformLocation": (INT, UINT, c.c_char_p),
    "glUniform4f": (None, INT, FLOAT, FLOAT, FLOAT, FLOAT),
    "glGenVertexArrays": (None, INT, PTR),
    "glBindVertexArray": (None, UINT),
    "glGenFramebuffers": (None, INT, PTR),
    "glBindFramebuffer": (None, UINT, UINT),
    "glDeleteFramebuffers": (None, INT, PTR),
    "glCheckFramebufferStatus": (UINT, UINT),
    "glFramebufferTexture2D": (None, UINT, UINT, UINT, UINT, INT),
    "glFramebufferTextureLayer": (None, UINT, UINT, UINT, INT, INT),
    "glBlitFramebuffer": (None, *[INT] * 8, UINT, UINT),
    "glBlitNamedFramebuffer": (None, UINT, UINT, *[INT] * 8, UINT, UINT),
    "glGenRenderbuffers": (None, INT, PTR),
    "glBindRenderbuffer": (None, UINT, UINT),
    "glRenderbufferStorage": (None, UINT, UINT, INT, INT),
    "glRenderbufferStorageMultisample": (None, UINT, INT, UINT, INT, INT),
    "glFramebufferRenderbuffer": (None, UINT, UINT, UINT, UINT),
    "glTexImage3D": (None, UINT, INT, INT, INT, INT, INT, INT, UINT, UINT, PTR),
    "glGenBuffers": (None, INT, PTR),
    "glBindBuffer": (None, UINT, UINT),
    "glBufferData": (None, UINT, c.c_ssize_t, PTR, UINT),
    "glClampColor": (None, UINT, UINT),
    "glClearBufferfv": (None, UINT, INT, PTR),
    "glGenQueries": (None, INT, PTR),
    "glBeginQuery": (None, UINT, UINT),
    "glEndQuery": (None, UINT),
    "glBeginConditionalRender": (None, UINT, UINT),
    "glEndConditionalRender": (None,),
    "glPushDebugGroup": (None, UINT, UINT, INT, c.c_char_p),
    "glPopDebugGroup": (None,),
    "glObjectLabel": (None, UINT, UINT, INT, c.c_char_p),
}

FB, READ_FB, DRAW_FB, COLOR0 = 0x8D40, 0x8CA8, 0x8CA9, 0x8CE0
TEX_2D, TEX_ARRAY, TEX_CUBE, CUBE_POS_X = 0x0DE1, 0x8C1A, 0x8513, 0x8515
RGBA8, RGBA, UBYTE, COLOR_BIT, NEAREST, BACK = 0x8058, 0x1908, 0x1401, 0x4000, 0x2600, 0x0405

# State compared with stock at every checkpoint: name -> (enum, value count).
STATE_INTS = {
    "draw_fbo": (0x8CA6, 1),
    "read_fbo": (0x8CAA, 1),
    "renderbuffer": (0x8CA7, 1),
    "program": (0x8B8D, 1),
    "vao": (0x85B5, 1),
    "array_buffer": (0x8894, 1),
    "pixel_pack_buffer": (0x88ED, 1),
    "pixel_unpack_buffer": (0x88EF, 1),
    "active_texture": (0x84E0, 1),
    "texture_2d": (0x8069, 1),
    "read_buffer": (0x0C02, 1),
    "draw_buffer": (0x0C01, 1),
    "viewport": (0x0BA2, 4),
    "scissor_box": (0x0C10, 4),
    "color_mask": (0x0C23, 4),
    "clamp_read_color": (0x891C, 1),
    "pack_alignment": (0x0D05, 1),
    "pack_row_length": (0x0D02, 1),
    "pack_skip_pixels": (0x0D04, 1),
    "pack_skip_rows": (0x0D03, 1),
    "pack_swap_bytes": (0x0D00, 1),
    "pack_image_height": (0x806C, 1),
    "unpack_alignment": (0x0CF5, 1),
    "unpack_row_length": (0x0CF2, 1),
}
STATE_ENABLES = {
    "scissor_test": 0x0C11,
    "blend": 0x0BE2,
    "depth_test": 0x0B71,
    "stencil_test": 0x0B90,
    "cull_face": 0x0B44,
    "framebuffer_srgb": 0x8DB9,
    "dither": 0x0BD0,
}
STATE_COMPAT_FLOATS = {"red_scale": 0x0D14, "red_bias": 0x0D15, "alpha_scale": 0x0D1C, "depth_scale": 0x0D1E}


class Unavailable(Exception):
    """The driver cannot run this case."""


class Host:
    """A window, a GL context and the few helpers that the scenes share."""

    def __init__(self, dll: str, case: Case) -> None:
        from ctypes import wintypes as w

        self.case = case
        self.errors: list[str] = []
        self.state: dict[str, dict] = {}
        self.pixels: dict[str, str] = {}
        self.expectation_errors: list[str] = []
        self.window_readable = True
        self.present_max: float | None = None

        user32, gdi32 = c.WinDLL("user32"), c.WinDLL("gdi32")
        self.user32, self.gdi32 = user32, gdi32
        gl = c.WinDLL(dll)
        for name, (ret, *args) in EXPORTS.items():
            fn = getattr(gl, name)
            fn.restype, fn.argtypes = ret, args
            setattr(self, name, fn)
        user32.CreateWindowExW.restype = PTR
        user32.CreateWindowExW.argtypes = [w.DWORD, w.LPCWSTR, w.LPCWSTR, w.DWORD, *[INT] * 4, *[PTR] * 4]
        user32.GetDC.restype, user32.GetDC.argtypes = PTR, [PTR]
        gdi32.ChoosePixelFormat.argtypes = [PTR, PTR]
        gdi32.SetPixelFormat.argtypes = [PTR, INT, PTR]

        self.contexts: list[int] = []
        self.window, self.dc = self.new_window()
        self.ctx = self.wglCreateContext(self.dc)
        if not self.ctx or not self.wglMakeCurrent(self.dc, self.ctx):
            raise RuntimeError("no legacy GL context")
        self._create_requested_context()
        for name in MODERN:
            setattr(self, name, self._modern(name))
        self.version_text = self.glGetString(0x1F02).decode()
        self.renderer = self.glGetString(0x1F01).decode()
        self.version = tuple(int(x) for x in re.match(r"(\d+)\.(\d+)", self.version_text).groups())
        self._require_context()
        self.drain()
        self.vao = self.gen(self.glGenVertexArrays)
        self.glBindVertexArray(self.vao)
        self._create_program()
        self.glViewport(0, 0, SIZE, SIZE)

    def new_window(self) -> tuple[int, int]:
        """Create a window and return its handle and device context."""
        # WS_OVERLAPPEDWINDOW | WS_VISIBLE
        window = self.user32.CreateWindowExW(0, "STATIC", "rtz-gl-host", 0x10CF0000, 0, 0, 200, 200, None, None, None, None)
        dc = self.user32.GetDC(window)
        # PIXELFORMATDESCRIPTOR: version 1, window | OpenGL | double buffer,
        # 32-bit color, 24-bit depth, 8-bit stencil.
        pfd = (BYTE * 40)()
        pfd[0], pfd[2], pfd[4], pfd[9], pfd[23], pfd[24] = 40, 1, 0x25, 32, 24, 8
        chosen = self.gdi32.ChoosePixelFormat(dc, pfd)
        if not chosen or not self.gdi32.SetPixelFormat(dc, chosen, pfd):
            raise RuntimeError("no usable pixel format")
        return window, dc

    def show(self, target: tuple[int, int], ctx: int | None = None) -> None:
        """Draw to and present another window from now on."""
        self.errors += [f"leaving a window: {code:#x}" for code in self.drain()]
        self.window, self.dc = target
        self.ctx = ctx or self.ctx
        if not self.wglMakeCurrent(self.dc, self.ctx):
            raise RuntimeError("the driver refused another window")

    def _modern(self, name: str):
        ret, *args = MODERN[name]
        address = self.wglGetProcAddress(name.encode())
        if not address or address in (1, 2, 3, 2**64 - 1):
            return None
        return c.WINFUNCTYPE(ret, *args)(address)

    def _create_requested_context(self) -> None:
        legacy, self.ctx = self.ctx, self._new_context(None)
        if not self.wglMakeCurrent(self.dc, self.ctx):
            raise RuntimeError("the driver refused to use the requested context")
        self.wglDeleteContext(legacy)

    def second_context(self) -> int:
        """A context that shares objects with the first and can `paint`. The
        first context is current again afterwards."""
        here, first = (self.window, self.dc), self.ctx
        second = self._new_context(first)
        self.show(here, second)
        self.glBindVertexArray(self.gen(self.glGenVertexArrays))
        self.glUseProgram(self.program)
        self.glViewport(0, 0, SIZE, SIZE)
        self.show(here, first)
        return second

    def _new_context(self, share: int | None) -> int:
        create = self._modern("wglCreateContextAttribsARB")
        if create is None:
            raise RuntimeError("wglCreateContextAttribsARB is missing: this is not a modern GL driver")
        major, minor = self.case.version
        attribs = [0x2091, major, 0x2092, minor, 0x2094, self.case.flags]
        if self.case.profile:
            attribs += [0x9126, self.case.profile]
        ctx = create(self.dc, share, (INT * (len(attribs) + 1))(*attribs, 0))
        if not ctx:
            raise RuntimeError(f"the driver refused a {major}.{minor} context")
        self.contexts.append(ctx)
        return ctx

    def _require_context(self) -> None:
        if self.version < self.case.version:
            raise RuntimeError(f"got OpenGL {self.version_text}, need {self.case.version}")
        # A real driver answers a 3.x request with its newest version, which
        # would silently skip the old code path that the case is for.
        if self.case.mesa_env and self.version != self.case.version:
            raise Unavailable(f"needs exactly OpenGL {self.case.version}, got {self.version_text}")
        self.profile = self.ints(0x9126)[0] if self.version >= (3, 2) else CORE
        if self.case.profile and self.profile != self.case.profile:
            raise RuntimeError(f"wrong profile: {self.profile}")
        if self.case.without_extension:
            count = self.ints(0x821D)[0]  # GL_NUM_EXTENSIONS
            names = {self.glGetStringi(0x1F03, index).decode() for index in range(count)}
            if not names:
                raise RuntimeError("the driver lists no extensions")
            if self.case.without_extension in names:
                raise Unavailable(f"the driver still exposes {self.case.without_extension}")

    def _create_program(self) -> None:
        glsl = "#version 330 core\n" if self.version >= (3, 3) else "#version 140\n"
        # One triangle covering the lower left half of the viewport.
        vertex = glsl + (
            "void main() { vec2 p = vec2(gl_VertexID == 1 ? 1.0 : -1.0, gl_VertexID == 2 ? 1.0 : -1.0);"
            " gl_Position = vec4(p, 0.0, 1.0); }"
        )
        fragment = glsl + "uniform vec4 color; out vec4 result; void main() { result = color; }"
        self.program = self.glCreateProgram()
        for kind, source in ((0x8B31, vertex), (0x8B30, fragment)):
            shader = self.glCreateShader(kind)
            self.glShaderSource(shader, 1, (c.c_char_p * 1)(source.encode()), None)
            self.glCompileShader(shader)
            self.glAttachShader(self.program, shader)
        self.glLinkProgram(self.program)
        linked = INT()
        self.glGetProgramiv(self.program, 0x8B82, c.byref(linked))
        if not linked.value:
            raise RuntimeError("the host's own shader did not link")
        self.color_location = self.glGetUniformLocation(self.program, b"color")
        self.glUseProgram(self.program)

    # -- small helpers -------------------------------------------------------

    def gen(self, generate) -> int:
        name = UINT()
        generate(1, c.byref(name))
        return name.value

    def ints(self, enum: int, count: int = 1) -> list[int]:
        values = (INT * 16)()
        self.glGetIntegerv(enum, values)
        return list(values[:count])

    def drain(self) -> list[int]:
        codes = []
        while len(codes) < 16 and (code := self.glGetError()):
            codes.append(code)
        return codes

    def checkpoint(self, where: str) -> None:
        """Record the GL errors and state that the application would see here."""
        self.errors += [f"{where}: {code:#x}" for code in self.drain()]
        state: dict = {name: self.ints(enum, count) for name, (enum, count) in STATE_INTS.items()}
        state.update({name: self.glIsEnabled(enum) for name, enum in STATE_ENABLES.items()})
        if self.profile == COMPAT:
            for name, enum in STATE_COMPAT_FLOATS.items():
                value = FLOAT()
                self.glGetFloatv(enum, c.byref(value))
                state[name] = value.value
        self.drain()  # Queries that this context does not support.
        self.state[where] = state

    def texture(self) -> int:
        name = self.gen(self.glGenTextures)
        self.glBindTexture(TEX_2D, name)
        self.glTexImage2D(TEX_2D, 0, RGBA8, SIZE, SIZE, 0, RGBA, UBYTE, None)
        self.glTexParameteri(TEX_2D, 0x2801, NEAREST)
        self.glBindTexture(TEX_2D, 0)
        return name

    def fbo(self, texture: int | None = None) -> int:
        name = self.gen(self.glGenFramebuffers)
        self.glBindFramebuffer(FB, name)
        if texture is not None:
            self.glFramebufferTexture2D(FB, COLOR0, TEX_2D, texture, 0)
            self.require_complete()
        return name

    def msaa_fbo(self) -> int:
        buffer = self.gen(self.glGenRenderbuffers)
        self.glBindRenderbuffer(0x8D41, buffer)
        self.glRenderbufferStorageMultisample(0x8D41, 4, RGBA8, SIZE, SIZE)
        name = self.fbo()
        self.glFramebufferRenderbuffer(FB, COLOR0, 0x8D41, buffer)
        self.require_complete()
        return name

    def require_complete(self) -> None:
        if self.glCheckFramebufferStatus(FB) != 0x8CD5:
            raise RuntimeError("the host's own framebuffer is incomplete")

    def bind(self, fbo: int) -> None:
        self.glBindFramebuffer(FB, fbo)

    def touch_window(self, then_bind: int) -> None:
        """Mesa's WGL driver refuses to swap a window that was never drawn to
        while framebuffer 0 was bound, even without the proxy."""
        self.bind(0)
        self.glClear(COLOR_BIT)
        self.bind(then_bind)

    def paint(self, level: int) -> None:
        """Clear, then draw a triangle. `level` (1..255) is the largest channel."""
        value = level / 255
        self.glClearColor(value, value / 2, 0, 1)
        self.glClear(COLOR_BIT)
        self.glUniform4f(self.color_location, 0, value / 2, value, 1)
        self.glDrawArrays(4, 0, 3)

    def blit(self, source: int, target: int) -> None:
        self.glBindFramebuffer(READ_FB, source)
        self.glBindFramebuffer(DRAW_FB, target)
        self.glBlitFramebuffer(0, 0, SIZE, SIZE, 0, 0, SIZE, SIZE, COLOR_BIT, NEAREST)

    def read(self, name: str, fbo: int, level: int) -> None:
        """Store a hash of the image and check it against what was painted."""
        previous = self.ints(0x8CAA)[0]
        self.glBindFramebuffer(READ_FB, fbo)
        # The sentinel shows a readback that wrote nothing, as happens for a
        # window that the desktop does not compose (#27).
        data = (BYTE * (SIZE * SIZE * 4)).from_buffer_copy(b"\x7b" * (SIZE * SIZE * 4))
        self.glReadPixels(0, 0, SIZE, SIZE, RGBA, UBYTE, data)
        self.glBindFramebuffer(READ_FB, previous)
        raw = bytes(data)
        if fbo == 0 and raw == b"\x7b" * len(raw):
            self.window_readable = False
            return
        self.pixels[name] = hashlib.sha256(raw).hexdigest()[:16]
        half = level / 2
        corners = {"drawn": (raw[0:3], (0, half, level)), "cleared": (raw[-4:-1], (level, half, 0))}
        for corner, (actual, expected) in corners.items():
            if any(abs(a - e) > 1.01 for a, e in zip(actual, expected)):
                self.expectation_errors.append(f"{name}/{corner}: got {list(actual)}, painted {list(expected)}")

    def swap(self, where: str) -> None:
        self.checkpoint(f"before {where}")
        self.present(where)
        self.checkpoint(f"after {where}")

    def present(self, where: str) -> None:
        if not self.wglSwapBuffers(self.dc):
            raise RuntimeError(f"{where} failed, Windows error {c.GetLastError()}")

    def fail_to_present(self) -> None:
        if self.wglSwapBuffers(None):
            raise RuntimeError("a present without a window succeeded")

    def close(self) -> None:
        self.wglMakeCurrent(None, None)
        for ctx in self.contexts:
            self.wglDeleteContext(ctx)


# Each scene is a generator with three parts: set-up, the traced frame 2, then
# what runs after its swap. The two `yield`s are the swaps.


def scene_window(h: Host):
    yield
    h.paint(200)
    h.present_max = 200
    h.read("window", 0, 200)
    yield


def scene_fbo(h: Host):
    fbo = h.fbo(h.texture())
    yield
    h.paint(120)
    h.checkpoint("scene drawn")
    h.bind(0)
    h.paint(200)
    h.present_max = 200
    yield
    h.read("scene", fbo, 120)


def scene_blit(h: Host):
    fbo = h.fbo(h.texture())
    yield
    h.paint(180)
    h.blit(fbo, 0)
    h.present_max = 180
    h.checkpoint("blitted")
    yield
    h.read("scene", fbo, 180)


def scene_msaa(h: Host):
    resolved = h.fbo(h.texture())
    scene = h.msaa_fbo()
    yield
    h.paint(120)
    h.blit(scene, resolved)
    h.checkpoint("resolved")
    h.bind(0)
    h.paint(200)
    h.present_max = 200
    yield
    h.read("resolved", resolved, 120)


def paint_targets(h: Host, targets: list[int]) -> None:
    for index, fbo in enumerate(targets):
        h.bind(fbo)
        h.paint(40 + index)


def scene_many(h: Host):
    targets = [h.fbo(h.texture()) for _ in range(20)]
    h.bind(0)
    yield
    paint_targets(h, targets)
    h.bind(0)
    h.paint(200)
    h.present_max = 200
    yield
    for index in (0, 14, 19):
        h.read(f"target {index}", targets[index], 40 + index)


def scene_many_leave(h: Host):
    targets = [h.fbo(h.texture()) for _ in range(20)]
    h.bind(0)
    yield
    paint_targets(h, targets)
    h.bind(0)
    h.paint(200)
    h.present_max = 200
    h.bind(targets[0])
    yield
    h.read("target 0", targets[0], 40)


def scene_many_deleted(h: Host):
    targets = [h.fbo(h.texture()) for _ in range(20)]
    extra = h.fbo(h.texture())
    h.bind(0)
    yield
    paint_targets(h, targets)
    # Deleting the bound framebuffer binds 0 without a glBindFramebuffer call.
    h.bind(extra)
    h.glDeleteFramebuffers(1, c.byref(UINT(extra)))
    h.checkpoint("deleted")
    h.paint(200)
    h.present_max = 200
    h.bind(targets[0])
    yield


def write_window_again(h: Host, write):
    """The window is sampled when `scene` is bound, then `write` changes it."""
    scene = h.fbo(h.texture())
    h.bind(0)
    yield
    h.paint(80)
    h.bind(scene)
    h.bind(0)
    write()
    h.present_max = 200
    h.bind(scene)
    yield


def scene_redrawn_leave(h: Host):
    def draw() -> None:
        h.glUniform4f(h.color_location, 0, 0, 200 / 255, 1)
        h.glDrawArrays(4, 0, 3)

    yield from write_window_again(h, draw)


def scene_cleared_leave(h: Host):
    def clear() -> None:
        h.glClearColor(200 / 255, 0, 0, 1)
        h.glClear(COLOR_BIT)

    yield from write_window_again(h, clear)


def scene_clear_buffer_leave(h: Host):
    yield from write_window_again(h, lambda: h.glClearBufferfv(0x1800, 0, (FLOAT * 4)(200 / 255, 0, 0, 1)))


def scene_cleared_deleted(h: Host):
    extra = h.fbo(h.texture())
    h.bind(0)

    def clear() -> None:
        # Deleting the bound framebuffer binds 0 without a glBindFramebuffer call.
        h.bind(extra)
        h.glDeleteFramebuffers(1, c.byref(UINT(extra)))
        h.glClearColor(200 / 255, 0, 0, 1)
        h.glClear(COLOR_BIT)

    yield from write_window_again(h, clear)


def scene_reused_name(h: Host):
    extra = h.fbo(h.texture())
    texture = h.texture()
    h.bind(0)
    yield
    h.paint(80)
    h.bind(extra)
    h.glDeleteFramebuffers(1, c.byref(UINT(extra)))
    # Without a clear, which would show the tracer the real binding.
    h.glUniform4f(h.color_location, 0, 0, 200 / 255, 1)
    h.glDrawArrays(4, 0, 3)
    h.present_max = 200
    # Drivers usually give the deleted name to the next framebuffer.
    h.fbo(texture)
    yield


def scene_clear_loop(h: Host):
    """Clearing the window before each target must not use up the samples."""
    targets = [h.fbo(h.texture()) for _ in range(14)]
    h.bind(0)
    yield
    for index, fbo in enumerate(targets):
        h.bind(0)
        h.glClear(COLOR_BIT)
        h.bind(fbo)
        h.paint(40 + index)
    h.bind(0)
    h.paint(200)
    h.present_max = 200
    yield


def scene_named_blit(h: Host):
    fbo = h.fbo(h.texture())
    yield
    h.touch_window(fbo)
    for index in range(15):
        h.paint(60 + index)
    h.paint(180)
    h.glBlitNamedFramebuffer(fbo, 0, 0, 0, SIZE, SIZE, 0, 0, SIZE, SIZE, COLOR_BIT, NEAREST)
    h.present_max = 180
    h.checkpoint("named blit")
    yield
    h.read("scene", fbo, 180)


def scene_delete_bound(h: Host):
    fbo = h.fbo(h.texture())
    h.bind(fbo)
    yield
    h.paint(120)
    h.glDeleteFramebuffers(1, c.byref(UINT(fbo)))
    h.checkpoint("deleted")
    h.paint(200)
    h.present_max = 200
    yield


def scene_split(h: Host):
    source = h.fbo(h.texture())
    h.paint(90)
    h.bind(0)
    yield
    h.paint(200)
    h.present_max = 200
    h.glBindFramebuffer(READ_FB, source)
    yield
    h.read("source", source, 90)


def display_list(h: Host, fbo: int):
    h.bind(fbo)
    yield
    h.paint(120)
    h.glNewList(1, 0x1300)  # GL_COMPILE
    h.glClear(COLOR_BIT)
    h.glEndList()
    h.checkpoint("list compiled")
    h.bind(0)
    h.paint(200)
    h.present_max = 200
    yield
    # Proxy calls recorded into the list by mistake would replay here.
    for index in range(2):
        h.glClearColor(1, 0, 0, 1)
        h.glCallList(1)
        h.checkpoint(f"replay {index}")
        h.swap(f"replay swap {index}")


def scene_display_list(h: Host):
    yield from display_list(h, h.fbo(h.texture()))


def scene_display_list_msaa(h: Host):
    yield from display_list(h, h.msaa_fbo())


def scene_conditional(h: Host):
    fbo = h.fbo(h.texture())
    h.paint(120)
    # An empty occlusion query: the conditional draw must be discarded.
    query = h.gen(h.glGenQueries)
    h.glBeginQuery(0x8914, query)
    h.glEndQuery(0x8914)
    yield
    h.glBeginConditionalRender(query, 0x8E13)
    h.paint(250)
    h.bind(0)
    h.bind(fbo)
    h.checkpoint("conditional")
    h.glEndConditionalRender()
    h.bind(0)
    h.paint(200)
    h.present_max = 200
    yield
    h.read("scene", fbo, 120)


def scene_hostile(h: Host):
    fbo = h.fbo(h.texture())
    yield
    h.paint(120)
    buffer = h.gen(h.glGenBuffers)
    h.glBindBuffer(0x88EB, buffer)  # GL_PIXEL_PACK_BUFFER
    h.glBufferData(0x88EB, SIZE * SIZE * 16, None, 0x88E1)
    for enum, value in ((0x0D05, 8), (0x0D02, 100), (0x0D04, 3), (0x0D03, 2), (0x0D00, 1)):
        h.glPixelStorei(enum, value)
    h.glPixelStorei(0x0CF5, 2)
    h.glClampColor(0x891C, 1)
    h.glPixelTransferf(0x0D14, 0.25)  # GL_RED_SCALE
    h.glScissor(0, 0, 9, 7)
    h.glEnable(0x0C11)
    h.checkpoint("hostile")
    h.bind(0)
    h.glDisable(0x0C11)
    h.paint(200)
    h.glEnable(0x0C11)
    h.present_max = 200
    yield
    h.glBindBuffer(0x88EB, 0)
    for enum, value in ((0x0D05, 4), (0x0D02, 0), (0x0D04, 0), (0x0D03, 0), (0x0D00, 0)):
        h.glPixelStorei(enum, value)
    h.glPixelTransferf(0x0D14, 1)
    h.read("scene", fbo, 120)


def scene_labels(h: Host):
    texture = h.texture()
    h.fbo(texture)
    yield
    h.glPushDebugGroup(0x824A, 1, -1, f"{CANARY}Group".encode())
    h.glObjectLabel(0x1702, texture, -1, f"{CANARY}Texture".encode())
    h.paint(120)
    h.glPopDebugGroup()
    h.bind(0)
    h.paint(200)
    h.present_max = 200
    yield


def scene_overlay_swap(h: Host):
    yield
    h.paint(200)
    h.present_max = 200
    # WGL_SWAP_OVERLAY1 is not a present: it must not end the captured frame.
    # Drivers without overlay planes may refuse it, so the result is not used.
    h.glDisable(0x0BD0)
    h.wglSwapLayerBuffers(h.dc, 0x0002)
    h.checkpoint("overlay swap")
    h.paint(210)
    h.present_max = 210
    yield


# MAX_FOREIGN_PRESENTS in src/tracer/mod.rs. In trace mode, a capture starts on
# the first window after swap 1, so these scenes begin with one in progress.
FOREIGN_PRESENTS = 300


def present_filler(h: Host) -> None:
    # Unlike the traced image, so that a switch one present too early or too
    # late fails the `final_image` or `trace_file` check.
    h.paint(60)
    h.present("filler present")


def scene_replaced_window(h: Host):
    """The same context moves to a new window. Nothing deletes a context."""
    yield
    h.show(h.new_window())
    for index in range(FOREIGN_PRESENTS):
        if index == 100:
            h.fail_to_present()  # Must not count.
        present_filler(h)
    h.paint(200)
    h.present_max = 200
    h.read("window", 0, 200)
    yield


def scene_replaced_context(h: Host):
    """Two other windows, one with its own context, present in turn."""
    yield
    first = h.ctx
    targets = [(h.new_window(), first), (h.new_window(), h.second_context())]
    for index in range(FOREIGN_PRESENTS):
        h.show(*targets[index % 2])
        present_filler(h)
    h.paint(200)
    h.present_max = 200
    h.read("window", 0, 200)
    yield


def scene_kept_window(h: Host):
    """One present short of a switch, then the first window presents again."""
    yield
    first, other = (h.window, h.dc), h.new_window()
    h.show(other)
    h.fail_to_present()
    for _ in range(FOREIGN_PRESENTS - 1):
        present_filler(h)
    h.show(first)
    h.paint(200)
    h.present_max = 200
    h.read("window", 0, 200)
    yield
    # The trace is complete: losing its window now must not repeat it. The
    # tracer may move to the other window (ADR 0005).
    h.show(other)
    for _ in range(FOREIGN_PRESENTS + 5):
        present_filler(h)


# Lower left, lower right, upper left, upper right, center: all different.
DEPTHS = {(0, 0): 0.1, (SIZE - 1, 0): 0.2, (0, SIZE - 1): 0.3, (SIZE - 1, SIZE - 1): 0.4, (SIZE // 2, SIZE // 2): 0.9}


def scene_depth(h: Host):
    buffer = h.gen(h.glGenRenderbuffers)
    h.glBindRenderbuffer(0x8D41, buffer)
    h.glRenderbufferStorage(0x8D41, 0x81A6, SIZE, SIZE)  # GL_DEPTH_COMPONENT24
    fbo = h.fbo()
    h.glFramebufferRenderbuffer(FB, 0x8D00, 0x8D41, buffer)
    h.glDrawBuffer(0)
    h.glReadBuffer(0)
    h.require_complete()
    yield
    h.touch_window(fbo)
    h.glEnable(0x0C11)
    for (x, y), depth in DEPTHS.items():
        h.glScissor(x, y, 1, 1)
        h.glClearDepth(depth)
        h.glClear(0x0100)
    h.glDisable(0x0C11)
    h.glDrawArrays(4, 0, 0)  # Marks the target as drawn without changing it.
    yield
    for (x, y), depth in DEPTHS.items():
        value = FLOAT(-1)
        h.glReadPixels(x, y, 1, 1, 0x1902, 0x1406, c.byref(value))
        if abs(value.value - depth) > 1e-4:
            h.expectation_errors.append(f"depth at {x},{y}: got {value.value}, wrote {depth}")


def scene_array(h: Host):
    texture = h.gen(h.glGenTextures)
    h.glBindTexture(TEX_ARRAY, texture)
    h.glTexImage3D(TEX_ARRAY, 0, RGBA8, SIZE, SIZE, 3, 0, RGBA, UBYTE, None)
    h.glBindTexture(TEX_ARRAY, 0)
    fbo = h.fbo()
    h.glFramebufferTextureLayer(FB, COLOR0, texture, 0, 1)
    h.require_complete()
    yield
    h.paint(120)
    h.bind(0)
    h.paint(200)
    h.present_max = 200
    yield
    h.read("scene", fbo, 120)


def scene_cube(h: Host):
    texture = h.gen(h.glGenTextures)
    h.glBindTexture(TEX_CUBE, texture)
    for face in range(6):
        h.glTexImage2D(CUBE_POS_X + face, 0, RGBA8, SIZE, SIZE, 0, RGBA, UBYTE, None)
    h.glBindTexture(TEX_CUBE, 0)
    fbo = h.fbo()
    h.glFramebufferTexture2D(FB, COLOR0, CUBE_POS_X, texture, 0)
    h.require_complete()
    yield
    h.paint(120)
    h.bind(0)
    h.paint(200)
    h.present_max = 200
    yield
    h.read("scene", fbo, 120)


def damage(h: Host, kind: str) -> None:
    """Self-test only: do what a broken proxy would do during the traced swap."""
    if kind == "error":
        h.glEnable(0xFFFF)
    elif kind == "state":
        h.glPixelStorei(0x0D05, 1)
    elif kind == "pixels":
        h.glClearColor(0, 1, 0, 1)
        h.glClear(COLOR_BIT)
    elif kind == "crash":
        c.string_at(8)
    elif kind == "hang":
        time.sleep(3600)


LATE_EXIT_CODE = 17
# Self-test only: the proxy really never writes what the mode expects.
LOSSY_CONFIGS = {
    "lost_log": 'enabled = true\nlog_level = "off"\n',
    "lost_trace": "enabled = true\n",
}


def child_main(argv: list[str]) -> int:
    dll, case_name, mode, fault = argv
    case = next(case for case in CASES if case.name == case_name)
    result: dict = {}
    try:
        host = Host(dll, case)
        result.update(version=host.version_text, renderer=host.renderer)
        frames = globals()[f"scene_{case.scene}"](host)
        next(frames)
        host.swap("swap 1")
        next(frames)
        if fault == "pixels":
            damage(host, fault)
        host.checkpoint("before swap 2")
        result["window"] = host.window
        host.present("swap 2")
        if fault not in ("none", "pixels", "late_exit", "lost_log", "lost_trace"):
            damage(host, fault)
        host.checkpoint("after swap 2")
        next(frames, None)
        host.checkpoint("end")
        result["last_window"] = host.window
        host.close()
        result.update(
            errors=host.errors,
            state=host.state,
            pixels=host.pixels,
            expectation_errors=host.expectation_errors,
            window_readable=host.window_readable,
            present_max=host.present_max,
        )
        # The working directory is the case directory, beside the proxy.
        problems = [wait_for_text(name, expected) for name, expected in EXPECTED_OUTPUT.get(mode, [])]
        result["missing_output"] = [problem for problem in problems if problem]
        time.sleep(SETTLE_SECONDS)  # Unwanted output must have time to appear.
    except Unavailable as reason:
        result["unavailable"] = str(reason)
    except Exception as error:  # noqa: BLE001 - reported by the parent
        result["exception"] = f"{type(error).__name__}: {error}"
    print(RESULT_PREFIX + json.dumps(result), flush=True)
    if fault == "late_exit":  # Self-test only: die after a valid result.
        os._exit(LATE_EXIT_CODE)
    return 0


# --------------------------------------------------------------------------
# Parent process: run the children and judge them against stock
# --------------------------------------------------------------------------


@dataclass
class Options:
    proxy_dll: pathlib.Path
    system_dll: str
    child_python: list[str]
    child_timeout: float
    work_dir: pathlib.Path


def child_path(path: pathlib.Path) -> str:
    # Wine maps Z: to the Unix root.
    return str(path) if os.name == "nt" else "Z:" + str(path)


def run_child(options: Options, case: Case, mode: str, fault: str = "none") -> dict:
    case_dir = pathlib.Path(tempfile.mkdtemp(prefix=f"{case.name}-{mode}-", dir=options.work_dir))
    dll = options.system_dll
    if MODES[mode] is not None:
        shutil.copy2(options.proxy_dll, case_dir / "opengl32.dll")
        config = LOSSY_CONFIGS.get(fault, MODES[mode] + (case.trace_config if mode == "trace" else ""))
        (case_dir / "config.toml").write_text(config, encoding="ascii")
        dll = child_path(case_dir / "opengl32.dll")
    script = child_path(pathlib.Path(__file__).resolve())
    try:
        process = subprocess.run(
            [*options.child_python, "-B", script, "--child", dll, case.name, mode, fault],
            cwd=case_dir,
            env={**os.environ, **case.mesa_env},
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            errors="replace",
            timeout=options.child_timeout,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return {"exception": f"no result after {options.child_timeout:g} s"}
    # A process can print its result and still die while the DLL unloads.
    if process.returncode != 0:
        return {"exception": f"exited with code {process.returncode}: {process.stderr.strip()[-300:]}"}
    lines = [x[len(RESULT_PREFIX) :] for x in process.stdout.splitlines() if x.startswith(RESULT_PREFIX)]
    try:
        (line,) = lines
        result = json.loads(line)
    except ValueError:
        return {"exception": f"expected one valid result, got {len(lines)}: {process.stderr.strip()[-300:]}"}
    traces = sorted(case_dir.glob("rtzwift-frame-trace-*.txt"))
    result["traces"] = [path.read_text(encoding="utf-8", errors="replace") for path in traces]
    log = case_dir / "rtzwift.log"
    result["log"] = log.read_text(encoding="utf-8", errors="replace") if log.exists() else None
    return result


def first_difference(actual: dict, reference: dict) -> str | None:
    for where, values in reference.items():
        got = actual.get(where)
        if got is None:
            return f"{where}: checkpoint missing"
        for name, value in values.items():
            if got.get(name) != value:
                return f"{where}: {name} is {got.get(name)}, stock has {value}"
    return None


def final_image_problem(trace: str, present_max: float) -> str | None:
    """The last write to the window must be followed by a sample of the window."""
    writes = re.findall(r"^seq=(\d+) count=(\d+) (?:DrawArrays|Clear|Blit)", trace, re.M)
    last_write = max((int(seq) for seq, _ in writes), default=0)
    samples = re.findall(r"^seq=(\d+) reason=\w+ fbo=0 .*?color_stats=(?:Some\(ColorStats \{(.*?)\}|None)", trace, re.M)
    if not samples or int(samples[-1][0]) < last_write:
        return "the presented image was not sampled"
    maximum = re.search(r"\bmax: ([\d.]+)", samples[-1][1])
    if maximum is None:
        return "the presented image has no color statistics"
    if abs(float(maximum[1]) - present_max / 255) > 0.01:
        return f"the sampled image has a maximum of {maximum[1]}, painted {present_max / 255:.3f}"
    return None


def depth_problem(trace: str) -> str | None:
    # The window has depth too: only look at the application's framebuffer.
    sample = r"^seq=\d+ reason=\w+ fbo=[1-9]\d* .*?"
    stats = re.search(sample + r"depth_stats=Some\(DepthStats \{.*?center: ([\d.]+), corners: \[([\d., ]+)\]", trace, re.M)
    if stats is None:
        return "the trace has no depth samples"
    *corners, center = DEPTHS.values()
    actual_corners = [float(x) for x in stats[2].split(",")]
    if len(actual_corners) != 4 or any(abs(a - e) > 1e-3 for a, e in zip(actual_corners, corners)):
        return f"corners are {actual_corners}, wrote {corners}"
    if abs(float(stats[1]) - center) > 1e-3:
        return f"center is {float(stats[1]):.4g}, wrote {center}"
    return None


def judge(case: Case, mode: str, result: dict, stock: dict, expected_sha: str | None) -> dict[str, str]:
    """Return failed checks as {check: detail}."""
    if "exception" in result:
        return {"survives": result["exception"]}
    failed: dict[str, str] = {}
    if result["errors"] != stock["errors"]:
        failed["gl_errors"] = f"{result['errors'][:4]}, stock has {stock['errors'][:4]}"
    if difference := first_difference(result["state"], stock["state"]):
        failed["gl_state"] = difference
    if result["pixels"] != stock["pixels"]:
        changed = [name for name in stock["pixels"] if result["pixels"].get(name) != stock["pixels"][name]]
        failed["pixels"] = f"different from stock: {changed}"
    if result["missing_output"]:
        failed["output"] = "; ".join(result["missing_output"])
    text = (result["log"] or "") + "".join(result["traces"])
    if CANARY in text:
        failed["privacy"] = "a debug label from the application was recorded"
    if mode == "disabled" and (result["log"] is not None or result["traces"]):
        failed["disabled_is_silent"] = "the disabled proxy wrote a file"
    if mode != "disabled" and expected_sha and f"({expected_sha})" not in (result["log"] or ""):
        failed["build_revision"] = f"rtzwift.log does not name build {expected_sha}"
    if mode == "idle" and result["traces"]:
        failed["trace_file"] = "a trace was written without being requested"
    if mode == "trace":
        switches = [line for line in (result["log"] or "").splitlines() if "frame tracer switched to scope" in line]
        window = f"hwnd={result['window']:#x} "
        last_window = f"hwnd={result['last_window']:#x} "
        abandoned = [line for line in switches if "capture in progress was abandoned" in line]
        late = [line for line in switches if line not in abandoned]
        if len(abandoned) != case.window_switches:
            failed["window_switches"] = f"{len(abandoned)} abandoned a capture, expected {case.window_switches}"
        elif len(late) not in case.late_switches:
            expected = " or ".join(map(str, case.late_switches))
            failed["window_switches"] = f"{len(late)} without an abandoned capture, expected {expected}"
        elif any(window not in line for line in abandoned) or any(last_window not in line for line in late):
            failed["window_switches"] = "the log names another window"
        if len(result["traces"]) != 1:
            failed["trace_file"] = f"expected one trace, found {len(result['traces'])}"
        elif "truncated=false" not in result["traces"][0]:
            failed["trace_file"] = "the trace is truncated"
        elif not re.search(rf"^frame=2 .*\b{window}", result["traces"][0], re.M):
            failed["trace_file"] = "the trace is not frame 2 of the window that presented it"
        elif f" missed_samples={case.missed_timings} " not in result["traces"][0]:
            failed["gpu_timing"] = f"expected {case.missed_timings} missed timing(s)"
        elif case.presents and (problem := final_image_problem(result["traces"][0], result["present_max"])):
            failed["final_image"] = problem
        elif case.window_samples is not None and case.window_samples != (
            count := len(re.findall(r"^seq=\d+ reason=\w+ fbo=0 ", result["traces"][0], re.M))
        ):
            failed["window_samples"] = f"{count} samples of the window, expected {case.window_samples}"
        elif case.scene == "depth" and (problem := depth_problem(result["traces"][0])):
            failed["depth_samples"] = problem
    return failed


def judge_stock(stock: dict) -> str | None:
    """A reference that is itself wrong must never make a case pass."""
    if "exception" in stock:
        return stock["exception"]
    if stock["errors"]:
        return f"the host itself caused GL errors: {stock['errors'][:4]}"
    if stock["expectation_errors"]:
        return f"stock did not show what was painted: {stock['expectation_errors'][:2]}"
    return None


def judge_case(case: Case, results: dict[str, dict], expected_sha: str | None) -> dict:
    """`status` says what was found, `not_checked` what could not be looked at."""
    stock = results["stock"]
    report: dict = {"case": case.name, "status": "passed", "failures": [], "known_failures": [], "not_checked": []}
    if "unavailable" in stock:
        return {**report, "status": "unavailable", "not_checked": [f"all: {stock['unavailable']}"]}
    report.update(version=stock.get("version"), renderer=stock.get("renderer"))
    if problem := judge_stock(stock):
        return {**report, "status": "failed", "failures": [{"mode": "stock", "check": "reference", "detail": problem}]}
    known = case.known_failure
    for mode in list(MODES)[1:]:
        result = results[mode]
        if not (stock["window_readable"] and result.get("window_readable", True)):
            report["not_checked"].append(f"{mode}: window pixels could not be read")
        for check, detail in judge(case, mode, result, stock, expected_sha).items():
            entry = {"mode": mode, "check": check, "detail": detail}
            if known and mode == "trace" and check == known.check and known.symptom in detail:
                report["known_failures"].append({**entry, "issue": known.issue})
            else:
                report["failures"].append(entry)
    if known and not report["known_failures"] and not any(f["check"] == known.check for f in report["failures"]):
        detail = f"passes now: remove its known_failure marker ({known.issue})"
        report["failures"].append({"mode": "trace", "check": known.check, "detail": detail})
    if report["failures"]:
        report["status"] = "failed"
    elif report["known_failures"]:
        report["status"] = "known_failure"
    elif report["not_checked"]:
        report["status"] = "partial"
    return report


def run_suite(options: Options, cases: list[Case], jobs: int, expected_sha: str | None) -> list[dict]:
    reports = []
    with concurrent.futures.ThreadPoolExecutor(jobs) as pool:
        futures = {
            case.name: {mode: pool.submit(run_child, options, case, mode) for mode in MODES} for case in cases
        }
        for case in cases:
            results = {mode: future.result() for mode, future in futures[case.name].items()}
            report = judge_case(case, results, expected_sha)
            reports.append(report)
            print(f"{report['status'].upper():14}{case.name}", flush=True)
            for failure in report["failures"]:
                print(f"    {failure['mode']}/{failure['check']}: {failure['detail']}")
            for known in report["known_failures"]:
                print(f"    known failure ({known['issue']}): {known['detail']}")
            for gap in report["not_checked"]:
                print(f"    not checked: {gap}")
    return reports


# What each kind of damage must trigger, then a clean run that must recover.
SELF_TEST = {
    "error": "gl_errors",
    "state": "gl_state",
    "pixels": "pixels",
    "crash": "survives",
    "hang": "survives",
    "late_exit": "survives",
    "lost_log": "output",
    "lost_trace": "output",
    "none": None,
}


def self_test(options: Options, jobs: int) -> int:
    """Damage a healthy run in each way that a broken proxy could, and check the verdict."""
    case = next(case for case in CASES if case.name == "window")
    quick = Options(**{**vars(options), "child_timeout": min(options.child_timeout, 15)})
    problems = 0
    with concurrent.futures.ThreadPoolExecutor(jobs) as pool:
        stock_future = pool.submit(run_child, options, case, "stock")
        # "window" reads its pixels before the damage, so the pixel fault uses a
        # case that still has its target bound and reads it after the swap.
        pixel_case = next(case for case in CASES if case.name == "fifteen-draws-then-named-blit")
        pixel_stock_future = pool.submit(run_child, options, pixel_case, "stock")
        futures = {}
        modes = {fault: "trace" if fault == "lost_trace" else "idle" for fault in SELF_TEST}
        for fault in SELF_TEST:
            target = pixel_case if fault == "pixels" else case
            chosen = quick if fault == "hang" else options
            futures[fault] = pool.submit(run_child, chosen, target, modes[fault], fault)
        for fault, check in SELF_TEST.items():
            target, reference = (pixel_case, pixel_stock_future) if fault == "pixels" else (case, stock_future)
            stock = reference.result()
            if problem := judge_stock(stock):
                print(f"FAILED        self-test reference: {problem}")
                return 1
            failed = judge(target, modes[fault], futures[fault].result(), stock, None)
            caught = check in failed if check else not failed
            problems += not caught
            print(f"{'PASSED' if caught else 'FAILED':14}self-test {fault}: {failed or 'no failure reported'}")
        # The reference run must be held to the same rule.
        late_stock = judge_stock(run_child(options, case, "stock", "late_exit"))
        problems += late_stock is None
        print(f"{'FAILED' if late_stock is None else 'PASSED':14}self-test late_exit in stock: {late_stock}")
    problems += not judge_self_test()
    problems += not switch_self_test()
    return 1 if problems else 0


def judge_self_test() -> bool:
    """A known failure must hide neither missing coverage nor another symptom."""
    known = KnownFailure("final_image", "was not sampled", "self-test")
    case = Case("self-test", "window", known_failure=known)
    child = {"errors": [], "expectation_errors": [], "pixels": {}, "state": {}, "log": None, "traces": []}
    child.update(missing_output=[], window_readable=False, present_max=200, window=1, last_window=1)
    stats = "seq=1 reason=BeforePresent fbo=0 color_stats=Some(ColorStats { max: 0.0 })"

    def report(trace: str) -> dict:
        results = {mode: dict(child) for mode in MODES}
        results["trace"]["traces"] = [f"frame=2 hwnd=0x1 truncated=false\n missed_samples=0 \n{trace}\n"]
        return judge_case(case, results, None)

    expected = report("")
    other = report(stats)
    verdicts = {
        "known failure keeps missing coverage visible": expected["status"] == "known_failure"
        and len(expected["not_checked"]) == len(MODES) - 1,
        "known failure with another symptom fails": other["status"] == "failed",
    }
    for name, passed in verdicts.items():
        print(f"{'PASSED' if passed else 'FAILED':14}self-test {name}")
    return all(verdicts.values())


def switch_self_test() -> bool:
    """Only a harmless switch to the last window may follow a complete trace."""
    case = next(case for case in CASES if case.name == "kept-window")
    trace = (
        "frame=2 hwnd=0x1 truncated=false\n missed_samples=0 \n"
        "seq=1 reason=BeforePresent fbo=0 color_stats=Some(ColorStats { max: 0.784 })\n"
    )
    child = {"errors": [], "pixels": {}, "state": {}, "missing_output": [], "traces": [trace]}
    child.update(present_max=200, window=1, last_window=2)
    late = "frame tracer switched to scope hglrc=0x9 hwnd=0x2 because its window stopped presenting\n"
    abandoned = late.replace("\n", "; the capture in progress was abandoned\n")
    verdicts = {}
    for name, log, accepted in [
        ("no switch", "", True),
        ("one late switch", late, True),
        ("two late switches", late * 2, False),
        ("an abandoned capture", abandoned, False),
        ("a late switch to the traced window", late.replace("0x2", "0x1"), False),
    ]:
        failed = judge(case, "trace", {**child, "log": log}, child, None)
        passed = not failed if accepted else list(failed) == ["window_switches"]
        verdicts[f"kept window with {name} {'passes' if accepted else 'fails'}"] = passed
    for name, passed in verdicts.items():
        print(f"{'PASSED' if passed else 'FAILED':14}self-test {name}")
    return all(verdicts.values())


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("proxy_dll", type=pathlib.Path, help="path to the built rtzwift.dll")
    parser.add_argument("--system-dll", default=None, help="stock opengl32.dll (default: the Windows system one)")
    parser.add_argument("--case", action="append", choices=[case.name for case in CASES], help="run only this case")
    parser.add_argument("--expected-sha", help="build revision that rtzwift.log must name")
    parser.add_argument("--expect-renderer", help="fail unless GL_RENDERER contains this text")
    parser.add_argument("--require-all", action="store_true", help="treat unavailable or partial cases as failures")
    parser.add_argument("--self-test", action="store_true", help="check that the harness detects damage, then exit")
    parser.add_argument("--json", type=pathlib.Path, metavar="FILE", help="also write a machine-readable report")
    parser.add_argument("--jobs", type=int, default=min(4, os.cpu_count() or 1), help="parallel child processes")
    parser.add_argument("--child-timeout", type=float, default=60, metavar="SECONDS")
    parser.add_argument(
        "--child-python",
        type=shlex.split,
        default=[sys.executable],
        metavar="COMMAND",
        help="command that starts Windows Python for the children (for Wine, on Linux)",
    )
    return parser.parse_args(argv)


def main(argv: list[str]) -> int:
    if argv[:1] == ["--child"]:
        return child_main(argv[1:])
    args = parse_args(argv)
    if not args.proxy_dll.is_file():
        print(f"proxy DLL not found: {args.proxy_dll}", file=sys.stderr)
        return 2
    system_root = os.environ.get("SystemRoot", r"C:\windows")
    started = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="rtz-gl-", ignore_cleanup_errors=True) as work_dir:
        options = Options(
            proxy_dll=args.proxy_dll.resolve(),
            system_dll=args.system_dll or rf"{system_root}\System32\opengl32.dll",
            child_python=args.child_python,
            child_timeout=args.child_timeout,
            work_dir=pathlib.Path(work_dir),
        )
        if args.self_test:
            return self_test(options, args.jobs)
        cases = [case for case in CASES if not args.case or case.name in args.case]
        reports = run_suite(options, cases, args.jobs, args.expected_sha)

    renderers = sorted({r["renderer"] for r in reports if r.get("renderer")})
    versions = sorted({r["version"] for r in reports if r.get("version")})
    counts = {status: 0 for status in ("passed", "known_failure", "partial", "unavailable", "failed")}
    for report in reports:
        counts[report["status"]] += 1
    problems = []
    if args.expect_renderer and not (renderers and all(args.expect_renderer in name for name in renderers)):
        problems.append(f"expected renderer {args.expect_renderer!r}, got {renderers}")
    incomplete = sum(bool(report["not_checked"]) for report in reports)
    if args.require_all and incomplete:
        problems.append(f"{incomplete} case(s) did not run completely")
    if counts["failed"] or problems:
        exit_code = 1
    else:
        exit_code = 6 if incomplete else 0

    digest = hashlib.sha256(args.proxy_dll.read_bytes()).hexdigest()
    print("\nOpenGL: " + "; ".join(versions) + "\nRenderer: " + "; ".join(renderers))
    print(f"Proxy: sha256 {digest[:16]}, build {args.expected_sha or 'not checked'}")
    print(", ".join(f"{count} {status}" for status, count in counts.items() if count) or "no cases")
    for problem in problems:
        print(f"FAILED        {problem}")
    if args.json:
        summary = {
            "report_version": REPORT_VERSION,
            "evidence_level": "A",
            "exit_code": exit_code,
            "proxy_sha256": digest,
            "expected_build": args.expected_sha,
            "gl_versions": versions,
            "renderers": renderers,
            "seconds": round(time.monotonic() - started, 1),
            "counts": counts,
            "coverage": "partial" if incomplete else "complete",
            "incomplete_cases": incomplete,
            "problems": problems,
            "cases": reports,
        }
        args.json.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    return exit_code


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
