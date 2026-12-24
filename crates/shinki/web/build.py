"""Build Manager-compatible wasm-bindgen glue and the local Web v2 feed."""
import argparse
import sys
import importlib.util
import os
from pathlib import Path
import re
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
PKG = ROOT / "target/web"
parser = argparse.ArgumentParser()
parser.add_argument("--manager", type=Path, default=ROOT.parent / "ShinkiEMU")
parser.add_argument("--base-url", default="http://127.0.0.1:8092")
parser.add_argument("--wasm",type=Path)
args=parser.parse_args()
wasm=args.wasm
if not wasm:
    subprocess.run(["cargo","build","--locked","--release","--target","wasm32-unknown-unknown","-p","shinki-kaleido"],cwd=ROOT,check=True)
    wasm=Path(os.environ.get("CARGO_TARGET_DIR",ROOT/"target"))/"wasm32-unknown-unknown/release/shinki_emu_kaleido.wasm"
tool=os.environ.get("WASM_BINDGEN","wasm-bindgen")
if subprocess.check_output([tool,"--version"],text=True).strip()!="wasm-bindgen 0.2.130":
    raise RuntimeError("wasm-bindgen 0.2.130 required")
subprocess.run([tool,str(wasm),"--target","web","--no-typescript","--out-dir",str(PKG)],check=True)
js=PKG/"shinki_emu_kaleido.js"
src=js.read_text(encoding="utf8")
# The generated glue aliases allocators when stripping. Export the actual
# functions used by its string marshaller under the names CoreKit consumes.
alloc=set(re.findall(r"passStringToWasm\d+\(\w+, wasm\.(\w+), wasm\.",src))
free=set(re.findall(r"wasm\.(\w+)\(deferred\w+, deferred\w+, 1\)",src))
if len(alloc)!=1 or len(free)!=1 or "__wbg_init as default" not in src:
    raise RuntimeError("unexpected wasm-bindgen allocator bindings")
src=src.replace("__wbg_init as default","initCore as default")
src+="\nasync function initCore(options) { const api=await __wbg_init(options); return {...api,__wbindgen_malloc:api."+alloc.pop()+",__wbindgen_free:api."+free.pop()+"}; }\n"
js.write_text(src,encoding="utf8")
spec=importlib.util.spec_from_file_location("manager_web",args.manager/"Platforms/Web/web.py")
web=importlib.util.module_from_spec(spec)
sys.dont_write_bytecode = True
spec.loader.exec_module(web)
out=ROOT/"target/web-feed"
out.mkdir(parents=True,exist_ok=True)
entry=web.package_core(ROOT,HERE/"web.json",PKG,out,args.base_url)
web.write_feed(out,[entry])
print(out)
