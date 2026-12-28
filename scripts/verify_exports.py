#!/usr/bin/env python3
"""Verify that a compiled PE32+ DLL exports every symbol and ordinal in a manifest."""

from __future__ import annotations

import pathlib
import struct
import sys


def load_manifest(manifest_path: pathlib.Path) -> list[tuple[int, str, str]]:
    entries: list[tuple[int, str, str]] = []
    for line_no, raw_line in enumerate(
        manifest_path.read_text(encoding="ascii").splitlines(), start=1
    ):
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        parts = line.split()
        if len(parts) != 3:
            raise ValueError(f"{manifest_path}:{line_no}: expected 3 fields")
        ordinal = int(parts[0])
        name = parts[1]
        kind = parts[2]
        if kind not in ("forward", "hook"):
            raise ValueError(f"{manifest_path}:{line_no}: invalid kind {kind!r}")
        entries.append((ordinal, name, kind))
    return entries


def read_pe_exports(dll_path: pathlib.Path) -> list[tuple[int, str]]:
    data = dll_path.read_bytes()
    if data[:2] != b"MZ":
        raise ValueError(f"{dll_path}: missing MZ signature")

    pe_off = struct.unpack_from("<I", data, 0x3C)[0]
    if data[pe_off : pe_off + 4] != b"PE\0\0":
        raise ValueError(f"{dll_path}: missing PE signature")

    num_sections = struct.unpack_from("<H", data, pe_off + 6)[0]
    opt_size = struct.unpack_from("<H", data, pe_off + 20)[0]
    opt_off = pe_off + 24
    magic = struct.unpack_from("<H", data, opt_off)[0]
    if magic != 0x20B:
        raise ValueError(f"{dll_path}: expected PE32+ (0x20B), got {magic:#x}")

    exp_rva, exp_size = struct.unpack_from("<II", data, opt_off + 112)
    if exp_rva == 0 or exp_size == 0:
        raise ValueError(f"{dll_path}: no export directory present")

    sec_off = opt_off + opt_size
    sections: list[tuple[int, int, int]] = []
    for i in range(num_sections):
        entry_off = sec_off + i * 40
        vsize, vaddr, rsize, rptr = struct.unpack_from("<IIII", data, entry_off + 8)
        sections.append((vaddr, max(vsize, rsize), rptr))

    def rva_to_off(rva: int) -> int:
        for vaddr, span, rptr in sections:
            if vaddr <= rva < vaddr + span:
                return rptr + (rva - vaddr)
        raise ValueError(f"{dll_path}: RVA {rva:#x} outside all sections")

    exp_off = rva_to_off(exp_rva)
    base, num_funcs, num_names, _addr_rva, name_rva, ord_rva = struct.unpack_from(
        "<IIIIII", data, exp_off + 16
    )
    if num_funcs != num_names:
        raise ValueError(
            f"{dll_path}: export count mismatch (functions={num_funcs}, names={num_names})"
        )

    names_off = rva_to_off(name_rva)
    ords_off = rva_to_off(ord_rva)

    exports: list[tuple[int, str]] = []
    for i in range(num_names):
        nrva = struct.unpack_from("<I", data, names_off + i * 4)[0]
        ord_idx = struct.unpack_from("<H", data, ords_off + i * 2)[0]
        name_off = rva_to_off(nrva)
        end = data.index(b"\0", name_off)
        name = data[name_off:end].decode("ascii")
        exports.append((ord_idx + base, name))

    exports.sort(key=lambda item: item[0])
    return exports


def main(argv: list[str]) -> int:
    if len(argv) not in (3, 4):
        print(
            "Usage: verify_exports.py <dll_path> <manifest_path> [system_opengl32_path]",
            file=sys.stderr,
        )
        return 2

    dll_path = pathlib.Path(argv[1])
    manifest_path = pathlib.Path(argv[2])

    manifest = load_manifest(manifest_path)
    expected = sorted((ordinal, name) for ordinal, name, _kind in manifest)
    actual = read_pe_exports(dll_path)

    expected_set = set(expected)
    actual_set = set(actual)

    if len(actual) != len(actual_set):
        print("FAIL: duplicate exports detected in compiled DLL", file=sys.stderr)
        return 1

    missing = sorted(expected_set - actual_set)
    extra = sorted(actual_set - expected_set)

    if missing or extra:
        if missing:
            print(f"FAIL: missing {len(missing)} export(s): {missing[:10]}", file=sys.stderr)
        if extra:
            print(f"FAIL: unexpected {len(extra)} export(s): {extra[:10]}", file=sys.stderr)
        return 1

    if len(argv) == 4:
        sys_dll = pathlib.Path(argv[3])
        sys_exports = read_pe_exports(sys_dll)
        sys_set = set(sys_exports)
        if actual_set != sys_set:
            sys_missing = sorted(sys_set - actual_set)
            sys_extra = sorted(actual_set - sys_set)
            print(
                f"FAIL: mismatch vs system DLL (missing={len(sys_missing)}, extra={len(sys_extra)})",
                file=sys.stderr,
            )
            return 1

    print(
        f"OK: {dll_path.name} exports all {len(actual)} expected symbols and ordinals"
        f" (hooks: {sum(1 for _, _, k in manifest if k == 'hook')})"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
