"""Build the ShinkiEMU adapter. CoreKit resolves and verifies its native closure."""
import argparse
from pathlib import Path
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--target", required=True)
parser.add_argument("--mode", choices=["standalone"], required=True)
parser.add_argument("--out", type=Path, required=True)
args = parser.parse_args()
args.out.mkdir(parents=True, exist_ok=True)
with (args.out / "cargo.jsonl").open("wb") as messages:
    subprocess.run([
        "cargo", "build", "--locked", "--release", "--lib", "--target", args.target,
        "--message-format=json-render-diagnostics", "-p", "shinki-kaleido",
    ], stdout=messages, check=True)
