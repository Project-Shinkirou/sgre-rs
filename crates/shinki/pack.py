"""Package one native Kaleido core, checking its OS, word size and machine type."""
import argparse
import struct
import subprocess
import hashlib
import json
import os
import tomllib
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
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


parser = argparse.ArgumentParser()
parser.add_argument("--target", choices=PLATFORMS)
parser.add_argument("--library", type=Path)
parser.add_argument("--out-dir", type=Path, default=TARGET)
args = parser.parse_args()
host = next(line[6:] for line in subprocess.check_output(["rustc", "-vV"], text=True).splitlines() if line.startswith("host: "))
target = args.target or host
if target not in PLATFORMS:
    parser.error("unsupported host, pass an explicit --target")
platform, LIBRARY = PLATFORMS[target]
path = args.library or (TARGET / (target if args.target else "") / "release" / LIBRARY)
binary = path.read_bytes()
validate(binary, target)
if b"shinki_emu_query" not in binary:
    raise SystemExit("missing CoreKit query symbol")
PLUGIN = "shinki.emu.kaleido"
VERSION = tomllib.loads((HERE / "Cargo.toml").read_text("utf-8"))["package"]["version"]
files = {
    LIBRARY: binary,
    "licenses/sgre-rs.txt": (ROOT / "LICENSE").read_bytes(),
    "licenses/GPL-3.0.txt": (HERE / "LICENSE").read_bytes(),
    "README.md": (HERE / "README.md").read_bytes(),
}
manifest = {
    "schema": "shinki.emu.core_package.v2",
    "plugin_id": PLUGIN,
    "version": VERSION,
    "abi": "shinki.emu.native.c.v4",
    "library": LIBRARY,
    "files": [{"path": name, "sha256": hashlib.sha256(data).hexdigest()}
              for name, data in sorted(files.items())],
    "runtime": {
        "display_name": "Kaleido ADV Workshop",
        "target": target,
        "android_context": "optional",
        "implementations": [{"plugin_id": PLUGIN, "family_id": "kaleido"}],
    },
}
args.out_dir.mkdir(parents=True, exist_ok=True)
out = args.out_dir / f"kaleido-{platform}.zip"
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as archive:
    archive.writestr("core.json", json.dumps(manifest, indent=2))
    for name, data in files.items():
        archive.writestr(name, data)
print(out)
