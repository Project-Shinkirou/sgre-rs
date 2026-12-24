"""Convert local packages to a verified, source-bound CoreKit fork release."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from zipfile import ZipFile, ZipInfo, ZIP_STORED, ZIP_DEFLATED

ROOT = Path(__file__).resolve().parents[2]
REPO = "https://github.com/Project-Shinkirou/sgre-rs"
PLUGIN = "sgre-rs"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--corekit", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("packages", type=Path, nargs="+")
    args = parser.parse_args()
    sys.path.insert(0, str(args.corekit.resolve() / "tools/core-ci"))
    from stage_core import canonical_version, PLATFORMS, WEB_TARGETS
    from verify_core_asset import verify_standalone
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    version, identity, _ = canonical_version(
        ROOT, REPO, revision, PLUGIN, None, ROOT / ".shinki/release-attribution.json")
    runtime = json.loads((ROOT / ".shinki/runtime.json").read_bytes())
    args.out.mkdir(parents=True, exist_ok=True)
    outputs = {}
    for package in args.packages:
        with ZipFile(package) as z:
            manifest = json.loads(z.read("core.json"))
            target = manifest["runtime"]["target"]
            if manifest["plugin_id"] != PLUGIN or manifest["runtime"] != dict(runtime, target=target):
                raise ValueError(f"Wrong runtime in {package}")
            if target in outputs:
                raise ValueError(f"Duplicate target {target}")
            payload = {f["path"]: z.read(f["path"]) for f in manifest["files"]}
            for f in manifest["files"]:
                if hashlib.sha256(payload[f["path"]]).hexdigest() != f["sha256"]:
                    raise ValueError(f"Bad input digest in {package}")
        web = target in WEB_TARGETS
        if web:
            if payload.pop("source-commit.txt").decode() != revision:
                raise ValueError("Web build does not match HEAD")
            spec = json.loads(payload["web.json"])
            spec["version"] = version
            payload["web.json"] = json.dumps(spec, sort_keys=True).encode()
        platform = (PLATFORMS | WEB_TARGETS)[target]
        name = f"shinki-emu-core-{PLUGIN}-{version}-{platform}.zip"
        manifest.update(version=version, identity=identity, files=[
            dict(path=k, sha256=hashlib.sha256(v).hexdigest()) for k, v in sorted(payload.items())
        ])
        raw = json.dumps(manifest, sort_keys=True, indent=2).encode()
        with tempfile.TemporaryDirectory() as td:
            folder = Path(td)
            archive = folder / name
            with ZipFile(archive, "w") as z:
                for path, data in sorted({**payload, "core.json": raw}.items()):
                    info = ZipInfo(path)
                    info.create_system = 3
                    info.external_attr = 0o100644 << 16
                    info.compress_type = ZIP_STORED if web else ZIP_DEFLATED
                    z.writestr(info, data)
            digest = hashlib.sha256(archive.read_bytes()).hexdigest()
            (folder / "core.json").write_bytes(raw)
            receipt = dict(repo=REPO, commit=revision, plugin_id=PLUGIN, target=target,
                           version=version, manifest_sha256=hashlib.sha256(raw).hexdigest(),
                           archive=dict(name=name, size=archive.stat().st_size, sha256=digest))
            (folder / "receipt.json").write_text(json.dumps(receipt), encoding="utf8")
            verify_standalone(folder, PLUGIN, target)
            shutil.copyfile(archive, args.out / name)
            outputs[target] = f"{digest}  {name}\n"
    (args.out / "SHA256SUMS.txt").write_text("".join(sorted(outputs.values())), encoding="ascii", newline="\n")


if __name__ == "__main__":
    main()
