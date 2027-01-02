#!/usr/bin/env python3
"""Look at the passes of the compiled proxy DLL on a procedural road scene,
without Zwift, and check them.

For each view of scripts/lab_scene.py, one frame is drawn by the system
opengl32.dll alone, then by the proxy with each pass: 3D scene, boundary, HUD.
The passes are those of the DLL itself, never a copy. --out receives the images:

* <view>-stock.png and <view>-<pass>.png: the frame, with the HUD;
* <view>-<pass>-change.png: what the pass changed in the scene, without the HUD;
* <view>-depth.png: the depth of the scene, near in white.

It fails if the scene is not the same bit for bit in each run, if a pass does not
compute what it should, if the HUD is touched, or if the OpenGL state changes. It
also prints what each pass costs. On a software driver, that is not a GPU cost.

This is level A evidence for the driver it ran on. It proves nothing about Zwift.

--self-test breaks the result in several ways: each must be noticed.

Exit codes: 0 all checks passed, 1 a check failed, 2 invalid usage.
"""

from __future__ import annotations

import argparse
import ctypes as c
import hashlib
import json
import math
import operator
import os
import pathlib
import re
import shlex
import struct
import sys
import tempfile
import zlib

import lab_scene
import test_gl_host as base
import test_gl_proof as proof
from test_gl_host import COLOR_BIT, DRAW_FB, FB, FLOAT, INT, NEAREST, RGBA, RGBA8, TEX_2D, UBYTE, UINT

REPORT_VERSION = 1
PASSES = ("identity", "tint")
CASE = proof.Case("lab", "")
# Frames drawn by the pass before the measure, so that the driver is warm.
WARM_FRAMES = 8
WINDOW_SIZE = (160, 120)  # Inside the small window of the host.
SOFTWARE_RENDERERS = ("llvmpipe", "softpipe", "GDI Generic")

MODERN = {
    "glDrawArraysInstanced": (None, UINT, INT, INT, INT),
    "glUniformMatrix4fv": (None, INT, INT, c.c_ubyte, c.c_void_p),
    "glUniform4f": (None, INT, FLOAT, FLOAT, FLOAT, FLOAT),
    "wglSwapIntervalEXT": (INT, INT),
}

# --------------------------------------------------------------------------
# Shaders of the host. They draw the scene, never an effect.
# --------------------------------------------------------------------------

