#!/usr/bin/env python3
"""Prove the proof passes of the compiled proxy DLL on a real OpenGL driver.

ADR 0003 asks for evidence that `identity` and `tint` change only what they
should, that the host's OpenGL state survives them, and that nothing is drawn
when it must not be. The host program here plays the application: it marks its
own boundary between "scene" and "HUD" with the debug group that
`boundary = "test_marker"` recognizes. It uses the window, context and helpers
of test_gl_host.py. This is level A evidence for the driver it ran on. It proves
nothing about Zwift, which never emits that debug group.

Every case runs in fresh child processes, once per mode:

* stock:    the system opengl32.dll alone. The case itself must be correct.
* off:      the proxy with `proof_pass = "off"`: nothing may change.
* identity: every bit of the scene stays equal, and the proxy reports a draw.
* tint:     the scene has the expected color, and nothing else changed.

--negative-controls needs a DLL built with the `guard-faults` feature. It breaks
each entry of the state guard in turn, and the hostile cases must then fail.

Exit codes: 0 all checks ran and passed, 1 a check failed, 2 invalid usage.
"""

from __future__ import annotations

import argparse
import array
import concurrent.futures
import contextlib
import ctypes as c
import json
import math
import os
import pathlib
import random
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass, field

import test_gl_host as base
from output_wait import SETTLE_SECONDS, TIMEOUT_SECONDS, read_text
from test_gl_host import BYTE, COMPAT, CORE, FB, FLOAT, INT, NEAREST, PTR, READ_FB, TEX_2D, TEX_ARRAY, TEX_CUBE, UINT

MARKER = b"rtzwift-test-boundary"
WIDTH, HEIGHT = 24, 16  # Not square, so that swapped sizes are noticed.
# Complete frames before the first pass: the first one starts unobserved.
FIRST_FRAMES = 4
REPORT_VERSION = 1

PROOF = 'boundary = "test_marker"\nswap_log_interval = 1\n'
MODES = {
    "stock": None,
    "off": "enabled = true\n" + PROOF,
    "identity": 'enabled = true\nproof_pass = "identity"\n' + PROOF,
    "tint": 'enabled = true\nproof_pass = "tint"\n' + PROOF,
    # A pass is selected, but something else keeps it from running.
    "no-boundary": 'enabled = true\nproof_pass = "tint"\nswap_log_interval = 1\n',
    "disabled": 'enabled = false\nproof_pass = "tint"\n' + PROOF,
    "off-trace": "enabled = true\ntrace_on_frame = 6\n" + PROOF,
    "tint-trace": 'enabled = true\ntrace_on_frame = 6\nproof_pass = "tint"\n' + PROOF,
}


def drawing_pass(mode: str) -> str | None:
    """The pass that this mode may draw."""
    name = mode.partition("-")[0]
    return name if name in ("identity", "tint") else None


# --------------------------------------------------------------------------
# OpenGL
# --------------------------------------------------------------------------

LEGACY = {
    "glPolygonMode": (None, UINT, UINT),
    "glLogicOp": (None, UINT),
    "glCullFace": (None, UINT),
    "glDepthFunc": (None, UINT),
    "glDepthMask": (None, BYTE),
    "glStencilFunc": (None, UINT, INT, UINT),
    "glStencilOp": (None, UINT, UINT, UINT),
    "glBlendFunc": (None, UINT, UINT),
    "glAlphaFunc": (None, UINT, FLOAT),
    "glPolygonStipple": (None, PTR),
    "glFinish": (None,),
    "glGetTexImage": (None, UINT, INT, UINT, UINT, PTR),
    "glTexParameteri": (None, UINT, UINT, INT),
    "glDeleteTextures": (None, INT, PTR),
    "glFeedbackBuffer": (None, INT, UINT, PTR),
    "glRenderMode": (INT, UINT),
    "glTexSubImage2D": (None, UINT, INT, INT, INT, INT, INT, UINT, UINT, PTR),
}
MODERN = {
    "glActiveTexture": (None, UINT),
    "glGenSamplers": (None, INT, PTR),
    "glBindSampler": (None, UINT, UINT),
    "glDeleteProgram": (None, UINT),
    "glDrawBuffers": (None, INT, PTR),
    "glTexImage2DMultisample": (None, UINT, INT, UINT, INT, INT, BYTE),
    "glFramebufferTexture": (None, UINT, UINT, UINT, INT),
    "glCopyImageSubData": (None, UINT, UINT, *[INT] * 4, UINT, UINT, *[INT] * 7),
    "glUniform1i": (None, INT, INT),
    "glProgramUniform4f": (None, UINT, INT, FLOAT, FLOAT, FLOAT, FLOAT),
    "glProgramParameteri": (None, UINT, UINT, INT),
    "glGenProgramPipelines": (None, INT, PTR),
    "glBindProgramPipeline": (None, UINT),
    "glUseProgramStages": (None, UINT, UINT, UINT),
    "glUniformSubroutinesuiv": (None, UINT, INT, PTR),
    "glGetUniformSubroutineuiv": (None, UINT, INT, PTR),
    "glSampleMaski": (None, UINT, UINT),
    "glSampleCoverage": (None, FLOAT, BYTE),
    "glMinSampleShading": (None, FLOAT),
    "glPrimitiveRestartIndex": (None, UINT),
    "glClipControl": (None, UINT, UINT),
    "glViewportIndexedf": (None, UINT, FLOAT, FLOAT, FLOAT, FLOAT),
    "glScissorIndexed": (None, UINT, INT, INT, INT, INT),
    "glDepthRangeIndexed": (None, UINT, c.c_double, c.c_double),
    "glColorMaski": (None, UINT, BYTE, BYTE, BYTE, BYTE),
    "glEnablei": (None, UINT, UINT),
    "glDisablei": (None, UINT, UINT),
    "glIsEnabledi": (BYTE, UINT, UINT),
    "glGetIntegeri_v": (None, UINT, UINT, PTR),
    "glGetFloati_v": (None, UINT, UINT, PTR),
    "glGetDoublei_v": (None, UINT, UINT, PTR),
    "glGetBooleani_v": (None, UINT, UINT, PTR),
    "glGetBufferSubData": (None, UINT, c.c_ssize_t, c.c_ssize_t, PTR),
    "glBindBufferBase": (None, UINT, UINT, UINT),
    "glGetQueryObjectui64v": (None, UINT, UINT, PTR),
    "glBeginQueryIndexed": (None, UINT, UINT, UINT),
    "glEndQueryIndexed": (None, UINT, UINT),
    "glTransformFeedbackVaryings": (None, UINT, INT, PTR, UINT),
    "glBeginTransformFeedback": (None, UINT),
    "glEndTransformFeedback": (None,),
    "glGetFramebufferAttachmentParameteriv": (None, UINT, UINT, UINT, PTR),
}

TEX_MS, RENDERBUFFER, TEXTURE0, COLOR0 = 0x9100, 0x8D41, 0x84C0, 0x8CE0
RGBA, RGB, FLOAT_TYPE, RGBA32F = 0x1908, 0x1907, 0x1406, 0x8814
SAMPLES_PASSED, TIME_ELAPSED = 0x8914, 0x88BF


@dataclass(frozen=True)
class Format:
    name: str
    sized: int
    copy: int  # The linear format with the same bits.
    layout: int
    type: int
    texel_bytes: int
    # Largest error of a mixed color: absolute, then relative to the value.
    absolute: float
    relative: float = 0.0


HALF = 2.0**-10
FORMATS = {
    f.name: f
    for f in (
        Format("rgba8", 0x8058, 0x8058, RGBA, 0x1401, 4, 0.75 / 255),
        Format("srgb8_alpha8", 0x8C43, 0x8058, RGBA, 0x1401, 4, 0.75 / 255),
        Format("rgb10_a2", 0x8059, 0x8059, RGBA, 0x8368, 4, 0.75 / 1023),
        Format("r11f_g11f_b10f", 0x8C3A, 0x8C3A, RGB, 0x8C3B, 4, 2.0**-19, 2.0**-5),
        Format("rgba16f", 0x881A, 0x881A, RGBA, 0x140B, 8, 2.0**-24, HALF),
        Format("rgba16", 0x805B, 0x805B, RGBA, 0x1403, 8, 0.75 / 65535),
    )
}

SWITCHES = {
    "depth_test": 0x0B71,
    "stencil_test": 0x0B90,
    "cull_face": 0x0B44,
    "color_logic_op": 0x0BF2,
    "rasterizer_discard": 0x8C89,
    "depth_clamp": 0x864F,
    "primitive_restart": 0x8F9D,
    "primitive_restart_fixed_index": 0x8D69,
    "dither": 0x0BD0,
    "polygon_smooth": 0x0B41,
    "multisample": 0x809D,
    "sample_mask": 0x8E51,
    "sample_coverage": 0x80A0,
    "sample_alpha_to_coverage": 0x809E,
    "sample_alpha_to_one": 0x809F,
    "sample_shading": 0x8C36,
    "framebuffer_srgb": 0x8DB9,
}
COMPAT_SWITCHES = {"alpha_test": 0x0BC0, "polygon_stipple": 0x0B42}
CLIP_DISTANCES = {f"clip_distance_{i}": 0x3000 + i for i in range(8)}
# Not touched by the guard. They must survive all the same.
OTHER_SWITCHES = {
    "line_smooth": 0x0B20,
    "polygon_offset_fill": 0x8037,
    "program_point_size": 0x8642,
    "seamless_cube_map": 0x884F,
    "debug_output": 0x92E0,
    "debug_output_synchronous": 0x8242,
}

