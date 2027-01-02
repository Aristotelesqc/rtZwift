"""The scene of the graphics lab (scripts/gl_lab.py): what it contains, from
where it is seen, and the HUD over it.

Everything is original and procedural. It has what makes post-processing hard in
a cycling game: thin spokes, a picket fence, leaves, painted lines, surfaces in
contact without any ambient occlusion, and a HUD with opaque and translucent
parts. The same view always gives the same numbers.

This module knows nothing of OpenGL. A solid is one unit primitive, placed by
three axes and a center. Meters, Y up, the road goes toward -Z.
"""

from __future__ import annotations

import array
import math
import random
from dataclasses import dataclass

SEED = 29
NEAR, FAR = 0.1, 400.0
HUD_ALPHA = 0.6

Vector = tuple[float, float, float]
# Primitives, in drawing order, with the vertices that gl_lab.py draws for each.
BOX, LEAF, BALL = "box", "leaf", "ball"
VERTICES = {BOX: 36, LEAF: 6, BALL: 16 * 8 * 6}
PLAIN, GRAINY = 0.0, 1.0  # Surfaces


@dataclass(frozen=True)
class View:
    eye: Vector
    target: Vector
    seconds: float  # The moment of the animation.
    field_of_view: float = 55.0


VIEWS = {
    "pack": View((0.35, 1.75, 4.6), (0.1, 0.85, -4.0), 1.37),
    "fence": View((2.55, 0.75, 1.5), (4.6, 0.75, -6.0), 1.37),
    "wheel": View((-1.15, 0.42, 0.15), (0.35, 0.42, -0.1), 1.37, 40.0),
}


def add(a: Vector, b: Vector, scale: float = 1.0) -> Vector:
    return (a[0] + b[0] * scale, a[1] + b[1] * scale, a[2] + b[2] * scale)


def cross(a: Vector, b: Vector) -> Vector:
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def scaled_to(a: Vector, length: float) -> Vector:
    factor = length / math.sqrt(a[0] ** 2 + a[1] ** 2 + a[2] ** 2)
    return (a[0] * factor, a[1] * factor, a[2] * factor)