SOLID_VERTEX = """#version 450 core
struct Solid { vec4 rows[3]; vec4 color; };
layout(std430, binding = 0) readonly buffer Solids { Solid solids[]; };
layout(location = 0) uniform mat4 view_projection;
layout(location = 1) uniform int first;
layout(location = 2) uniform int kind;  // 0 box, 1 leaf, 2 ball
out vec3 position;
out vec3 normal;
out vec2 leaf;
flat out vec4 color;

const vec2 QUAD[6] = vec2[](vec2(0, 0), vec2(1, 0), vec2(1, 1), vec2(0, 0), vec2(1, 1), vec2(0, 1));

void main() {
    Solid solid = solids[first + gl_InstanceID];
    vec2 corner = QUAD[gl_VertexID % 6];
    vec3 local, direction;
    leaf = corner * 2.0 - 1.0;
    if (kind == 0) {
        int face = gl_VertexID / 6, axis = face / 2;
        float side = float(face % 2) * 2.0 - 1.0;
        direction = vec3(0);
        direction[axis] = side;
        local = direction * 0.5;
        local[(axis + 1) % 3] = corner.x - 0.5;
        local[(axis + 2) % 3] = corner.y - 0.5;
    } else if (kind == 1) {
        local = vec3(corner - 0.5, 0);
        direction = vec3(0, 0, 1);
    } else {
        ivec2 cell = ivec2(gl_VertexID / 6 % 16, gl_VertexID / 96);
        vec2 angles = (vec2(cell) + corner) * vec2(6.2831853 / 16.0, 3.14159265 / 8.0);
        direction = vec3(sin(angles.y) * cos(angles.x), cos(angles.y), sin(angles.y) * sin(angles.x));
        local = direction * 0.5;
    }
    mat3 axes = transpose(mat3(solid.rows[0].xyz, solid.rows[1].xyz, solid.rows[2].xyz));
    position = axes * local + vec3(solid.rows[0].w, solid.rows[1].w, solid.rows[2].w);
    normal = transpose(inverse(axes)) * direction;
    color = solid.color;
    gl_Position = view_projection * vec4(position, 1);
}
"""
SOLID_FRAGMENT = """#version 450 core
layout(location = 2) uniform int kind;
layout(location = 3) uniform vec4 eye;
in vec3 position;
in vec3 normal;
in vec2 leaf;
flat in vec4 color;
layout(location = 0) out vec4 result;

float grain(vec2 p) {
    uvec2 cell = uvec2(ivec2(floor(p)) + 100000);
    uint n = cell.x * 1597334677u ^ cell.y * 3812015801u;
    n = (n ^ n >> 15) * 2246822519u;
    return float(n >> 24) / 255.0;
}

void main() {
    if (kind == 1 && dot(leaf * vec2(1.0, 1.8), leaf) > 0.9) discard;
    vec3 n = normalize(normal);
    if (kind == 1 && n.y < 0.0) n = -n;
    vec3 albedo = color.rgb;
    float away = distance(position, eye.xyz);
    if (color.a > 0.0) albedo *= 1.0 + 0.5 * (grain(position.xz * 50.0) - 0.5) * exp(-away * 0.08);
    vec3 sun = max(dot(n, normalize(vec3(-0.5, 0.75, 0.35))), 0.0) * vec3(1.9, 1.7, 1.4);
    vec3 sky = mix(vec3(0.25, 0.24, 0.20), vec3(0.50, 0.60, 0.75), n.y * 0.5 + 0.5);
    vec3 light = mix(vec3(0.62, 0.72, 0.84), albedo * (sun + sky), exp(-away * 0.006));
    result = vec4(pow(min(light, vec3(1)), vec3(1.0 / 2.2)), 1);
}
"""
SKY_FRAGMENT = """#version 450 core
layout(location = 0) uniform vec4 size;
layout(location = 0) out vec4 result;
void main() {
    float height = gl_FragCoord.y / size.y;
    result = vec4(mix(vec3(0.82, 0.88, 0.94), vec3(0.26, 0.47, 0.78), smoothstep(0.45, 1.1, height)), 1);
}
"""
HUD_FRAGMENT = """#version 450 core
layout(location = 0) uniform vec4 color;
layout(location = 0) out vec4 result;
void main() { result = color; }
"""

# --------------------------------------------------------------------------
# Child process: every view, in one mode
# --------------------------------------------------------------------------