# name -> (enum, value count)
INTEGERS = {
    "draw_framebuffer": (0x8CA6, 1),
    "read_framebuffer": (0x8CAA, 1),
    "renderbuffer": (0x8CA7, 1),
    "program": (0x8B8D, 1),
    "program_pipeline": (0x825A, 1),
    "vertex_array": (0x85B5, 1),
    "array_buffer": (0x8894, 1),
    "element_array_buffer": (0x8895, 1),
    "pixel_pack_buffer": (0x88ED, 1),
    "pixel_unpack_buffer": (0x88EF, 1),
    "uniform_buffer": (0x8A28, 1),
    "transform_feedback_buffer": (0x8C8F, 1),
    "transform_feedback": (0x8E25, 1),
    "copy_read_buffer": (0x8F36, 1),
    "copy_write_buffer": (0x8F37, 1),
    "draw_indirect_buffer": (0x8F43, 1),
    "dispatch_indirect_buffer": (0x90EF, 1),
    "shader_storage_buffer": (0x90D3, 1),
    "atomic_counter_buffer": (0x92C1, 1),
    "query_buffer": (0x9193, 1),
    "active_texture": (0x84E0, 1),
    "read_buffer": (0x0C02, 1),
    "polygon_mode": (0x0B40, 2),
    "clip_origin": (0x935C, 1),
    "clip_depth_mode": (0x935D, 1),
    "cull_face_mode": (0x0B45, 1),
    "front_face": (0x0B46, 1),
    "logic_op": (0x0BF0, 1),
    "depth_func": (0x0B74, 1),
    "depth_mask": (0x0B72, 1),
    "stencil_func": (0x0B92, 1),
    "stencil_value_mask": (0x0B93, 1),
    "stencil_fail": (0x0B94, 1),
    "stencil_depth_fail": (0x0B95, 1),
    "stencil_depth_pass": (0x0B96, 1),
    "stencil_ref": (0x0B97, 1),
    "stencil_write_mask": (0x0B98, 1),
    "stencil_back_func": (0x8800, 1),
    "stencil_back_ref": (0x8CA3, 1),
    "blend_src_rgb": (0x80C9, 1),
    "blend_dst_rgb": (0x80C8, 1),
    "blend_src_alpha": (0x80CB, 1),
    "blend_dst_alpha": (0x80CA, 1),
    "blend_equation_rgb": (0x8009, 1),
    "blend_equation_alpha": (0x883D, 1),
    "sample_coverage_invert": (0x80AB, 1),
    "primitive_restart_index": (0x8F9E, 1),
    "provoking_vertex": (0x8E4F, 1),
    "patch_vertices": (0x8E72, 1),
    "clamp_read_color": (0x891C, 1),
    "pack_alignment": (0x0D05, 1),
    "pack_row_length": (0x0D02, 1),
    "unpack_alignment": (0x0CF5, 1),
    "unpack_row_length": (0x0CF2, 1),
    "debug_group_stack_depth": (0x826D, 1),
}
COMPAT_INTEGERS = {
    "clamp_fragment_color": (0x891B, 1),
    "clamp_vertex_color": (0x891A, 1),
    "alpha_func": (0x0BC1, 1),
    "render_mode": (0x0C40, 1),
    "matrix_mode": (0x0BA0, 1),
    "shade_model": (0x0B54, 1),
    "attrib_stack_depth": (0x0BB0, 1),
    "list_index": (0x0B33, 1),
}
FLOATS = {
    "blend_color": (0x8005, 4),
    "clear_color": (0x0C22, 4),
    "clear_depth": (0x0B73, 1),
    "line_width": (0x0B21, 1),
    "point_size": (0x0B11, 1),
    "polygon_offset_factor": (0x8038, 1),
    "polygon_offset_units": (0x2A00, 1),
    "sample_coverage_value": (0x80AA, 1),
    "min_sample_shading": (0x8C37, 1),
}
COMPAT_FLOATS = {
    "alpha_ref": (0x0BC2, 1),
    "current_color": (0x0B00, 4),
    "modelview": (0x0BA6, 16),
    "projection": (0x0BA7, 16),
    "red_scale": (0x0D14, 1),
}
BINDINGS = {"2d": 0x8069, "2d_multisample": 0x9104, "2d_array": 0x8C1D, "cube": 0x8514, "sampler": 0x8919}


@dataclass
class Image:
    """A color image, and a framebuffer of the host that holds it."""

    format: Format
    samples: int
    renderbuffer: bool
    name: int
    width: int = WIDTH
    height: int = HEIGHT
    framebuffer: int = 0

    @property
    def target(self) -> int:
        if self.renderbuffer:
            return RENDERBUFFER
        return TEX_MS if self.samples else TEX_2D

    def __str__(self) -> str:
        kind = "renderbuffer" if self.renderbuffer else "texture"
        return f"{self.format.name} {kind} {self.samples or 1}x"


