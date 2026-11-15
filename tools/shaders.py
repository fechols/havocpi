#!/usr/bin/env python3
"""Build the presenter's shaders (the card's executor and the CRT passes): GLSL in crates/shara-crt/shaders
-> committed SPIR-V, plus manifest.txt with the CRC-32 of every source and binary (the Rust test
`shaders_are_current` fails when they drift).

    python tools/shaders.py build     compile every .vert/.frag/.comp with glslangValidator and rewrite the manifest
    python tools/shaders.py check     verify the manifest against the sources and binaries (no compiler needed)

glslangValidator comes from the Vulkan SDK (VULKAN_SDK/Bin) or the PATH. Only shader authors need it;
everyone else builds from the committed .spv files.
"""
from __future__ import annotations

import os
import shutil
import subprocess
import sys
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SHADERS = ROOT / "crates" / "shara-crt" / "shaders"
MANIFEST = SHADERS / "manifest.txt"
TARGET_ENV = "vulkan1.1"


def glslang() -> str:
    for candidate in (shutil.which("glslangValidator"), shutil.which("glslang")):
        if candidate:
            return candidate
    sdk = os.environ.get("VULKAN_SDK")
    if sdk:
        for name in ("glslangValidator.exe", "glslangValidator", "glslang.exe", "glslang"):
            path = Path(sdk) / "Bin" / name
            if path.exists():
                return str(path)
    raise SystemExit("glslangValidator not found: install the Vulkan SDK or put it on PATH")


def sources() -> list[Path]:
    return sorted(p for p in SHADERS.iterdir() if p.suffix in (".vert", ".frag", ".comp"))


def crc(path: Path) -> int:
    return zlib.crc32(path.read_bytes()) & 0xFFFFFFFF


def includes() -> list[Path]:
    return sorted(SHADERS.glob("*.glsl"))


def manifest_lines(version: str) -> list[str]:
    lines = ["# shader name, crc32(glsl), crc32(spv) or - for an include, compiler; written by tools/shaders.py build"]
    for inc in includes():
        lines.append(f"{inc.name} {crc(inc):08x} - {version}")
    for src in sources():
        spv = src.with_name(src.name + ".spv")
        lines.append(f"{src.name} {crc(src):08x} {crc(spv):08x} {version}")
    return lines


def build() -> int:
    compiler = glslang()
    version = subprocess.run([compiler, "--version"], capture_output=True, text=True, check=True).stdout.splitlines()[0]
    version = version.replace("Glslang Version: ", "glslang-").replace(" ", "")
    for src in sources():
        spv = src.with_name(src.name + ".spv")
        result = subprocess.run([compiler, "-V", "--target-env", TARGET_ENV, "-o", str(spv), str(src)], capture_output=True, text=True)
        if result.returncode != 0:
            sys.stderr.write(result.stdout + result.stderr)
            return 1
        print(f"{src.name} -> {spv.name} ({spv.stat().st_size} bytes)")
    MANIFEST.write_text("\n".join(manifest_lines(version)) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {MANIFEST.relative_to(ROOT)}")
    return 0


def check() -> int:
    if not MANIFEST.exists():
        print("no manifest: run `python tools/shaders.py build`")
        return 1
    committed = [l for l in MANIFEST.read_text(encoding="utf-8").splitlines() if l and not l.startswith("#")]
    version = committed[0].split()[-1] if committed else ""
    current = manifest_lines(version)[1:]
    if committed != current:
        print("shaders are stale: run `python tools/shaders.py build`")
        for line in sorted(set(committed) ^ set(current)):
            print("  ", line)
        return 1
    print(f"{len(current)} shader(s) current")
    return 0


if __name__ == "__main__":
    command = sys.argv[1] if len(sys.argv) > 1 else "check"
    sys.exit({"build": build, "check": check}[command]())
