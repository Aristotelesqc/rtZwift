#!/usr/bin/env python3
"""Verify compiled PE32+ proxy DLL exports, EAT, AMD64 header, SEH unwind info, and static CRT."""

from __future__ import annotations

import pathlib
import struct
import sys

IMAGE_FILE_MACHINE_AMD64 = 0x8664

# Unique prologue + register-save sequence emitted for `rtz_resolve_trampoline`:
#   sub rsp, 0x88
#   mov [rsp+0x20], rcx
#   mov [rsp+0x28], rdx
#   mov [rsp+0x30], r8
#   mov [rsp+0x38], r9
TRAMPOLINE_PROLOGUE = bytes.fromhex(
    "4881EC88000000"
    "48894C2420"
    "4889542428"
    "4C89442430"
    "4C894C2438"
)
REX64_JMP_RAX = bytes.fromhex("48FFE0")
MOV_RCX_R10_BYTES = (bytes.fromhex("4C89D1"), bytes.fromhex("4989D1"))


class PeImage:
    def __init__(self, path: pathlib.Path) -> None:
        self.path = path
        self.data = path.read_bytes()
        if self.data[:2] != b"MZ":
            raise ValueError(f"{path}: missing MZ signature")

        self.pe_off = struct.unpack_from("<I", self.data, 0x3C)[0]
        if self.data[self.pe_off : self.pe_off + 4] != b"PE\0\0":
            raise ValueError(f"{path}: missing PE signature")

        self.machine = struct.unpack_from("<H", self.data, self.pe_off + 4)[0]
        self.num_sections = struct.unpack_from("<H", self.data, self.pe_off + 6)[0]
        self.opt_size = struct.unpack_from("<H", self.data, self.pe_off + 20)[0]
        self.opt_off = self.pe_off + 24
        self.magic = struct.unpack_from("<H", self.data, self.opt_off)[0]
        if self.magic != 0x20B:
            raise ValueError(f"{path}: expected PE32+ (0x20B), got {self.magic:#x}")

        sec_off = self.opt_off + self.opt_size
        self.sections: list[tuple[str, int, int, int, int]] = []
        for i in range(self.num_sections):
            entry_off = sec_off + i * 40
            raw_name = self.data[entry_off : entry_off + 8].split(b"\0", 1)[0]
            name = raw_name.decode("ascii", errors="replace")
            vsize, vaddr, rsize, rptr = struct.unpack_from("<IIII", self.data, entry_off + 8)
            self.sections.append((name, vaddr, vsize, rsize, rptr))

    def data_dir(self, index: int) -> tuple[int, int]:
        # PE32+ data directories start at opt_off + 112 (8 bytes each).
        return struct.unpack_from("<II", self.data, self.opt_off + 112 + index * 8)

    def rva_to_off(self, rva: int) -> int:
        for _name, vaddr, vsize, rsize, rptr in self.sections:
            span = max(vsize, rsize)
            if vaddr <= rva < vaddr + span:
                off = rptr + (rva - vaddr)
                if off < len(self.data):
                    return off
        raise ValueError(f"{self.path}: RVA {rva:#x} outside all sections")

    def rva_in_section(self, rva: int) -> bool:
        for _name, vaddr, vsize, rsize, _rptr in self.sections:
            if vaddr <= rva < vaddr + max(vsize, rsize):
                return True
        return False

    def read_cstr(self, rva: int) -> str:
        off = self.rva_to_off(rva)
        end = self.data.index(b"\0", off)
        return self.data[off:end].decode("ascii")

    def read_exports(self) -> tuple[list[tuple[int, str]], list[tuple[int, str, int]]]:
        exp_rva, exp_size = self.data_dir(0)
        if exp_rva == 0 or exp_size == 0:
            raise ValueError(f"{self.path}: no export directory present")

        exp_off = self.rva_to_off(exp_rva)
        base, num_funcs, num_names, addr_rva, name_rva, ord_rva = struct.unpack_from(
            "<IIIIII", self.data, exp_off + 16
        )
        if num_funcs != num_names:
            raise ValueError(
                f"{self.path}: export count mismatch (functions={num_funcs}, names={num_names})"
            )

        addrs_off = self.rva_to_off(addr_rva)
        names_off = self.rva_to_off(name_rva)
        ords_off = self.rva_to_off(ord_rva)

        exports: list[tuple[int, str]] = []
        eat: list[tuple[int, str, int]] = []
        for i in range(num_names):
            nrva = struct.unpack_from("<I", self.data, names_off + i * 4)[0]
            ord_idx = struct.unpack_from("<H", self.data, ords_off + i * 2)[0]
            fn_rva = struct.unpack_from("<I", self.data, addrs_off + ord_idx * 4)[0]
            name = self.read_cstr(nrva)
            ordinal = ord_idx + base
            exports.append((ordinal, name))
            eat.append((ordinal, name, fn_rva))

        exports.sort(key=lambda item: item[0])
        eat.sort(key=lambda item: item[0])
        return exports, eat

    def read_imports(self) -> list[str]:
        imp_rva, imp_size = self.data_dir(1)
        if imp_rva == 0 or imp_size == 0:
            return []
        imp_off = self.rva_to_off(imp_rva)
        dlls: list[str] = []
        pos = imp_off
        while pos + 20 <= len(self.data):
            orig_first, ts, fwd, name_rva, first = struct.unpack_from("<IIIII", self.data, pos)
            if (orig_first, ts, fwd, name_rva, first) == (0, 0, 0, 0, 0):
                break
            dlls.append(self.read_cstr(name_rva))
            pos += 20
        return dlls

    def parse_unwind_stack_alloc(self, unwind_rva: int) -> int:
        off = self.rva_to_off(unwind_rva)
        _ver_flags, _size_of_prolog, count_of_codes, _frame_reg = struct.unpack_from(
            "<BBBB", self.data, off
        )
        codes_off = off + 4
        i = 0
        total_alloc = 0
        while i < count_of_codes:
            _code_off, op_byte = struct.unpack_from("<BB", self.data, codes_off + i * 2)
            unwind_op = op_byte & 0x0F
            op_info = (op_byte >> 4) & 0x0F
            if unwind_op == 0:  # UWOP_PUSH_NONVOL
                i += 1
            elif unwind_op == 1:  # UWOP_ALLOC_LARGE
                if op_info == 0:
                    scaled = struct.unpack_from("<H", self.data, codes_off + (i + 1) * 2)[0]
                    total_alloc += scaled * 8
                    i += 2
                else:
                    raw = struct.unpack_from("<I", self.data, codes_off + (i + 1) * 2)[0]
                    total_alloc += raw
                    i += 3
            elif unwind_op == 2:  # UWOP_ALLOC_SMALL
                total_alloc += op_info * 8 + 8
                i += 1
            elif unwind_op in (3, 10):  # UWOP_SET_FPREG / UWOP_PUSH_MACHFRAME
                i += 1
            elif unwind_op in (4, 8):  # UWOP_SAVE_NONVOL / UWOP_SAVE_XMM128
                i += 2
            elif unwind_op in (5, 9):  # UWOP_SAVE_NONVOL_FAR / UWOP_SAVE_XMM128_FAR
                i += 3
            else:
                i += 1
        return total_alloc

    def verify_trampoline_seh(self) -> None:
        exc_rva, exc_size = self.data_dir(3)
        if exc_rva == 0 or exc_size == 0:
            raise ValueError(f"{self.path}: missing PE exception directory (.pdata)")

        matches: list[tuple[int, int]] = []
        for name, vaddr, vsize, rsize, rptr in self.sections:
            if name != ".text":
                continue
            text = self.data[rptr : rptr + rsize]
            start = 0
            while True:
                idx = text.find(TRAMPOLINE_PROLOGUE, start)
                if idx == -1:
                    break
                matches.append((vaddr + idx, rptr + idx))
                start = idx + 1

        if len(matches) != 1:
            raise ValueError(
                f"{self.path}: expected exactly 1 rtz_resolve_trampoline match in .text, found {len(matches)}"
            )

        tramp_rva, tramp_off = matches[0]
        window = self.data[tramp_off : tramp_off + 160]

        mov_pos = -1
        for pattern in MOV_RCX_R10_BYTES:
            pos = window.find(pattern)
            if pos != -1:
                mov_pos = pos
                break
        if mov_pos == -1:
            raise ValueError(f"{self.path}: could not locate `mov rcx, r10` inside trampoline")

        call_off_rel = mov_pos + 3
        if window[call_off_rel] != 0xE8:
            raise ValueError(
                f"{self.path}: expected `call rel32` (0xE8) after `mov rcx, r10`, got {window[call_off_rel]:#x}"
            )
        call_rva = tramp_rva + call_off_rel

        jmp_off_rel = window.find(REX64_JMP_RAX, call_off_rel + 5)
        if jmp_off_rel == -1:
            raise ValueError(
                f"{self.path}: expected `rex64 jmp rax` (48 FF E0) epilogue inside trampoline"
            )
        jmp_rva = tramp_rva + jmp_off_rel

        pdata_off = self.rva_to_off(exc_rva)
        num_entries = exc_size // 12
        covering: tuple[int, int, int] | None = None
        for i in range(num_entries):
            begin_rva, end_rva, unwind_rva = struct.unpack_from(
                "<III", self.data, pdata_off + i * 12
            )
            if begin_rva <= call_rva < end_rva:
                covering = (begin_rva, end_rva, unwind_rva)
                break

        if covering is None:
            raise ValueError(
                f"{self.path}: no .pdata RUNTIME_FUNCTION covers trampoline call RVA {call_rva:#x} ({num_entries} entries)"
            )

        begin_rva, end_rva, unwind_rva = covering
        if not (begin_rva <= jmp_rva < end_rva):
            raise ValueError(
                f"{self.path}: .pdata entry [{begin_rva:#x}, {end_rva:#x}) does not cover rex64 jmp rax at {jmp_rva:#x}"
            )

        alloc = self.parse_unwind_stack_alloc(unwind_rva)
        if alloc != 0x88:
            raise ValueError(
                f"{self.path}: expected trampoline unwind stack allocation 0x88, found {alloc:#x}"
            )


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