class Solids:
    """16 floats each: the three axes and the center as rows, then the color and
    the surface. This is the layout that the vertex shader reads."""

    def __init__(self) -> None:
        self.data = {kind: array.array("f") for kind in VERTICES}

    def place(self, kind: str, axes: tuple[Vector, Vector, Vector], center: Vector, color: Vector, surface: float = PLAIN) -> None:
        x, y, z = axes
        for row in range(3):
            self.data[kind].extend((x[row], y[row], z[row], center[row]))
        self.data[kind].extend((*color, surface))

    def upright(self, kind: str, center: Vector, size: Vector, color: Vector, surface: float = PLAIN) -> None:
        self.place(kind, ((size[0], 0, 0), (0, size[1], 0), (0, 0, size[2])), center, color, surface)

    def between(self, kind: str, a: Vector, b: Vector, width: float, color: Vector) -> None:
        """A solid whose long axis goes from a to b."""
        along = add(b, a, -1)
        side = scaled_to(cross(along, (0, 1, 0) if abs(along[0]) + abs(along[2]) > 1e-6 else (1, 0, 0)), width)
        self.place(kind, (side, scaled_to(cross(side, along), width), along), add(a, along, 0.5), color)

    def ranges(self) -> tuple[bytes, list[tuple[str, int, int]]]:
        """All the data, and for each primitive its first solid and the count."""
        ranges, first = [], 0
        for kind, data in self.data.items():
            ranges.append((kind, first, len(data) // 16))
            first += len(data) // 16
        return b"".join(data.tobytes() for data in self.data.values()), ranges


def add_surroundings(solids: Solids, source: random.Random) -> None:
    solids.upright(BOX, (0, -0.55, -150), (400, 1, 500), (0.20, 0.31, 0.11), GRAINY)
    solids.upright(BOX, (0, -0.5, -150), (7, 1, 500), (0.17, 0.17, 0.18), GRAINY)
    for side in (-1, 1):
        solids.upright(BOX, (side * 3.25, 0.002, -150), (0.1, 0.01, 500), (0.85, 0.85, 0.82))
        solids.upright(BOX, (side * 3.75, 0.02, -150), (0.25, 0.14, 500), (0.46, 0.45, 0.43), GRAINY)
    for index in range(50):
        solids.upright(BOX, (0, 0.002, 10 - index * 4), (0.12, 0.01, 2), (0.85, 0.85, 0.82))
    wood = (0.62, 0.50, 0.36)
    for height in (0.45, 0.95):
        solids.upright(BOX, (4.72, height, -35), (0.04, 0.09, 100), wood)
    for index in range(400):
        solids.upright(BOX, (4.67, 0.58, 10 - index * 0.18), (0.025, 1.1, 0.08), wood)
    for index in range(36):
        side = 1 if index % 2 else -1
        x, z = side * source.uniform(6.5, 13), 2 - index * 2.6
        height = source.uniform(2.4, 4.0)
        solids.between(BOX, (x, -0.1, z), (x, height, z), 0.22, (0.28, 0.20, 0.13))
        for _ in range(170):
            # Uniform in a flattened ball.
            direction = scaled_to((source.gauss(0, 1), source.gauss(0, 1), source.gauss(0, 1)), source.random() ** (1 / 3))
            center = (x + 1.6 * direction[0], height + 0.7 + 1.3 * direction[1], z + 1.6 * direction[2])
            a = scaled_to((source.gauss(0, 1), source.gauss(0, 1), source.gauss(0, 1)), 0.42)
            b = scaled_to(cross(a, (source.gauss(0, 1), source.gauss(0, 1), source.gauss(0, 1))), 0.42)
            green = source.uniform(0.24, 0.46)
            solids.place(LEAF, (a, b, scaled_to(cross(a, b), 1)), center, (green * source.uniform(0.4, 0.8), green, 0.07))


def add_cyclist(solids: Solids, x: float, z: float, distance: float, jersey: Vector) -> None:
    """A rider toward -Z. `distance` turns the wheels and the pedals."""
    dark, skin, metal = (0.05, 0.05, 0.06), (0.70, 0.48, 0.36), (0.60, 0.62, 0.65)
    radius = 0.34

    def at(side: float, y: float, along: float) -> Vector:
        return (x + side, y, z - along)

    for hub in (-0.5, 0.5):
        angle = distance / radius
        center = at(0, radius, hub)

        def on_wheel(turn: float, r: float, side: float = 0.0) -> Vector:
            return (center[0] + side, center[1] + r * math.cos(turn), center[2] - r * math.sin(turn))

        for index in range(40):
            start, end = (angle + 2 * math.pi * i / 40 for i in (index, index + 1))
            solids.between(BOX, on_wheel(start, radius - 0.015), on_wheel(end, radius - 0.015), 0.028, dark)
        for index in range(20):
            turn = angle + 2 * math.pi * index / 20
            solids.between(BOX, on_wheel(turn, 0.0, 0.03 if index % 2 else -0.03), on_wheel(turn, radius - 0.03), 0.004, metal)
        solids.between(BOX, at(-0.05, radius, hub), at(0.05, radius, hub), 0.04, metal)

    crank, saddle, head = at(0, 0.28, -0.07), at(0, 0.93, -0.24), at(0, 0.86, 0.36)
    for a, b in (
        (at(0, radius, -0.5), crank),
        (at(0, radius, -0.5), at(0, 0.80, -0.20)),
        (crank, saddle),
        (crank, at(0, 0.76, 0.38)),
        (at(0, 0.82, -0.2), head),
        (head, at(0, radius, 0.5)),
    ):
        solids.between(BOX, a, b, 0.035, jersey)
    solids.upright(BALL, saddle, (0.14, 0.06, 0.28), dark)
    solids.between(BOX, at(-0.21, 0.93, 0.44), at(0.21, 0.93, 0.44), 0.03, dark)

    hip, shoulder = (0.95, -0.2), (1.34, 0.27)
    solids.between(BALL, at(0, hip[0] - 0.08, hip[1] - 0.08), at(0, shoulder[0] + 0.07, shoulder[1] + 0.08), 0.33, jersey)
    solids.upright(BALL, at(0, 1.50, 0.42), (0.17, 0.24, 0.21), skin)
    solids.upright(BALL, at(0, 1.56, 0.40), (0.21, 0.18, 0.30), (0.9, 0.9, 0.9))
    for side, phase in ((-1, 0.0), (1, math.pi)):
        turn = distance / 0.9 + phase
        foot = (0.28 + 0.17 * math.cos(turn), -0.07 + 0.17 * math.sin(turn))
        # The knee completes two bones of 0.45 m.
        up, along = hip[0] - foot[0], hip[1] - foot[1]
        half = math.hypot(up, along) / 2
        bend = math.sqrt(max(0.0, 0.45**2 - half**2)) / (2 * half)
        knee = (foot[0] + up / 2 - along * bend, foot[1] + along / 2 + up * bend)
        solids.between(BALL, at(side * 0.10, *hip), at(side * 0.10, *knee), 0.17, dark)
        solids.between(BALL, at(side * 0.10, *knee), at(side * 0.10, *foot), 0.12, skin)
        solids.upright(BALL, at(side * 0.10, foot[0], foot[1] + 0.05), (0.09, 0.09, 0.27), (0.9, 0.9, 0.9))
        elbow = (1.08, 0.36)
        solids.between(BALL, at(side * 0.18, *shoulder), at(side * 0.21, *elbow), 0.10, jersey)
        solids.between(BALL, at(side * 0.21, *elbow), at(side * 0.20, 0.95, 0.47), 0.08, skin)


def build(seconds: float) -> Solids:
    """The whole scene at one moment. The camera moves with the pack."""
    solids = Solids()
    add_surroundings(solids, random.Random(SEED))
    for x, z, speed, jersey in (
        (0.35, 0.0, 10.0, (0.75, 0.10, 0.08)),
        (-0.55, -2.1, 10.2, (0.08, 0.25, 0.70)),
        (0.95, -3.2, 9.9, (0.85, 0.65, 0.05)),
        (0.1, -5.2, 10.1, (0.10, 0.50, 0.30)),
        (-1.3, -7.0, 10.3, (0.60, 0.60, 0.62)),
    ):
        add_cyclist(solids, x, z - (speed - 10) * seconds, speed * seconds, jersey)
    return solids


def view_projection(view: View, aspect: float) -> list[float]:
    """Column by column. Depth goes from 0 at NEAR to 1 at FAR."""
    forward = scaled_to(add(view.target, view.eye, -1), 1)
    right = scaled_to(cross(forward, (0, 1, 0)), 1)
    up = cross(right, forward)
    focal = 1 / math.tan(math.radians(view.field_of_view) / 2)

    def row(axis: Vector, scale: float) -> list[float]:
        return [*(scale * a for a in axis), -scale * sum(a * e for a, e in zip(axis, view.eye))]

    depth = row(forward, (FAR + NEAR) / (FAR - NEAR))
    depth[3] -= 2 * FAR * NEAR / (FAR - NEAR)
    rows = [row(right, focal / aspect), row(up, focal), depth, row(forward, 1)]
    return [rows[r][column] for column in range(4) for r in range(4)]


# --------------------------------------------------------------------------
# HUD
# --------------------------------------------------------------------------


@dataclass(frozen=True)
class Rectangle:
    """In pixels, from the lower left corner."""

    x: int
    y: int
    width: int
    height: int
    color: tuple[float, float, float, float]


def hud(width: int, height: int) -> list[Rectangle]:
    """Translucent panels that never overlap, then opaque bars as text."""

    def scaled(x: float, y: float, w: float, h: float, color: tuple) -> Rectangle:
        size = (max(1, round(w * width)), max(1, round(h * height)))
        return Rectangle(round(x * width), round(y * height), *size, color)

    panel, white, orange = (0.05, 0.07, 0.10, HUD_ALPHA), (1.0, 1.0, 1.0, 1.0), (0.98, 0.45, 0.05, 1.0)
    panels = [(0.02, 0.72, 0.17, 0.25), (0.33, 0.88, 0.34, 0.09), (0.81, 0.42, 0.17, 0.55)]
    parts = [scaled(*place, panel) for place in panels]
    parts += [scaled(0.035, 0.88 - 0.05 * i, 0.05 + 0.02 * (i % 3), 0.02, white) for i in range(3)]
    parts += [scaled(0.035, 0.92, 0.09, 0.035, orange), scaled(0.35, 0.90, 0.21, 0.012, orange)]
    parts += [scaled(0.35 + 0.08 * i, 0.925, 0.05, 0.025, white) for i in range(4)]
    for i in range(9):
        parts.append(scaled(0.825, 0.92 - 0.055 * i, 0.07 + 0.015 * (i % 3), 0.016, orange if i == 4 else white))
        parts.append(scaled(0.94, 0.92 - 0.055 * i, 0.025, 0.016, white))
    return parts


NO_HUD, TRANSLUCENT, OPAQUE = 0, 1, 2


def hud_map(width: int, height: int) -> bytes:
    """What the HUD puts on each pixel."""
    result = bytearray(width * height)
    for part in hud(width, height):
        kind = OPAQUE if part.color[3] == 1 else TRANSLUCENT
        for y in range(part.y, part.y + part.height):
            start = y * width + part.x
            result[start : start + part.width] = bytes([kind]) * part.width
    return bytes(result)