class Lab(proof.ProofHost):
    def __init__(self, dll: str, mode: str, width: int, height: int) -> None:
        super().__init__(dll, CASE, mode)
        for name, (ret, *args) in MODERN.items():
            address = self.wglGetProcAddress(name.encode())
            if not address or address in (1, 2, 3, 2**64 - 1):
                raise RuntimeError(f"the driver has no {name}")
            setattr(self, name, c.WINFUNCTYPE(ret, *args)(address))
        # With VSync, the first OpenGL query of a frame can wait for the screen,
        # and the proxy would count that wait as its own time.
        if not self.wglSwapIntervalEXT(0):
            raise RuntimeError("the driver refused to turn VSync off")
        self.log_must_hold: list[str] = []
        self.width, self.height = width, height
        self.color, depth = self.gen(self.glGenTextures), self.gen(self.glGenTextures)
        for name, *storage in (
            (self.color, RGBA8, width, height, 0, RGBA, UBYTE),
            (depth, 0x88F0, width, height, 0, 0x84F9, 0x84FA),  # Depth 24, stencil 8
        ):
            self.glBindTexture(TEX_2D, name)
            self.glTexImage2D(TEX_2D, 0, *storage, None)
            self.glTexParameteri(TEX_2D, 0x2801, NEAREST)
        self.glBindTexture(TEX_2D, 0)
        self.framebuffer = self.fbo(self.color)
        self.glFramebufferTexture2D(FB, 0x821A, TEX_2D, depth, 0)
        self.require_complete()
        self.solid_program = self.link(SOLID_VERTEX, SOLID_FRAGMENT)
        self.sky_program = self.link(self.vertex_source, SKY_FRAGMENT)
        self.hud_program = self.link(self.vertex_source, HUD_FRAGMENT)
        self.glBindBufferBase(0x90D2, 0, self.gen(self.glGenBuffers))
        self.note_errors("set-up")

    def load(self, view: lab_scene.View) -> None:
        self.view = view
        data, self.ranges = lab_scene.build(view.seconds).ranges()
        self.glBufferData(0x90D2, len(data), data, 0x88E4)
        matrix = lab_scene.view_projection(view, self.width / self.height)
        self.matrix = (FLOAT * 16)(*matrix)

    def draw_scene(self) -> None:
        self.glBindFramebuffer(FB, self.framebuffer)
        self.glViewport(0, 0, self.width, self.height)
        self.glDisable(0x0BE2)  # GL_BLEND
        self.glUseProgram(self.sky_program)
        self.glUniform4f(0, self.width, self.height, 0, 0)
        self.glDrawArrays(4, 0, 3)
        self.glClear(0x0100)
        self.glEnable(0x0B71)  # GL_DEPTH_TEST
        self.glUseProgram(self.solid_program)
        self.glUniformMatrix4fv(0, 1, 0, self.matrix)
        self.glUniform4f(3, *self.view.eye, 0)
        for index, (kind, first, count) in enumerate(self.ranges):
            self.glUniform1i(1, first)
            self.glUniform1i(2, index)
            self.glDrawArraysInstanced(4, 0, lab_scene.VERTICES[kind], count)
        self.glDisable(0x0B71)

    def draw_hud(self) -> None:
        self.glEnable(0x0BE2)
        self.glBlendFunc(0x0302, 0x0303)
        self.glUseProgram(self.hud_program)
        for part in lab_scene.hud(self.width, self.height):
            # The viewport cuts the triangle to the rectangle.
            self.glViewport(part.x, part.y, part.width, part.height)
            self.glUniform4f(0, *part.color)
            self.glDrawArrays(4, 0, 3)

    def frames(self, count: int, outcome: str) -> None:
        """Without the HUD and without reading anything back."""
        for _ in range(count):
            self.draw_scene()
            self.glPushDebugGroup(0x824A, 1, -1, proof.MARKER)
            self.glPopDebugGroup()
            self.show_frame()
            self.counts[outcome] += 1

    def show_frame(self) -> None:
        """Present it in the window, as an application does. Mesa on Windows
        refuses to swap a window that nothing was drawn to since the last swap."""
        self.glBindFramebuffer(DRAW_FB, 0)
        self.glBlitFramebuffer(0, 0, self.width, self.height, 0, 0, *WINDOW_SIZE, COLOR_BIT, NEAREST)
        self.present("present")

    def pixels_now(self, layout: int = RGBA, type: int = UBYTE, size: int = 4) -> bytes:
        # A readback that writes nothing must not look like an image.
        data = c.create_string_buffer(b"\x7b" * (self.width * self.height * size), self.width * self.height * size)
        self.glPixelStorei(0x0D05, 1)
        self.glReadPixels(0, 0, self.width, self.height, layout, type, data)
        return data.raw


