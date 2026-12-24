"""Pack the local Windows x64 build. No game resources or external binaries."""
import hashlib
import json
import os
import tomllib
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
LIBRARY = "shinki_emu_kaleido.dll"
PLUGIN = "shinki.emu.kaleido"
VERSION = tomllib.loads((HERE / "Cargo.toml").read_text("utf-8"))["package"]["version"]
files = {
    LIBRARY: (TARGET / "release" / LIBRARY).read_bytes(),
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
        "target": "x86_64-pc-windows-msvc",
        "android_context": "optional",
        "implementations": [{"plugin_id": PLUGIN, "family_id": "kaleido"}],
    },
}
out = TARGET / "kaleido-windows-x86_64.zip"
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as archive:
    archive.writestr("core.json", json.dumps(manifest, indent=2))
    for name, data in files.items():
        archive.writestr(name, data)
print(out)