class ProofHost(base.Host):
    """A second context, the reader, fills and reads the images. The first one
    can then keep a hostile state from the beginning to the end."""

    def __init__(self, dll: str, case: Case, mode: str) -> None:
        super().__init__(dll, case)
        self.mode = mode
        self.proof = drawing_pass(mode)
        self.problems: list[str] = []
        self.values: dict[str, object] = {}
        self.notes: dict[str, int] = {}
        self.counts = {"drawn": 0, "rehearsed": 0}
        self.skipped: dict[str, int] = {}
        self.random = random.Random(3)
        library = c.WinDLL(dll)
        for name, (ret, *args) in LEGACY.items():
            fn = getattr(library, name)
            fn.restype, fn.argtypes = ret, args
            setattr(self, name, fn)
        for name, (ret, *args) in MODERN.items():
            address = self.wglGetProcAddress(name.encode())
            if not address or address in (1, 2, 3, 2**64 - 1):
                raise RuntimeError(f"the driver has no {name}")
            setattr(self, name, c.WINFUNCTYPE(ret, *args)(address))
        self.reader = self._new_context(self.ctx)
        with self.reading():
            self._create_reader()

    def _create_reader(self) -> None:
        self.glBindVertexArray(self.gen(self.glGenVertexArrays))
        self.reader_framebuffer = self.gen(self.glGenFramebuffers)
        self.read_target = self.gen(self.glGenTextures)
        self.glBindTexture(TEX_2D, self.read_target)
        self.glTexImage2D(TEX_2D, 0, RGBA32F, 64, 64, 0, RGBA, FLOAT_TYPE, None)
        vertex = (
            "#version 450 core\nvoid main() { gl_Position = vec4(gl_VertexID == 1 ? 3.0 : -1.0,"
            " gl_VertexID == 2 ? 3.0 : -1.0, 0.0, 1.0); }"
        )
        fetch = (
            "#version 450 core\nlayout(location = 0) uniform int index; layout(binding = 0) uniform {} image;"
            " layout(location = 0) out vec4 color; void main() {{ color = texelFetch(image, ivec2(gl_FragCoord.xy), {}); }}"
        )
        self.fetch_single = self.link(vertex, fetch.format("sampler2D", "0"))
        self.fetch_sample = self.link(vertex, fetch.format("sampler2DMS", "index"))
        # Any shader can be used: it only has to be valid.
        self.vertex_source, self.reader_errors = vertex, self.drain()
        if self.reader_errors:
            raise RuntimeError(f"the reader caused GL errors: {self.reader_errors}")

    def compile(self, kind: int, source: str) -> int:
        shader = self.glCreateShader(kind)
        self.glShaderSource(shader, 1, (c.c_char_p * 1)(source.encode()), None)
        self.glCompileShader(shader)
        return shader

    def link(self, vertex: str, fragment: str, varying: bytes | None = None, separable: bool = False) -> int:
        program = self.glCreateProgram()
        if separable:
            self.glProgramParameteri(program, 0x8258, 1)
        for kind, source in ((0x8B31, vertex), (0x8B30, fragment)):
            self.glAttachShader(program, self.compile(kind, source))
        if varying:
            self.glTransformFeedbackVaryings(program, 1, (c.c_char_p * 1)(varying), 0x8C8C)
        self.glLinkProgram(program)
        linked = INT()
        self.glGetProgramiv(program, 0x8B82, c.byref(linked))
        if not linked.value:
            raise RuntimeError("a shader of the host did not link")
        return program

    @contextlib.contextmanager
    def reading(self):
        if not self.wglMakeCurrent(self.dc, self.reader):
            raise RuntimeError("the reader context was refused")
        try:
            yield
            if errors := self.drain():
                raise RuntimeError(f"the reader caused GL errors: {[hex(e) for e in errors]}")
        finally:
            if not self.wglMakeCurrent(self.dc, self.ctx):
                raise RuntimeError("the first context was refused")

    # -- images --------------------------------------------------------------

    def storage(self, target: int, name: int, format: int, samples: int, width: int, height: int) -> None:
        """Needs the object to be bound."""
        if target == RENDERBUFFER:
            self.glRenderbufferStorageMultisample(RENDERBUFFER, samples, format, width, height)
        elif target == TEX_MS:
            self.glTexImage2DMultisample(TEX_MS, samples, format, width, height, 1)
        else:
            # Mipmap filtering without mipmaps: the texture is not complete.
            self.glTexImage2D(TEX_2D, 0, format, width, height, 0, RGBA, FLOAT_TYPE, None)

    def image(self, format: str = "rgba8", samples: int = 0, renderbuffer: bool = False, **size: int) -> Image:
        """A new image with random content, and a framebuffer bound with it.
        Changes only the framebuffer binding of the first context."""
        image = Image(FORMATS[format], samples, renderbuffer, 0, **size)
        with self.reading():
            image.name = self.gen(self.glGenRenderbuffers if renderbuffer else self.glGenTextures)
            bind = self.glBindRenderbuffer if renderbuffer else self.glBindTexture
            bind(image.target, image.name)
            self.storage(image.target, image.name, image.format.sized, samples, image.width, image.height)
            bind(image.target, 0)
        self.fill(image)
        image.framebuffer = self.gen(self.glGenFramebuffers)
        self.glBindFramebuffer(FB, image.framebuffer)
        self.attach(COLOR0, image)
        self.require_complete()
        return image

    def attach(self, attachment: int, image: Image) -> None:
        if image.renderbuffer:
            self.glFramebufferRenderbuffer(FB, attachment, RENDERBUFFER, image.name)
        else:
            self.glFramebufferTexture2D(FB, attachment, image.target, image.name, 0)

    def fill(self, image: Image, like: int | None = None) -> None:
        """Random bits in every sample. The same seed gives the same content."""
        source = random.Random(self.random.random() if like is None else like)
        f = image.format
        with self.reading():
            self.glBindFramebuffer(FB, self.reader_framebuffer)
            self.attach(COLOR0, image)
            self.require_complete()
            self.glViewport(0, 0, image.width, image.height)
            self.glUseProgram(self.fetch_single)
            self.glEnable(SWITCHES["sample_mask"])
            for sample in range(max(1, image.samples)):
                texture = self.gen(self.glGenTextures)
                self.glBindTexture(TEX_2D, texture)
                self.glTexParameteri(TEX_2D, 0x2801, NEAREST)
                data = source.randbytes(image.width * image.height * f.texel_bytes)
                self.glTexImage2D(TEX_2D, 0, f.copy, image.width, image.height, 0, f.layout, f.type, data)
                self.glSampleMaski(0, 1 << sample if image.samples else 0xFFFFFFFF)
                self.glDrawArrays(4, 0, 3)
                self.glDeleteTextures(1, c.byref(UINT(texture)))
            self.glDisable(SWITCHES["sample_mask"])
            self.attach(COLOR0, Image(f, image.samples, False, 0))

    def read_image(self, image: Image) -> list[array.array]:
        """One array of RGBA floats per sample. A float holds the exact bits of
        every format here, except the payload of a NaN."""
        f, count = image.format, image.width * image.height * 4
        result = []

        def read_pixels() -> None:
            data = (FLOAT * count)()
            self.glReadPixels(0, 0, image.width, image.height, RGBA, FLOAT_TYPE, data)
            result.append(array.array("f", bytes(data)))

        with self.reading():
            self.glBindFramebuffer(FB, self.reader_framebuffer)
            self.glViewport(0, 0, image.width, image.height)
            if not image.samples:
                self.attach(COLOR0, image)
                self.require_complete()
                read_pixels()
                self.attach(COLOR0, Image(f, 0, False, 0))
                return result
            # A copy in the linear format, because a shader would decode sRGB.
            copy = self.gen(self.glGenTextures)
            self.glBindTexture(TEX_MS, copy)
            self.storage(TEX_MS, copy, f.copy, image.samples, image.width, image.height)
            size = (image.width, image.height, 1)
            self.glCopyImageSubData(image.name, image.target, 0, 0, 0, 0, copy, TEX_MS, 0, 0, 0, 0, *size)
            self.glFramebufferTexture2D(FB, COLOR0, TEX_2D, self.read_target, 0)
            self.glUseProgram(self.fetch_sample)
            for sample in range(image.samples):
                self.glUniform1i(0, sample)
                self.glDrawArrays(4, 0, 3)
                read_pixels()
            self.glFramebufferTexture2D(FB, COLOR0, TEX_2D, 0, 0)
            self.glDeleteTextures(1, c.byref(UINT(copy)))
        return result

    # -- state ---------------------------------------------------------------

    def indexed(self, getter, kind, enum: int, index: int, count: int) -> list:
        values = (kind * 16)()
        getter(enum, index, values)
        return list(values[:count])

    def snapshot(self) -> dict[str, object]:
        compatibility = self.profile == COMPAT
        state: dict[str, object] = {}
        for name, (enum, count) in {**INTEGERS, **(COMPAT_INTEGERS if compatibility else {})}.items():
            state[name] = self.ints(enum, count)
        for name, (enum, count) in {**FLOATS, **(COMPAT_FLOATS if compatibility else {})}.items():
            values = (FLOAT * 16)()
            self.glGetFloatv(enum, values)
            state[name] = list(values[:count])
        switches = {**SWITCHES, **CLIP_DISTANCES, **OTHER_SWITCHES, **(COMPAT_SWITCHES if compatibility else {})}
        for name, enum in switches.items():
            state[name] = self.glIsEnabled(enum)
        for i in range(8):
            state[f"draw_buffer_{i}"] = self.ints(0x8825 + i)
            state[f"color_mask_{i}"] = self.indexed(self.glGetBooleani_v, BYTE, 0x0C23, i, 4)
            state[f"blend_{i}"] = self.glIsEnabledi(0x0BE2, i)
        for i in range(16):
            state[f"viewport_{i}"] = self.indexed(self.glGetFloati_v, FLOAT, 0x0BA2, i, 4)
            state[f"scissor_box_{i}"] = self.indexed(self.glGetIntegeri_v, INT, 0x0C10, i, 4)
            state[f"depth_range_{i}"] = self.indexed(self.glGetDoublei_v, c.c_double, 0x0B70, i, 2)
            state[f"scissor_test_{i}"] = self.glIsEnabledi(0x0C11, i)
        state["sample_mask_value"] = self.indexed(self.glGetIntegeri_v, INT, 0x8E52, 0, 1)
        active, units = self.ints(0x84E0)[0], self.ints(0x8B4D)[0]
        for unit in [*range(3), *range(units - 10, units)]:
            self.glActiveTexture(TEXTURE0 + unit)
            for name, enum in BINDINGS.items():
                state[f"unit_{unit}_{name}"] = self.ints(enum)
        self.glActiveTexture(active)
        if state["draw_framebuffer"] != [0]:
            for attachment in (COLOR0, COLOR0 + 1, 0x8D00):
                value = INT()
                for name, enum in (("type", 0x8CD0), ("name", 0x8CD1)):
                    self.glGetFramebufferAttachmentParameteriv(0x8CA9, attachment, enum, c.byref(value))
                    state[f"attachment_{attachment:#x}_{name}"] = value.value
                    if not value.value:
                        break
        return state

    def note_errors(self, where: str) -> None:
        self.problems += [f"{where}: GL error {code:#x}" for code in self.drain()]

    # -- the boundary --------------------------------------------------------

    def mark(self, label: bytes = MARKER, length: int = -1) -> None:
        """The boundary alone. The state must be the same after it."""
        self.note_errors("before the boundary")
        before = self.snapshot()
        self.note_errors("first snapshot")
        self.glPushDebugGroup(0x824A, 1, length, label)
        self.glPopDebugGroup()
        self.note_errors("boundary")
        after = self.snapshot()
        self.note_errors("second snapshot")
        changed = [name for name in before if after.get(name) != before[name]]
        if changed:
            shown = ", ".join(f"{name}: {before[name]} became {after.get(name)}" for name in changed[:4])
            self.problems.append(f"{len(changed)} state value(s) changed: {shown}")
        self.notes["state_values"] = len(before)

    def boundary(self, image: Image, outcome: str, **label) -> None:
        """Mark the boundary and check the image. `outcome` is what a mode with a
        pass must do: drawn, rehearsed, ignored, or a reason to skip."""
        before = self.read_image(image)
        if len(set(before[0])) < 50 and image.width > 1:
            raise RuntimeError("the scene is too uniform to prove anything")
        self.mark(**label)
        if outcome in self.counts:
            self.counts[outcome] += 1
        elif outcome != "ignored":
            self.skipped[outcome] = self.skipped.get(outcome, 0) + 1
        proof = self.proof if outcome == "drawn" else None
        where = f"{image}, {outcome}"
        for sample, (old, new) in enumerate(zip(before, self.read_image(image), strict=True)):
            if problem := self.image_problem(image.format, old, new, proof):
                self.problems.append(f"{where}, sample {sample}: {problem}")

    def image_problem(self, f: Format, old: array.array, new: array.array, proof: str | None) -> str | None:
        old_bits, new_bits = array.array("I", old.tobytes()), array.array("I", new.tobytes())
        wrong = []
        for i, (a, b) in enumerate(zip(old, new, strict=True)):
            if old_bits[i] == new_bits[i] and (proof != "tint" or i % 4 == 3):
                continue
            if math.isnan(a) and math.isnan(b):
                self.notes["nan_payloads_changed"] = self.notes.get("nan_payloads_changed", 0) + 1
                continue
            if proof == "tint" and i % 4 != 3:
                if not math.isfinite(a):
                    continue  # Half of infinity is not a color.
                expected = a / 2 + (0.0 if i % 4 == 1 else 0.5)
                if abs(b - expected) <= f.absolute + f.relative * abs(expected):
                    continue
            wrong.append(f"texel {i // 4} {'RGBA'[i % 4]}: {a} became {b}")
        return f"{len(wrong)} of {len(old)} values are wrong, such as {wrong[0]}" if wrong else None

    def frame(self, image: Image, outcome: str, **label) -> None:
        self.glBindFramebuffer(FB, image.framebuffer)
        self.boundary(image, outcome, **label)
        self.present("present")

    def warm_up(self, image: Image, frames: int = FIRST_FRAMES) -> None:
        """After this, the next boundary draws."""
        for _ in range(frames):
            self.frame(image, "rehearsed")

    def skip_then_recover(self, image: Image, reason: str) -> None:
        """Present the frame that was skipped, then see the pass work again."""
        self.present("present after a skip")
        self.warm_up(image, 6)
        self.frame(image, "drawn")
        assert self.skipped.get(reason), reason