def child_main(argv: list[str]) -> int:
    dll, _, mode, size, views, frames, hud_first = argv
    result: dict = {"problems": []}
    try:
        h = Lab(dll, mode, *map(int, size.split("x")))
        result.update(version=h.version_text, renderer=h.renderer, scenes={})
        h.load(lab_scene.VIEWS[views.split(",")[0]])
        # Stock has nothing to warm up or to measure.
        if h.proof:
            h.frames(proof.FIRST_FRAMES, "rehearsed")
            h.frames(WARM_FRAMES + int(frames), "drawn")
        for view in views.split(","):
            h.load(lab_scene.VIEWS[view])
            h.draw_scene()
            before = h.pixels_now()
            result["scenes"][view] = hashlib.sha256(before).hexdigest()
            if mode == "stock":
                depth = h.pixels_now(0x1902, 0x1403, 2)
                pathlib.Path(f"{view}-depth.bin").write_bytes(depth)
            if hud_first == "1":
                h.draw_hud()
            h.mark()
            h.counts["drawn"] += 1
            pathlib.Path(f"{view}-scene.bin").write_bytes(h.pixels_now())
            if hud_first != "1":
                h.draw_hud()
            pathlib.Path(f"{view}-frame.bin").write_bytes(h.pixels_now())
            h.show_frame()
        h.note_errors("end")
        h.close()
        if mode != "stock" and (problem := proof.log_problem(h)):
            h.problems.append(proof.LOG_PROBLEM + problem)
        result["problems"] = h.problems
    except Exception as error:  # noqa: BLE001 - reported by the parent
        result = {"exception": f"{type(error).__name__}: {error}"}
    print(base.RESULT_PREFIX + json.dumps(result), flush=True)
    return 0


# --------------------------------------------------------------------------
# Checks. They compare the distinct combinations of bytes, channel by channel,
# which stays quick at 4K without a library.
# --------------------------------------------------------------------------


def expected_value(name: str, channel: int, old: int) -> tuple[float, float]:
    """What a pass makes of a stored byte, and the accepted error. A new pass
    adds its own rule here."""
    if name == "tint" and channel != 3:
        return (old + (0 if channel == 1 else 255)) / 2, 0.75
    return old, 0


def scene_problem(name: str, before: bytes, after: bytes) -> str | None:
    for channel in range(4):
        pairs = set(zip(before[channel::4], after[channel::4], strict=True))
        if channel != 3 and len({old for old, _ in pairs}) < 100:
            return "the scene is too uniform to prove anything"
        for old, new in sorted(pairs):
            expected, tolerance = expected_value(name, channel, old)
            if abs(new - expected) > tolerance:
                return f"the pass made {new} of {old} in {'RGBA'[channel]}, expected {expected:g}"
    return None


def hud_problem(kinds: bytes, before: bytes, after: bytes, stock: bytes, frame: bytes) -> str | None:
    """The HUD over the changed scene, against the HUD over the stock scene."""
    seen = set()
    for channel in range(4):
        images = (image[channel::4] for image in (before, after, stock, frame))
        for kind, b, a, s, f in sorted(set(zip(kinds, *images, strict=True))):
            seen.add(kind)
            if kind == lab_scene.OPAQUE:
                expected, tolerance, name = s, 0, "opaque HUD"
            elif kind == lab_scene.TRANSLUCENT:
                expected, tolerance, name = s + (1 - lab_scene.HUD_ALPHA) * (a - b), 1.01, "translucent HUD"
            else:
                expected, tolerance, name = a, 0, "scene beside the HUD"
            if abs(f - expected) > tolerance:
                return f"{name}: {f} in {'RGBA'[channel]}, expected {expected:g}"
    return None if len(seen) == 3 else "the HUD lacks an opaque or a translucent part"


def judge(name: str, views: list[str], stock: dict, result: dict, kinds: bytes) -> list[str]:
    failures = proof.problems_of(result)
    if "exception" in result:
        return failures
    for view in views:
        if result["scenes"][view] != stock["scenes"][view]:
            failures.append(f"{view}: the scene before the pass is not the stock one")
            continue
        before, stock_frame = image(stock, view, "scene"), image(stock, view, "frame")
        after, frame = image(result, view, "scene"), image(result, view, "frame")
        problems = (scene_problem(name, before, after), hud_problem(kinds, before, after, stock_frame, frame))
        failures += [f"{view}: {problem}" for problem in problems if problem]
    return failures