def main(argv: list[str]) -> int:
    if len(argv) not in (3, 4):
        print(
            "Usage: verify_exports.py <dll_path> <manifest_path> [system_opengl32_path]",
            file=sys.stderr,
        )
        return 2

    dll_path = pathlib.Path(argv[1])
    manifest_path = pathlib.Path(argv[2])

    pe = PeImage(dll_path)
    if pe.machine != IMAGE_FILE_MACHINE_AMD64:
        print(
            f"FAIL: expected AMD64 machine (0x8664), got {pe.machine:#x}",
            file=sys.stderr,
        )
        return 1

    manifest = load_manifest(manifest_path)
    expected = sorted((ordinal, name) for ordinal, name, _kind in manifest)
    actual, eat = pe.read_exports()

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

    exp_rva, exp_size = pe.data_dir(0)
    bad_eat = [
        (ordinal, name, fn_rva)
        for ordinal, name, fn_rva in eat
        if fn_rva == 0
        or (exp_rva <= fn_rva < exp_rva + exp_size)
        or not pe.rva_in_section(fn_rva)
    ]
    if bad_eat:
        print(f"FAIL: invalid EAT entries: {bad_eat[:5]}", file=sys.stderr)
        return 1

    if len(argv) == 4:
        sys_pe = PeImage(pathlib.Path(argv[3]))
        sys_exports, _sys_eat = sys_pe.read_exports()
        sys_set = set(sys_exports)
        if actual_set != sys_set:
            sys_missing = sorted(sys_set - actual_set)
            sys_extra = sorted(actual_set - sys_set)
            print(
                f"FAIL: mismatch vs system DLL (missing={len(sys_missing)}, extra={len(sys_extra)})",
                file=sys.stderr,
            )
            return 1

    pe.verify_trampoline_seh()

    imports = pe.read_imports()
    dynamic_crt = [
        dll
        for dll in imports
        if dll.lower().startswith("vcruntime") or dll.lower().startswith("api-ms-win-crt-")
    ]
    if dynamic_crt:
        print(
            f"FAIL: unexpected dynamic CRT import(s): {dynamic_crt}",
            file=sys.stderr,
        )
        return 1

    print(
        f"OK: {dll_path.name} (AMD64, +crt-static, SEH .pdata=0x88) exports all "
        f"{len(actual)} expected symbols and valid EAT entries "
        f"(hooks: {sum(1 for _, _, k in manifest if k == 'hook')})"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