# --------------------------------------------------------------------------
# Scenes
# --------------------------------------------------------------------------


def make_hostile(h: ProofHost) -> None:
    """Every state that the guard covers, at a value that breaks a pass."""
    compatibility = h.profile == COMPAT
    for name, enum in {**SWITCHES, **(COMPAT_SWITCHES if compatibility else {}), **CLIP_DISTANCES}.items():
        (h.glDisable if name == "multisample" else h.glEnable)(enum)
    h.glDepthFunc(0x0200)  # GL_NEVER
    h.glStencilFunc(0x0200, 1, 0xFF)
    h.glStencilOp(0x1E01, 0x1E01, 0x1E01)  # GL_REPLACE
    h.glCullFace(0x0408)  # GL_FRONT_AND_BACK
    h.glLogicOp(0x150A)  # GL_INVERT
    h.glPrimitiveRestartIndex(0)
    h.glSampleMaski(0, 0)
    h.glSampleCoverage(0.0, 0)
    h.glMinSampleShading(1.0)
    h.glClipControl(0x8CA2, 0x935F)  # GL_UPPER_LEFT, GL_ZERO_TO_ONE
    h.glBlendFunc(0x0306, 0)  # GL_DST_COLOR, GL_ZERO
    if compatibility:
        h.glPolygonMode(0x0404, 0x1B00)  # Front: points
        h.glPolygonMode(0x0405, 0x1B01)  # Back: lines
        h.glAlphaFunc(0x0200, 0.5)
        h.glPolygonStipple((BYTE * 128)())
        h.glClampColor(0x891B, 1)
        h.glClampColor(0x891A, 1)
    else:
        h.glPolygonMode(0x0408, 0x1B01)
    for i in range(16):
        h.glViewportIndexedf(i, 1.5 + i, 2.5, 3.0 + i, 4.25)
        h.glScissorIndexed(i, 1 + i, 2, 3, 4 + i)
        h.glDepthRangeIndexed(i, 0.25, 0.5 + i / 64)
        h.glEnablei(0x0C11, i)
    for i in range(8):
        h.glColorMaski(i, i % 2, 0, 1, 0)
        h.glEnablei(0x0BE2, i)
    # Each binding that the guard replaces holds an object of the host.
    units = h.ints(0x8B4D)[0]
    textures, samplers = [], []
    for unit in (0, 1, units - 3, units - 2, units - 1):
        h.glActiveTexture(TEXTURE0 + unit)
        textures.append(h.gen(h.glGenTextures))
        h.glBindTexture(TEX_MS if unit == units - 2 else TEX_2D, textures[-1])
        samplers.append(h.gen(h.glGenSamplers))
        # The last unit has only a texture, the one before only a sampler.
        if unit != units - 1:
            h.glBindSampler(unit, samplers[-1])
    h.glActiveTexture(TEXTURE0 + 1)
    for target in (0x8892, 0x88EB, 0x88EC, 0x8A11, 0x8F36, 0x8F37, 0x8F3F, 0x90EE, 0x90D2, 0x92C0):
        h.glBindBuffer(target, h.gen(h.glGenBuffers))
        h.glBufferData(target, 64, None, 0x88E4)
    for enum, value in ((0x0D05, 1), (0x0D02, 7), (0x0CF5, 2), (0x0CF2, 9)):
        h.glPixelStorei(enum, value)
    h.glClearColor(0.1, 0.2, 0.3, 0.4)


def scene_hostile(h: ProofHost) -> None:
    images = [
        h.image("rgba8"),
        h.image("rgba8", 4, renderbuffer=True),
        h.image("srgb8_alpha8", 4),
        h.image("rgba16f"),
    ]
    make_hostile(h)
    # A query buffer of the host: a timing of the proxy must not land there.
    query_buffer = h.gen(h.glGenBuffers)
    h.glBindBuffer(0x9192, query_buffer)
    canary = b"\xa5" * 64
    h.glBufferData(0x9192, len(canary), canary, 0x88E4)
    h.note_errors("hostile state")
    # Different framebuffers for drawing and reading.
    other = h.image("rgba8")
    h.warm_up(images[0])
    for image in images * 2:
        h.glBindFramebuffer(0x8CA9, image.framebuffer)
        h.glBindFramebuffer(READ_FB, other.framebuffer)
        h.boundary(image, "drawn")
        h.glFinish()  # The timing is ready for the next frame.
        h.present("present")
    data = (BYTE * len(canary))()
    h.glGetBufferSubData(0x9192, 0, len(canary), data)
    if bytes(data) != canary:
        h.problems.append("the host's query buffer was written")


def scene_formats(h: ProofHost) -> None:
    """Every accepted format, as a texture and as a renderbuffer, at 1x and 4x."""
    first = h.image()
    h.warm_up(first)
    for name in FORMATS:
        for samples in (0, 4):
            for renderbuffer in (False, True):
                h.frame(h.image(name, samples, renderbuffer), "drawn")