def image(result: dict, view: str, name: str) -> bytes:
    return pathlib.Path(result["directory"], f"{view}-{name}.bin").read_bytes()


TIMES = {"gpu_us": "pass_gpu_us", "guard_cpu_us": "guard_cpu_us", "checks_cpu_us": "checks_cpu_us"}


def cost_warnings(measured: dict, frames: int) -> list[str]:
    """Why the GPU time is missing, or does not stand for every frame."""
    samples = measured.get("gpu_us", {}).get("samples", 0)
    warnings = [] if samples >= frames else [f"GPU time of {samples} frame(s) out of {frames}"]
    if missed := measured.get("gpu_missed"):
        warnings.append(f"{missed} frame(s) without a free GPU timer")
    return warnings


def costs(log: str, frames: int) -> dict:
    """Mean times of the measured frames. The log counts from the launch, so
    what it had after the warm-up is taken away."""
    lines = {int(re.search(r"drawn=(\d+)", line)[1]): line for line in proof.SUMMARY.findall(log)}
    result: dict = {}
    for name, label in TIMES.items():
        totals = []
        for drawn in (WARM_FRAMES, WARM_FRAMES + frames):
            found = re.search(rf"{label}=mean:([\d.]+),max:[\d.]+,n:(\d+)", lines.get(drawn, ""))
            totals.append((float(found[1]) * int(found[2]), int(found[2])) if found else None)
        if None not in totals and (count := totals[1][1] - totals[0][1]) > 0:
            result[name] = {"mean": round((totals[1][0] - totals[0][0]) / count, 1), "samples": count}
    first, last = (re.search(r"pass_gpu_missed=(\d+)", lines.get(n, "")) for n in (WARM_FRAMES, WARM_FRAMES + frames))
    result["gpu_missed"] = (int(last[1]) if last else 0) - (int(first[1]) if first else 0)
    return result


# --------------------------------------------------------------------------
# Images
# --------------------------------------------------------------------------


def write_png(path: pathlib.Path, width: int, height: int, data: bytes) -> None:
    """OpenGL order: the first row is the lowest one. Gray, or RGBA whose alpha
    is left out."""
    if len(data) != width * height:
        color = bytearray(width * height * 3)
        for channel in range(3):
            color[channel::3] = data[channel::4]
        data = bytes(color)
    stride = len(data) // height
    rows = b"".join(b"\0" + data[y * stride : (y + 1) * stride] for y in reversed(range(height)))

    def chunk(kind: bytes, content: bytes) -> bytes:
        return struct.pack(">I", len(content)) + kind + content + struct.pack(">I", zlib.crc32(kind + content))

    header = struct.pack(">IIBBBBB", width, height, 8, 2 if stride != width else 0, 0, 0, 0)
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows, 6)) + chunk(b"IEND", b""))


def depth_as_gray(depth: bytes) -> bytes:
    """Near in white, far in black, by the logarithm of the distance."""
    near, far = lab_scene.NEAR, lab_scene.FAR
    shades = bytearray(65536)
    for stored in range(65536):
        distance = near * far / (far - stored / 65535 * (far - near))
        shades[stored] = round(255 * min(1.0, max(0.0, 1 - math.log(distance) / math.log(100))))
    return bytes(map(shades.__getitem__, memoryview(depth).cast("H")))


def write_images(out: pathlib.Path, size: tuple[int, int], views: list[str], results: dict[str, dict]) -> None:
    out.mkdir(parents=True, exist_ok=True)
    stock = results["stock"]
    for view in views:
        write_png(out / f"{view}-depth.png", *size, depth_as_gray(image(stock, view, "depth")))
        before = image(stock, view, "scene")
        for mode, result in results.items():
            if mode != "off" and "exception" not in result:
                write_png(out / f"{view}-{mode}.png", *size, image(result, view, "frame"))
                if mode != "stock":
                    change = bytes(map(abs, map(operator.sub, before, image(result, view, "scene"))))
                    write_png(out / f"{view}-{mode}-change.png", *size, change)


