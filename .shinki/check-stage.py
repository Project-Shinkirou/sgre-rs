"""Validate a CoreKit-staged sgre-rs library, checking its OS, word size and machine type."""
import zipfile
import struct
import os
from pathlib import Path

PLATFORMS = {
    "x86_64-pc-windows-msvc": ("windows-x86_64", "shinki_emu_kaleido.dll"),
    "x86_64-unknown-linux-gnu": ("linux-x86_64", "libshinki_emu_kaleido.so"),
    "x86_64-apple-darwin": ("macos-x86_64", "libshinki_emu_kaleido.dylib"),
    "aarch64-apple-darwin": ("macos-aarch64", "libshinki_emu_kaleido.dylib"),
    "aarch64-linux-android": ("android-arm64-v8a", "libshinki_emu_kaleido.so"),
    "x86_64-linux-android": ("android-x86_64", "libshinki_emu_kaleido.so"),
}


def validate(blob, target):
    arm = target.startswith("aarch64")
    if "windows" in target:
        if blob[:2] == b"MZ":
            offset, = struct.unpack_from("<I", blob, 60)
            if blob[offset:offset+6] == b"PE\0\0\x64\x86":
                return
    elif "apple" in target:
        if blob[:4] == bytes.fromhex("cffaedfe") and struct.unpack_from("<I", blob, 4)[0] == (0x100000C if arm else 0x1000007):
            return
    elif blob.startswith(b"\x7fELF\x02\x01") and struct.unpack_from("<HH", blob, 16) == (3, 183 if arm else 62):
        if target.endswith("android"):
            if b"libmediandk.so\0" in blob and b"libc.so.6\0" not in blob:
                return
        elif b"libc.so.6\0" in blob:
            return
    raise SystemExit(f"library does not match {target}")


target = os.environ["CORE_TARGET"]
archive, = Path("core-artifact").glob("*.zip")
with zipfile.ZipFile(archive) as package:
    binary = package.read(PLATFORMS[target][1])
validate(binary, target)
if b"shinki_emu_query" not in binary:
    raise SystemExit("missing CoreKit query symbol")