def draw_hud(h: ProofHost) -> None:
    """Left third: opaque. Middle third: translucent. Right third: no HUD."""
    h.glViewport(0, 0, WIDTH, HEIGHT)
    h.glEnable(0x0C11)
    h.glScissor(WIDTH // 3, 0, WIDTH // 3, HEIGHT)
    h.glEnable(0x0BE2)
    h.glBlendFunc(0x0302, 0x0303)  # GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA
    h.glUseProgram(h.hud_program)
    h.glProgramUniform4f(h.hud_program, 0, 0.9, 0.8, 0.1, HUD_ALPHA)
    h.glDrawArrays(4, 0, 3)
    h.glScissor(0, 0, WIDTH // 3, HEIGHT)
    h.glProgramUniform4f(h.hud_program, 0, 0.2, 0.9, 0.4, 1)
    h.glDrawArrays(4, 0, 3)
    h.glDisable(0x0BE2)
    h.glDisable(0x0C11)


HUD_ALPHA = 0.25


def scene_hud(h: ProofHost) -> None:
    """The HUD over a tinted scene against the HUD over the same scene alone."""
    image, reference = h.image(), h.image()
    color = "#version 450 core\nlayout(location = 0) uniform vec4 color; out vec4 c; void main() { c = color; }"
    h.hud_program = h.link(h.vertex_source, color)
    h.warm_up(image)
    for seed in (11, 12):
        h.fill(image, like=seed)
        h.fill(reference, like=seed)
        scene = h.read_image(image)[0]
        h.glBindFramebuffer(FB, image.framebuffer)
        h.boundary(image, "drawn")
        changed_scene = h.read_image(image)[0]
        for target in (image, reference):
            h.glBindFramebuffer(FB, target.framebuffer)
            draw_hud(h)
        with_pass, without = h.read_image(image)[0], h.read_image(reference)[0]
        h.present("present")
        blended = 0
        for i in range(len(scene)):
            x, y = i // 4 % WIDTH, i // 4 // WIDTH
            delta = (with_pass[i] - without[i]) * 255
            background = (changed_scene[i] - scene[i]) * 255
            if x < WIDTH // 3:
                expected, tolerance = 0.0, 0.0
            elif x < WIDTH // 3 * 2:
                blended += 1
                expected, tolerance = (1 - HUD_ALPHA) * background, 1.01
            else:
                expected, tolerance = background, 0.01
            if abs(delta - expected) > tolerance:
                h.problems.append(f"HUD at {x},{y} {'RGBA'[i % 4]}: changed by {delta:.2f} LSB, expected {expected:.2f}")
                break
        if not blended:
            raise RuntimeError("no translucent pixel was compared")


def scene_other_attachments(h: ProofHost) -> None:
    """Only the image that is drawn changes, whatever its attachment."""
    scene, other = h.image(), h.image("rgba16f")
    depth = h.gen(h.glGenRenderbuffers)
    h.glBindRenderbuffer(RENDERBUFFER, depth)
    h.glRenderbufferStorage(RENDERBUFFER, 0x88F0, WIDTH, HEIGHT)  # GL_DEPTH24_STENCIL8
    h.glBindFramebuffer(FB, scene.framebuffer)
    h.attach(COLOR0, other)
    h.attach(COLOR0 + 1, scene)
    h.glFramebufferRenderbuffer(FB, 0x821A, RENDERBUFFER, depth)
    h.glDrawBuffers(2, (UINT * 2)(0, COLOR0 + 1))
    h.require_complete()
    h.glClearDepth(0.375)
    h.glClear(0x0100)
    h.glEnable(SWITCHES["depth_test"])
    h.warm_up(scene)
    before = h.read_image(other)[0].tobytes()
    h.frame(scene, "drawn")
    if h.read_image(other)[0].tobytes() != before:
        h.problems.append("the other color attachment changed")
    data = (FLOAT * (WIDTH * HEIGHT))()
    h.glReadPixels(0, 0, WIDTH, HEIGHT, 0x1902, FLOAT_TYPE, data)
    if any(abs(value - 0.375) > 1e-5 for value in data):
        h.problems.append("the depth attachment changed")


def scene_no_pass(h: ProofHost) -> None:
    image = h.image()
    for _ in range(8):
        h.frame(image, "ignored")


def scene_plain(h: ProofHost) -> None:
    image = h.image()
    h.warm_up(image)
    for _ in range(6):
        h.frame(image, "drawn")


# -- reasons to skip ---------------------------------------------------------


def skipped_once(h: ProofHost, reason: str, image: Image, begin, end) -> None:
    """Qualified, then one boundary between `begin` and `end`."""
    h.warm_up(image)
    h.frame(image, "drawn")
    begin()
    h.boundary(image, reason)
    end()
    h.note_errors("after the skip")
    h.skip_then_recover(image, reason)


def skipped_target(h: ProofHost, reason: str, prepare) -> None:
    """Qualified, then one boundary on another framebuffer. `prepare` binds it
    and returns a function that reads everything a pass could damage there."""
    good, kept = h.image(), {}

    def begin() -> None:
        kept["read"] = prepare()
        kept["before"] = kept["read"]()
        if len(set(kept["before"])) < 20:
            raise RuntimeError("the target is too uniform to prove anything")

    def end() -> None:
        if kept["read"]() != kept["before"]:
            h.problems.append("the skipped target changed")
        h.glBindFramebuffer(FB, good.framebuffer)

    skipped_once(h, reason, good, begin, end)


def read_bound(h: ProofHost) -> bytes:
    """The pixels of the framebuffer bound for reading."""
    data = (FLOAT * (WIDTH * HEIGHT * 4))()
    h.glReadPixels(0, 0, WIDTH, HEIGHT, RGBA, FLOAT_TYPE, data)
    return bytes(data)


def scene_skip_window(h: ProofHost) -> None:
    def prepare():
        h.bind(0)
        h.glEnable(0x0C11)
        for x in range(WIDTH):
            h.glScissor(x, 0, 1, HEIGHT)
            h.glClearColor(x / 64, 1 - x / 64, 0.5, 1)
            h.glClear(0x4000)
        h.glDisable(0x0C11)
        if len(set(read_bound(h))) < 20:
            raise base.Unavailable("the pixels of the window could not be read")
        return lambda: read_bound(h)

    skipped_target(h, "window-framebuffer", prepare)


def scene_skip_display_list(h: ProofHost) -> None:
    image = h.image()

    def end() -> None:
        h.glEndList()
        # A call of the proxy that went into the list would replay here.
        before = h.snapshot()
        h.glCallList(1)
        if h.snapshot() != before:
            h.problems.append("the display list holds calls of the proxy")

    # Not `boundary`, which reads the image: that would be compiled too.
    if h.case.argument != "first":
        h.warm_up(image)
    before = h.read_image(image)
    h.glNewList(1, 0x1300)
    h.glPushDebugGroup(0x824A, 1, -1, MARKER)
    h.glPopDebugGroup()
    h.skipped["display-list-open"] = 1
    end()
    if h.read_image(image) != before:
        h.problems.append("the image changed")
    h.note_errors("display list")
    if h.case.argument != "first":
        h.skip_then_recover(image, "display-list-open")
        return
    h.present("present after a skip")
    h.warm_up(image, 3)
    h.frame(image, "drawn")


def empty_query(h: ProofHost) -> int:
    query = h.gen(h.glGenQueries)
    h.glBeginQuery(SAMPLES_PASSED, query)
    h.glEndQuery(SAMPLES_PASSED)
    return query


def scene_skip_conditional(h: ProofHost) -> None:
    query = empty_query(h)
    skipped_once(
        h,
        "conditional-rendering",
        h.image(),
        lambda: h.glBeginConditionalRender(query, 0x8E13),
        h.glEndConditionalRender,
    )


def scene_skip_conditional_in_list(h: ProofHost) -> None:
    """Nobody can know any more whether it is active: off in every context."""
    image, query = h.image(), empty_query(h)
    h.warm_up(image)
    h.frame(image, "drawn")
    h.glNewList(1, 0x1300)
    h.glBeginConditionalRender(query, 0x8E13)
    h.glEndConditionalRender()
    h.glEndList()
    for _ in range(12):
        h.frame(image, "conditional-rendering-unknown")
    old = h.ctx
    second = h.second_context()
    h.show((h.window, h.dc), second)
    h.contexts.remove(old)
    h.wglDeleteContext(old)
    image = h.image()
    for _ in range(6):
        h.frame(image, "conditional-rendering-unknown")


def scene_skip_transform_feedback(h: ProofHost) -> None:
    vertex = h.vertex_source.replace("{ gl_Position", "{ captured = 7.0; gl_Position").replace(
        "void main", "out float captured; void main"
    )
    program = h.link(vertex, "#version 450 core\nout vec4 c; void main() { c = vec4(0); }", b"captured")
    buffer = h.gen(h.glGenBuffers)
    h.glBindBufferBase(0x8C8E, 0, buffer)
    h.glBufferData(0x8C8E, 64, b"\0" * 64, 0x88E4)

    def begin() -> None:
        h.glUseProgram(program)
        h.glEnable(SWITCHES["rasterizer_discard"])
        h.glBeginTransformFeedback(4)

    def end() -> None:
        h.glDrawArrays(4, 0, 3)
        h.glEndTransformFeedback()
        h.glDisable(SWITCHES["rasterizer_discard"])
        data = (FLOAT * 16)()
        h.glGetBufferSubData(0x8C8E, 0, 64, data)
        h.values["captured"] = list(data)
        if list(data[:4]) != [7.0, 7.0, 7.0, 0.0]:
            h.problems.append(f"transform feedback captured {list(data[:4])}")

    skipped_once(h, "transform-feedback-active", h.image(), begin, end)


def scene_skip_feedback_mode(h: ProofHost) -> None:
    data = (FLOAT * 256)()

    def begin() -> None:
        h.glFeedbackBuffer(256, 0x0600, data)
        h.glRenderMode(0x1C01)

    def end() -> None:
        h.values["feedback"] = h.glRenderMode(0x1C00)

    skipped_once(h, "feedback-or-selection-mode", h.image(), begin, end)


QUERIES = {
    "samples-passed": (0x8914, 0),
    "any-samples": (0x8C2F, 0),
    "any-samples-conservative": (0x8D6A, 0),
    "primitives-generated": (0x8C87, 0),
    "primitives-generated-stream-3": (0x8C87, 3),
    **{f"statistics-{enum:#x}": (enum, 0) for enum in (*range(0x82EE, 0x82F8), 0x887F)},
}


def query_result(h: ProofHost, query: int) -> int:
    value = c.c_uint64()
    h.glGetQueryObjectui64v(query, 0x8866, c.byref(value))
    return value.value


def scene_skip_queries(h: ProofHost) -> None:
    """The pass would change the result, which must be what stock gives."""
    image = h.image()
    chosen = h.case.argument
    target, stream = QUERIES[chosen]
    query = h.gen(h.glGenQueries)
    h.glViewport(0, 0, WIDTH, HEIGHT)

    def begin() -> None:
        h.glBeginQueryIndexed(target, stream, query)
        h.glDrawArrays(4, 0, 3)

    def end() -> None:
        h.glEndQueryIndexed(target, stream)
        h.values[chosen] = query_result(h, query)

    skipped_once(h, "host-query-open", image, begin, end)


def scene_host_timer(h: ProofHost) -> None:
    """An open GL_TIME_ELAPSED query is allowed, and still works."""
    image = h.image()
    query = h.gen(h.glGenQueries)
    h.warm_up(image)
    h.glBeginQuery(TIME_ELAPSED, query)
    h.boundary(image, "drawn")
    h.glEndQuery(TIME_ELAPSED)
    if not query_result(h, query):
        h.problems.append("the host's timer has no result")
    h.present("present")
    h.log_must_hold.append("inside_host_timer=1")


def scene_skip_deleted_program(h: ProofHost) -> None:
    image = h.image()
    program = h.link(h.vertex_source, "#version 450 core\nout vec4 c; void main() { c = vec4(0); }")

    def begin() -> None:
        h.glUseProgram(program)
        h.glDeleteProgram(program)

    def end() -> None:
        # Still current, so it must still draw.
        h.glDrawArrays(4, 0, 3)
        h.note_errors("drawing with the deleted program")
        h.glUseProgram(h.program)
        h.fill(image)

    skipped_once(h, "host-program-deleted-or-unlinked", image, begin, end)


def scene_skip_unlinked_program(h: ProofHost) -> None:
    image = h.image()
    program = h.link(h.vertex_source, "#version 450 core\nout vec4 c; void main() { c = vec4(0); }")

    def begin() -> None:
        h.glUseProgram(program)
        h.glAttachShader(program, h.compile(0x8B30, "#version 450 core\nnot a shader"))
        h.glLinkProgram(program)

    def end() -> None:
        h.glDrawArrays(4, 0, 3)
        h.note_errors("drawing with the unlinked program")
        h.glUseProgram(h.program)
        h.fill(image)

    skipped_once(h, "host-program-deleted-or-unlinked", image, begin, end)


def texture_target(h: ProofHost, target: int, format: int, layout: int, kind: int, attach):
    """A framebuffer on a texture that is not an accepted scene. Returns a
    function that reads all its layers, faces and levels."""
    texel_bytes = 16 if kind == FLOAT_TYPE else 4
    images: list[tuple[int, int, int]] = []  # Target, level, byte count.
    texture = h.gen(h.glGenTextures)
    h.glBindTexture(target, texture)
    if target == TEX_ARRAY:
        images.append((target, 0, WIDTH * HEIGHT * 2 * texel_bytes))
        h.glTexImage3D(target, 0, format, WIDTH, HEIGHT, 2, 0, layout, kind, h.random.randbytes(images[-1][2]))
    else:
        faces = range(0x8515, 0x851B) if target == TEX_CUBE else [target]
        for face in faces:
            for level in range(2):
                side = WIDTH >> level
                images.append((face, level, side * side * texel_bytes))
                h.glTexImage2D(face, level, format, side, side, 0, layout, kind, h.random.randbytes(images[-1][2]))
    h.glTexParameteri(target, 0x813D, 1 if target != TEX_ARRAY else 0)
    h.glBindTexture(target, 0)
    h.glBindFramebuffer(FB, h.gen(h.glGenFramebuffers))
    attach(texture)
    h.require_complete()

    def read() -> bytes:
        result = b""
        h.glBindTexture(target, texture)
        for face, level, count in images:
            data = (BYTE * count)()
            h.glGetTexImage(face, level, layout, kind, data)
            result += bytes(data)
        h.glBindTexture(target, 0)
        return result

    return read


SKIPPED_TEXTURES = {
    "layered": ("unsupported-texture-kind", TEX_ARRAY, 0x8058, RGBA, 0x1401, "layered"),
    "array-layer": ("unsupported-texture-kind", TEX_ARRAY, 0x8058, RGBA, 0x1401, "layer"),
    "cube-face": ("unsupported-texture-kind", TEX_CUBE, 0x8058, RGBA, 0x1401, 0x8515),
    "mip-level": ("mip-level-not-0", TEX_2D, 0x8058, RGBA, 0x1401, "level"),
    "integer-format": ("unsupported-format", TEX_2D, 0x8D7C, 0x8D99, 0x1401, TEX_2D),
    "unlisted-format": ("unsupported-format", TEX_2D, 0x8814, RGBA, 0x1406, TEX_2D),
}


def scene_skip_texture(h: ProofHost) -> None:
    reason, target, format, layout, kind, how = SKIPPED_TEXTURES[h.case.argument]

    def attach(texture: int) -> None:
        if how == "layered":
            h.glFramebufferTexture(FB, COLOR0, texture, 0)
        elif how == "layer":
            h.glFramebufferTextureLayer(FB, COLOR0, texture, 0, 1)
        elif how == "level":
            h.glFramebufferTexture2D(FB, COLOR0, TEX_2D, texture, 1)
        else:
            h.glFramebufferTexture2D(FB, COLOR0, how, texture, 0)

    skipped_target(h, reason, lambda: texture_target(h, target, format, layout, kind, attach))


def scene_skip_two_images(h: ProofHost) -> None:
    def prepare():
        first, second = h.image(), h.image()
        h.attach(COLOR0 + 1, first)
        h.glDrawBuffers(2, (UINT * 2)(COLOR0, COLOR0 + 1))
        h.require_complete()
        return lambda: b"".join(h.read_image(image)[0].tobytes() for image in (first, second))

    skipped_target(h, "not-one-color-image", prepare)


def scene_skip_incomplete(h: ProofHost) -> None:
    image = h.image()
    empty = h.gen(h.glGenFramebuffers)
    skipped_once(h, "incomplete-framebuffer", image, lambda: h.bind(empty), lambda: h.bind(image.framebuffer))


def scene_skip_deleted_image(h: ProofHost) -> None:
    """Another context deletes the scene, which stays attached here."""

    def prepare():
        image = h.image()
        with h.reading():
            h.glDeleteTextures(1, c.byref(UINT(image.name)))
        return lambda: read_bound(h)

    skipped_target(h, "color-image-deleted", prepare)


def scene_skip_no_unit(h: ProofHost) -> None:
    units, sampler = h.ints(0x8B4D)[0], h.gen(h.glGenSamplers)

    def bind(name: int) -> None:
        for unit in range(units - 8, units):
            h.glBindSampler(unit, name)

    skipped_once(h, "no-free-texture-unit", h.image(), lambda: bind(sampler), lambda: bind(0))


def scene_skip_w_scaling(h: ProofHost) -> None:
    """Not 0, so the pass could be distorted. Scaling stays off: NVIDIA's driver
    does not let the proxy ask whether it is on."""
    address = h.wglGetProcAddress(b"glViewportPositionWScaleNV")
    if not address:
        raise RuntimeError("the driver has the extension but not its function")
    scale = c.WINFUNCTYPE(None, UINT, FLOAT, FLOAT)(address)

    def coefficients() -> list[float]:
        return [h.indexed(h.glGetFloati_v, FLOAT, enum, 0, 1)[0] for enum in (0x937D, 0x937E)]

    def end() -> None:
        if coefficients() != [0.25, -0.5]:
            h.problems.append(f"the W scaling of the host became {coefficients()}")
        scale(0, 0.0, 0.0)

    skipped_once(h, "vendor-state", h.image(), lambda: scale(0, 0.25, -0.5), end)


SUBROUTINES = """#version 450 core
subroutine vec4 Choice();
layout(index = 0) subroutine(Choice) vec4 red() { return vec4(1, 0, 0, 1); }
layout(index = 1) subroutine(Choice) vec4 green() { return vec4(0, 1, 0, 1); }
layout(location = 0) subroutine uniform Choice choice;
out vec4 c;
void main() { c = choice(); }
"""


def scene_skip_subroutines(h: ProofHost) -> None:
    """Binding another program would reset the choice that the host made."""
    image = h.image()

    def begin() -> None:
        # A separable program must declare the output again.
        vertex = h.vertex_source.replace("void main", "out gl_PerVertex { vec4 gl_Position; }; void main")
        program = h.link(vertex, SUBROUTINES, separable=h.case.argument == "pipeline")
        if h.case.argument == "pipeline":
            pipeline = h.gen(h.glGenProgramPipelines)
            h.glUseProgramStages(pipeline, 0xFFFFFFFF, program)
            h.glUseProgram(0)
            h.glBindProgramPipeline(pipeline)
        else:
            h.glUseProgram(program)
        h.glUniformSubroutinesuiv(0x8B30, 1, c.byref(UINT(1)))

    def end() -> None:
        chosen = UINT()
        h.glGetUniformSubroutineuiv(0x8B30, 0, c.byref(chosen))
        if chosen.value != 1:
            h.problems.append(f"the host chose subroutine 1, and now has {chosen.value}")
        h.glBindProgramPipeline(0)
        h.glUseProgram(h.program)

    skipped_once(h, "host-program-has-subroutines", image, begin, end)


def scene_skip_old_context(h: ProofHost) -> None:
    image = h.image()
    for _ in range(8):
        h.frame(image, "opengl-older-than-4.5")


# -- the order of boundaries --------------------------------------------------


def scene_missing_marker(h: ProofHost) -> None:
    """One loss, then twice as many frames to qualify again. One more is needed,
    because the pair was let go and the first frame may have started earlier."""
    image = h.image()
    h.warm_up(image)
    h.frame(image, "drawn")
    h.present("frame without a boundary")
    h.warm_up(image, 7)
    h.frame(image, "drawn")
    h.present("frame without a boundary")
    h.warm_up(image, 13)
    h.frame(image, "drawn")
    h.log_must_hold.append("losses=2")


def scene_duplicate_marker(h: ProofHost) -> None:
    """Once per frame: the second boundary only costs the qualification."""
    image = h.image()
    h.warm_up(image)
    h.frame(image, "drawn")
    h.boundary(image, "drawn")
    h.boundary(image, "ignored")
    h.boundary(image, "ignored")
    h.present("present")
    h.warm_up(image, 6)
    h.frame(image, "drawn")
    h.log_must_hold += ["losses=1", "duplicates=2"]


def scene_lockout(h: ProofHost) -> None:
    """No repeated flicker: three losses in ten seconds end it."""
    image = h.image()
    for frames in (FIRST_FRAMES, 7, 13):
        h.warm_up(image, frames)
        h.frame(image, "drawn")
        h.present("frame without a boundary")
    for _ in range(40):
        h.frame(image, "ignored")
    h.log_must_hold.append("proof pass stopped until the next launch")


def scene_failed_present(h: ProofHost) -> None:
    """A present that failed does not end the frame."""
    image = h.image()
    h.warm_up(image)
    h.boundary(image, "drawn")
    h.fail_to_present()
    h.boundary(image, "ignored")
    h.present("present")
    h.log_must_hold.append("duplicates=1")


def scene_other_label(h: ProofHost) -> None:
    """Labels that only look like the boundary, then one with a length."""
    image = h.image()
    for label in (MARKER + b"x", MARKER[:-1], b"", b"RtzCanary"):
        h.frame(image, "ignored", label=label)
    h.frame(image, "ignored", label=MARKER, length=5)
    for _ in range(FIRST_FRAMES):
        h.frame(image, "rehearsed", label=MARKER + b" and more", length=len(MARKER))
    h.frame(image, "drawn")


def scene_resize(h: ProofHost) -> None:
    """Another size, sample count or format every frame, without a loss."""
    h.warm_up(h.image())
    for size in ((40, 8), (8, 40), (1, 1), (64, 64)):
        for samples in (0, 4):
            h.frame(h.image("rgba8", samples, width=size[0], height=size[1]), "drawn")
    h.log_must_hold.append("losses=0")


def scene_second_window(h: ProofHost) -> None:
    """Another window of the same context never draws, and never disturbs."""
    image = h.image()
    h.warm_up(image)
    first, other = (h.window, h.dc), h.new_window()
    h.show(other)
    h.touch_window(image.framebuffer)
    h.show(first)
    for _ in range(3):
        h.frame(image, "drawn")
        h.show(other)
        h.frame(image, "other-context-or-window")
        h.show(first)
    h.frame(image, "drawn")
    h.log_must_hold.append("losses=0")


def scene_replaced_window(h: ProofHost) -> None:
    """The first window stops presenting: after 300 presents, the new one is
    followed, and must qualify again."""
    image = h.image()
    h.warm_up(image)
    h.frame(image, "drawn")
    h.show(h.new_window())
    for index in range(299):
        h.touch_window(image.framebuffer)
        h.present(f"present {index} elsewhere")
    h.frame(image, "other-context-or-window")
    h.warm_up(image, 7)
    h.frame(image, "drawn")


def scene_replaced_context(h: ProofHost) -> None:
    """The context is deleted, and another one takes over in the same window."""
    image = h.image()
    h.warm_up(image)
    h.frame(image, "drawn")
    old, second = h.ctx, h.second_context()
    h.show((h.window, h.dc), second)
    h.contexts.remove(old)
    if not h.wglDeleteContext(old):
        h.problems.append("the context was not deleted")
    image = h.image(samples=4)
    h.warm_up(image, 7)
    h.frame(image, "drawn")


# --------------------------------------------------------------------------
# Cases
# --------------------------------------------------------------------------


@dataclass(frozen=True)
class Case(base.Case):
    modes: tuple[str, ...] = ("stock", "tint")
    argument: str = ""
    # Of one vendor. --require-all accepts that another driver does not have it.
    needs_extension: str | None = None


ALL_PASSES = ("stock", "off", "identity", "tint")


def skip_cases() -> list[Case]:
    names = {
        "window": {},
        "display-list": {},
        "display-list-first": {"scene": "display-list", "argument": "first"},
        "conditional": {},
        "conditional-in-list": {},
        "transform-feedback": {},
        "feedback-mode": {},
        "deleted-program": {},
        "unlinked-program": {},
        "subroutines": {},
        "subroutines-in-pipeline": {"scene": "subroutines", "argument": "pipeline"},
        "w-scaling": {"needs_extension": "GL_NV_clip_space_w_scaling"},
        "two-images": {},
        "incomplete": {},
        "deleted-image": {},
        "no-unit": {},
        "old-context": {"version": (4, 4), "mesa_env": {"MESA_GL_VERSION_OVERRIDE": "4.4COMPAT"}},
    }
    cases = []
    for name, more in names.items():
        scene = more.pop("scene", name)
        cases.append(Case(f"skip-{name}", "skip_" + scene.replace("-", "_"), **more))
    cases += [Case(f"skip-{name}", "skip_texture", argument=name) for name in SKIPPED_TEXTURES]
    cases += [Case(f"skip-query-{name}", "skip_queries", argument=name) for name in QUERIES]
    return cases


CASES = [
    Case("hostile-compatibility", "hostile", modes=ALL_PASSES),
    Case("hostile-core", "hostile", profile=CORE, modes=ALL_PASSES),
    Case("formats-compatibility", "formats", modes=ALL_PASSES),
    Case("formats-core", "formats", profile=CORE, modes=ALL_PASSES),
    Case("hud", "hud", modes=ALL_PASSES),
    Case("other-attachments", "other_attachments", modes=ALL_PASSES),
    Case("nothing-selected", "no_pass", modes=("stock", "off", "no-boundary", "disabled")),
    Case("with-tracer", "plain", modes=("stock", "off-trace", "tint-trace")),
    Case("host-timer", "host_timer"),
    *skip_cases(),
    Case("missing-marker", "missing_marker"),
    Case("duplicate-marker", "duplicate_marker"),
    Case("lockout", "lockout"),
    Case("failed-present", "failed_present"),
    Case("other-label", "other_label"),
    Case("resize", "resize", modes=("stock", "identity", "tint")),
    Case("second-window", "second_window"),
    Case("replaced-window", "replaced_window"),
    Case("replaced-context", "replaced_context"),
]

# --------------------------------------------------------------------------
# Negative controls
# --------------------------------------------------------------------------

# Entries of the guard whose removal changes no pixel on llvmpipe. ADR 0003 §5
# asks to record them. If a driver does show a difference, the control passes.
NO_DEPTH = "the framebuffer of the proxy has no depth or stencil image"
NOT_INDEXED = "the pass has no index buffer"
DEFENSIVE = {
    "depth_test": NO_DEPTH,
    "stencil_test": NO_DEPTH,
    "depth_clamp": "the triangle is inside the depth range",
    "primitive_restart": NOT_INDEXED,
    "primitive_restart_fixed_index": NOT_INDEXED,
    "dither": "llvmpipe does not dither these formats",
    "polygon_smooth": "llvmpipe draws the same triangle",
    "polygon_stipple": "some llvmpipe versions ignore the pattern, for the host too",
    "sample_shading": "gl_SampleID already asks for one run per sample",
    "clip_distances": "llvmpipe ignores distances that the shader does not write",
    "clip_control": "the triangle covers everything either way, and is never culled",
}

GUARDED = [
    *SWITCHES,
    *COMPAT_SWITCHES,
    "clip_distances",
    "viewport",
    "color_mask",
    "scissor_test",
    "blend",
    "polygon_mode",
    "clip_control",
    "clamp_fragment_color",
    "query_buffer",
]
# The pass cannot work at all without these, so only their restoration is tried.
RESTORED = ["texture", "active_texture", "draw_framebuffer", "read_framebuffer", "program", "vertex_array"]


def guard_entries_in_source() -> set[str]:
    source = pathlib.Path(__file__).resolve().parent.parent / "src" / "proof"
    text = "".join((source / name).read_text(encoding="utf-8") for name in ("guard.rs", "pass.rs"))
    return set(re.findall(r'(?:off|sets|restores)\("(\w+)"', text))


# --------------------------------------------------------------------------
# Child process
# --------------------------------------------------------------------------

LOG_PROBLEM = "log: "
SUMMARY = re.compile(r"proof pass \w+: (drawn=.*)")


def log_problem(h: ProofHost) -> str | None:
    """Compare the last line of counts with what the scene asked for."""
    log = pathlib.Path("rtzwift.log")
    if not h.proof:
        time.sleep(SETTLE_SECONDS)  # Unwanted output must have time to appear.
        text = read_text(log) or ""
        return "the log speaks of a proof pass" if "proof pass" in text else None
    expected = [f"{name}={count}" for name, count in h.counts.items()]
    expected += [f"skipped[{reason}]={count}" for reason, count in h.skipped.items()]
    deadline = time.monotonic() + TIMEOUT_SECONDS
    while True:
        expired = time.monotonic() >= deadline
        text = read_text(log) or ""
        lines = SUMMARY.findall(text)
        words = lines[-1].split() if lines else []
        skips = sum(word.startswith("skipped[") for word in words)
        missing = [item for item in expected if item not in words]
        missing += [item for item in h.log_must_hold if item not in text]
        if not missing and skips == len(h.skipped):
            return None
        if expired:
            return f"expected {missing or 'no other skip'} in the last counts: {' '.join(words) or 'none'}"
        time.sleep(0.02)


def child_main(argv: list[str]) -> int:
    dll, case_name, mode = argv
    case = next(case for case in CASES if case.name == case_name)
    result: dict = {}
    try:
        host = ProofHost(dll, case, mode)
        host.log_must_hold = []
        if case.needs_extension:
            names = {host.glGetStringi(0x1F03, i).decode() for i in range(host.ints(0x821D)[0])}
            if case.needs_extension not in names:
                raise base.Unavailable(f"the driver has no {case.needs_extension}")
        result.update(version=host.version_text, renderer=host.renderer)
        globals()[f"scene_{case.scene}"](host)
        host.note_errors("end")
        host.close()
        if mode != "stock" and (problem := log_problem(host)):
            host.problems.append(LOG_PROBLEM + problem)
        if mode.endswith("-trace"):
            problem = base.wait_for_text("rtzwift-frame-trace-f6.txt", ["[coverage]", "unwrapped_wgl_proc_count="])
            host.problems += [problem] if problem else []
        result.update(problems=host.problems, values=host.values, notes=host.notes)
    except base.Unavailable as reason:
        result["unavailable"] = str(reason)
    except Exception as error:  # noqa: BLE001 - reported by the parent
        result["exception"] = f"{type(error).__name__}: {error}"
    print(base.RESULT_PREFIX + json.dumps(result), flush=True)
    return 0


# --------------------------------------------------------------------------
# Parent process
# --------------------------------------------------------------------------


def run_child(
    options: base.Options,
    case: Case,
    mode: str,
    fault: str | None = None,
    script: str = __file__,
    arguments: tuple[str, ...] = (),
) -> dict:
    """Another script that shares this host gives its own path and arguments."""
    case_dir = pathlib.Path(tempfile.mkdtemp(prefix=f"{case.name}-{mode}-", dir=options.work_dir))
    dll = options.system_dll
    if MODES[mode] is not None:
        shutil.copy2(options.proxy_dll, case_dir / "opengl32.dll")
        (case_dir / "config.toml").write_text(MODES[mode], encoding="ascii")
        dll = base.child_path(case_dir / "opengl32.dll")
    script = base.child_path(pathlib.Path(script).resolve())
    environment = {**os.environ, **case.mesa_env}
    environment.pop("RTZ_GUARD_FAULT", None)
    if fault:
        environment["RTZ_GUARD_FAULT"] = fault
    try:
        process = subprocess.run(
            [*options.child_python, "-B", script, "--child", dll, case.name, mode, *arguments],
            cwd=case_dir,
            env=environment,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            errors="replace",
            timeout=options.child_timeout,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return {"exception": f"no result after {options.child_timeout:g} s"}
    lines = [x for x in process.stdout.splitlines() if x.startswith(base.RESULT_PREFIX)]
    if process.returncode != 0 or len(lines) != 1:
        detail = process.stderr.strip()[-300:]
        return {"exception": f"exit code {process.returncode}, {len(lines)} results: {detail}"}
    result = json.loads(lines[0][len(base.RESULT_PREFIX) :])
    traces = [path.read_text(encoding="utf-8", errors="replace") for path in case_dir.glob("rtzwift-frame-trace-*.txt")]
    # The calls of the traced frame, without what the tracer measured.
    result["traced"] = [re.findall(r"^seq=\d+ count=\d+ \S+", text, re.M) for text in traces]
    log = case_dir / "rtzwift.log"
    result["log"] = log.read_text(encoding="utf-8", errors="replace") if log.exists() else ""
    result["directory"] = str(case_dir)
    return result


def problems_of(result: dict) -> list[str]:
    return [result["exception"]] if "exception" in result else list(result["problems"])


def judge(case: Case, results: dict[str, dict], expected_sha: str | None) -> dict:
    stock = results["stock"]
    report: dict = {"case": case.name, "status": "passed", "failures": []}
    if "unavailable" in stock:
        return {**report, "status": "unavailable", "detail": stock["unavailable"]}
    report.update(version=stock.get("version"), renderer=stock.get("renderer"), notes={})
    for mode, result in results.items():
        failures = problems_of(result)
        if not failures:
            report["notes"][mode] = result["notes"]
            if result["values"] != stock.get("values"):
                failures.append(f"the host got {result['values']}, stock gave {stock.get('values')}")
            if mode not in ("stock", "disabled") and expected_sha and f"({expected_sha})" not in result["log"]:
                failures.append(f"rtzwift.log does not name build {expected_sha}")
            if mode.endswith("-trace"):
                (traced,) = result["traced"] or [[]]
                if not traced or traced != results["off-trace"].get("traced", [None])[0]:
                    failures.append("the traced calls are not those of the host alone")
        report["failures"] += [{"mode": mode, "detail": text} for text in failures]
    if report["failures"]:
        report["status"] = "failed"
    return report


def run_cases(options: base.Options, cases: list[Case], jobs: int, expected_sha: str | None) -> list[dict]:
    reports = []
    with concurrent.futures.ThreadPoolExecutor(jobs) as pool:
        futures = [{mode: pool.submit(run_child, options, case, mode) for mode in case.modes} for case in cases]
        for case, runs in zip(cases, futures, strict=True):
            report = judge(case, {mode: future.result() for mode, future in runs.items()}, expected_sha)
            reports.append(report)
            print(f"{report['status'].upper():14}{case.name}", flush=True)
            if "detail" in report:
                print(f"    {report['detail']}")
            for failure in report["failures"][:6]:
                print(f"    {failure['mode']}: {failure['detail']}")
    return reports


def try_fault(options: base.Options, case: Case, fault: str) -> tuple[list[str], str | None]:
    """What the first pass that notices the fault says about the image, the
    state or the GL errors; or why the run itself proves nothing."""
    for mode in ("identity", "tint"):
        result = run_child(options, case, mode, fault)
        if "problems" not in result:
            return [], result.get("exception") or result.get("unavailable") or "no result"
        if problems := [text for text in result["problems"] if not text.startswith(LOG_PROBLEM)]:
            return problems, None
        if result["problems"]:
            return [], result["problems"][0]
    return [], None


def negative_controls(options: base.Options, jobs: int) -> int:
    """Break one entry of the guard at a time: the hostile case must notice."""
    known = {*GUARDED, *RESTORED}
    if (found := guard_entries_in_source()) != known:
        print(f"FAILED        entries without a control, or unknown: {sorted(found ^ known)}")
        return 1
    case = next(case for case in CASES if case.name == "hostile-compatibility")
    failed = 0
    with concurrent.futures.ThreadPoolExecutor(jobs) as pool:
        names = [f"remove:{name}" for name in GUARDED] + [f"keep:{name}" for name in (*GUARDED, *RESTORED)]
        runs = {name: pool.submit(try_fault, options, case, name) for name in ["", *names]}
        for name, future in runs.items():
            problems, broken = future.result()
            action, _, entry = name.partition(":")
            shown = problems[0][:150] if problems else "nothing noticed"
            if broken:
                status, shown, name = "FAILED", broken[:300], name or "no fault"
            elif not name:
                status, name = ("FAILED" if problems else "PASSED"), "no fault"
            elif problems:
                status = "PASSED"
            elif action == "remove" and entry in DEFENSIVE:
                status, shown = "DEFENSIVE", DEFENSIVE[entry]
            else:
                status = "FAILED"
            failed += status == "FAILED"
            print(f"{status:14}{name}: {shown}", flush=True)
    return 1 if failed else 0


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("proxy_dll", type=pathlib.Path, help="path to the built rtzwift.dll")
    parser.add_argument("--system-dll", default=None, help="stock opengl32.dll (default: the Windows system one)")
    parser.add_argument("--case", action="append", choices=[case.name for case in CASES], help="run only this case")
    parser.add_argument("--expected-sha", help="build revision that rtzwift.log must name")
    parser.add_argument("--expect-renderer", help="fail unless GL_RENDERER contains this text")
    parser.add_argument("--require-all", action="store_true", help="treat unavailable cases as failures, except those of one vendor's extension")
    parser.add_argument("--negative-controls", action="store_true", help="only break the guard of a guard-faults DLL")
    parser.add_argument("--json", type=pathlib.Path, metavar="FILE", help="also write a machine-readable report")
    parser.add_argument("--jobs", type=int, default=min(4, os.cpu_count() or 1), help="parallel child processes")
    parser.add_argument("--child-timeout", type=float, default=90, metavar="SECONDS")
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
    has_faults = b"RTZ_GUARD_FAULT" in args.proxy_dll.read_bytes()
    if has_faults != args.negative_controls:
        print("--negative-controls needs a guard-faults DLL, and every other run refuses one", file=sys.stderr)
        return 2
    system_root = os.environ.get("SystemRoot", r"C:\windows")
    started = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="rtz-proof-", ignore_cleanup_errors=True) as work_dir:
        options = base.Options(
            proxy_dll=args.proxy_dll.resolve(),
            system_dll=args.system_dll or rf"{system_root}\System32\opengl32.dll",
            child_python=args.child_python,
            child_timeout=args.child_timeout,
            work_dir=pathlib.Path(work_dir),
        )
        if args.negative_controls:
            return negative_controls(options, args.jobs)
        cases = [case for case in CASES if not args.case or case.name in args.case]
        reports = run_cases(options, cases, args.jobs, args.expected_sha)

    renderers = sorted({r["renderer"] for r in reports if r.get("renderer")})
    versions = sorted({r["version"] for r in reports if r.get("version")})
    counts = {name: sum(r["status"] == name for r in reports) for name in ("passed", "unavailable", "failed")}
    problems = []
    if args.expect_renderer and not (renderers and all(args.expect_renderer in name for name in renderers)):
        problems.append(f"expected renderer {args.expect_renderer!r}, got {renderers}")
    optional = {case.name for case in CASES if case.needs_extension}
    missing = [r["case"] for r in reports if r["status"] == "unavailable" and r["case"] not in optional]
    if args.require_all and missing:
        problems.append(f"could not run: {', '.join(missing)}")
    print("\nOpenGL: " + "; ".join(versions) + "\nRenderer: " + "; ".join(renderers))
    print(", ".join(f"{count} {status}" for status, count in counts.items() if count) or "no cases")
    for problem in problems:
        print(f"FAILED        {problem}")
    exit_code = 1 if counts["failed"] or problems else 0
    if args.json:
        summary = {
            "report_version": REPORT_VERSION,
            "evidence_level": "A",
            "exit_code": exit_code,
            "proxy_sha256": base.hashlib.sha256(args.proxy_dll.read_bytes()).hexdigest(),
            "expected_build": args.expected_sha,
            "gl_versions": versions,
            "renderers": renderers,
            "seconds": round(time.monotonic() - started, 1),
            "counts": counts,
            "problems": problems,
            "cases": reports,
        }
        args.json.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    return exit_code


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