# --------------------------------------------------------------------------
# Parent process
# --------------------------------------------------------------------------


def run(options: base.Options, modes: list[str], size: tuple[int, int], views: list[str], frames: int, hud_first: bool = False) -> dict[str, dict]:
    """One child after the other: together, they would disturb the times."""
    arguments = (f"{size[0]}x{size[1]}", ",".join(views), str(frames), str(int(hud_first)))
    return {mode: proof.run_child(options, CASE, mode, script=__file__, arguments=arguments) for mode in modes}


def flip(result: dict, name: str, offset: int) -> None:
    """Change one bit of one image of the first view."""
    path = next(pathlib.Path(result["directory"]).glob(f"*-{name}.bin"))
    data = bytearray(path.read_bytes())
    data[offset] ^= 1
    path.write_bytes(data)


def self_test(options: base.Options) -> int:
    size, views = (320, 180), ["pack"]
    kinds = lab_scene.hud_map(*size)
    results = run(options, ["stock", "off", "identity", "tint"], size, views, 1)
    for mode, result in results.items():
        if problems := proof.problems_of(result):
            print(f"FAILED        {mode}: {problems[0]}")
            return 1
    early = run(options, ["tint"], size, views, 1, hud_first=True)["tint"]
    stock = results["stock"]

    def verdict(name: str, result: dict) -> str:
        return "; ".join(judge(name, views, stock, result, kinds))

    runs = [
        ("nothing is broken: identity", "", verdict("identity", results["identity"])),
        ("nothing is broken: tint", "", verdict("tint", results["tint"])),
        ("the pass did not run", "the pass made", verdict("tint", results["off"])),
        ("the pass ran after the HUD", "translucent HUD", verdict("tint", early)),
    ]
    flip(results["identity"], "scene", 4 * (size[0] * 20 + 160))
    runs.append(("one bit of the scene is wrong", "the pass made", verdict("identity", results["identity"])))
    flip(results["tint"], "frame", 4 * kinds.index(lab_scene.OPAQUE))
    runs.append(("one bit of the HUD is wrong", "opaque HUD", verdict("tint", results["tint"])))
    stock["scenes"]["pack"] = "another scene"
    runs.append(("the scene is another one", "not the stock one", verdict("tint", results["tint"])))
    failed = 0
    for name, expected, found in runs:
        good = expected in found if expected else not found
        failed += not good
        print(f"{'PASSED' if good else 'FAILED':14}{name}: {found[:150] or 'nothing noticed'}")
    return 1 if failed else 0


def size_argument(text: str) -> tuple[int, int]:
    width, height = map(int, text.split("x"))
    if not (160 <= width <= 7680 and 90 <= height <= 4320):
        raise argparse.ArgumentTypeError("between 160x90 and 7680x4320")
    return width, height


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("proxy_dll", type=pathlib.Path, help="path to the built rtzwift.dll")
    parser.add_argument("--out", type=pathlib.Path, metavar="DIR", help="write the images and report.json here")
    parser.add_argument("--view", action="append", choices=lab_scene.VIEWS, help="only this view")
    parser.add_argument("--pass", action="append", choices=PASSES, dest="passes", help="only this pass")
    parser.add_argument("--size", type=size_argument, default=(1280, 720), metavar="WxH", help="default: 1280x720")
    parser.add_argument("--frames", type=int, default=60, help="frames to measure (default: 60)")
    parser.add_argument("--self-test", action="store_true", help="only check that broken results are noticed")
    parser.add_argument("--system-dll", default=None, help="stock opengl32.dll (default: the Windows system one)")
    parser.add_argument("--expected-sha", help="build revision that rtzwift.log must name")
    parser.add_argument("--expect-renderer", help="fail unless GL_RENDERER contains this text")
    parser.add_argument("--child-timeout", type=float, default=180, metavar="SECONDS")
    parser.add_argument(
        "--child-python",
        type=shlex.split,
        default=[sys.executable],
        metavar="COMMAND",
        help="command that starts Windows Python for the children (for Wine, on Linux)",
    )
    args = parser.parse_args(argv)
    if args.frames < 1:
        parser.error("--frames must be at least 1")
    return args


def main(argv: list[str]) -> int:
    if argv[:1] == ["--child"]:
        return child_main(argv[1:])
    args = parse_args(argv)
    if not args.proxy_dll.is_file():
        print(f"proxy DLL not found: {args.proxy_dll}", file=sys.stderr)
        return 2
    system_root = os.environ.get("SystemRoot", r"C:\windows")
    with tempfile.TemporaryDirectory(prefix="rtz-lab-", ignore_cleanup_errors=True) as work_dir:
        options = base.Options(
            proxy_dll=args.proxy_dll.resolve(),
            system_dll=args.system_dll or rf"{system_root}\System32\opengl32.dll",
            child_python=args.child_python,
            child_timeout=args.child_timeout,
            work_dir=pathlib.Path(work_dir),
        )
        if args.self_test:
            return self_test(options)
        return compare(args, options)


def compare(args: argparse.Namespace, options: base.Options) -> int:
    views, passes = args.view or list(lab_scene.VIEWS), args.passes or list(PASSES)
    results = run(options, ["stock", "off", *passes], args.size, views, args.frames)
    stock = results["stock"]
    reports = {"stock": {"failures": proof.problems_of(stock)}}
    renderer = stock.get("renderer", "")
    if args.expect_renderer and args.expect_renderer not in renderer:
        reports["stock"]["failures"].append(f"expected renderer {args.expect_renderer!r}, got {renderer!r}")
    if "exception" not in stock:
        kinds = lab_scene.hud_map(*args.size)
        for name in ("off", *passes):
            result = results[name]
            failures = judge(name, views, stock, result, kinds)
            if args.expected_sha and f"({args.expected_sha})" not in result.get("log", ""):
                failures.append(f"rtzwift.log does not name build {args.expected_sha}")
            reports[name] = {"failures": failures}
            if name != "off":
                reports[name]["costs"] = costs(result.get("log", ""), args.frames)
                reports[name]["warnings"] = cost_warnings(reports[name]["costs"], args.frames)
        if args.out:
            write_images(args.out, args.size, views, results)

    software = any(name in renderer for name in SOFTWARE_RENDERERS)
    for name, report in reports.items():
        times = ", ".join(f"{key} {value['mean']:g}" for key, value in report.get("costs", {}).items() if key in TIMES)
        print(f"{'FAILED' if report['failures'] else 'PASSED':14}{name}{': ' + times if times else ''}")
        for failure in report["failures"][:6]:
            print(f"    {failure}")
        for warning in report.get("warnings", []):
            print(f"    warning: {warning}")
    print(f"\nRenderer: {renderer}{' (software: these times are not a GPU cost)' if software else ''}")
    exit_code = 1 if any(report["failures"] for report in reports.values()) else 0
    if args.out:
        summary = {
            "report_version": REPORT_VERSION,
            "evidence_level": "A",
            "exit_code": exit_code,
            "proxy_sha256": hashlib.sha256(args.proxy_dll.read_bytes()).hexdigest(),
            "expected_build": args.expected_sha,
            "gl_version": stock.get("version"),
            "renderer": renderer,
            "software_renderer": software,
            "fixture": {
                "source": "scripts/lab_scene.py, original and procedural",
                "seed": lab_scene.SEED,
                "size": args.size,
                "color": "RGBA8, sRGB-encoded values, 1 sample",
                "depth": {"format": "DEPTH24_STENCIL8", "near": lab_scene.NEAR, "far": lab_scene.FAR, "clear": 1.0},
                "views": stock.get("scenes"),
            },
            "measured_frames": args.frames,
            "vsync": False,
            "modes": reports,
        }
        args.out.mkdir(parents=True, exist_ok=True)
        (args.out / "report.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    return exit_code


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
