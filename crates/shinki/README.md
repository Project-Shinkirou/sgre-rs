# sgre-rs for ShinkiEMU

sgre-rs runs a local Steam installation of STEINS;GATE RE:BOOT. It is an independent CoreKit v4 core, packaged in the ShinkiEMU v2 format. Use Manager 0.8.1 or later for Kaleido ADV Workshop detection. Select the installation root containing sgre_steam.exe and wind3d11data. The game, FFmpeg and Manager are not bundled.

| Platform | Runtime | Package target |
| --- | --- | --- |
| Windows | Desktop FFmpeg on PATH | x86_64-pc-windows-msvc |
| Linux | Vulkan and desktop FFmpeg on PATH | x86_64-unknown-linux-gnu |
| Android | Manager-owned output and MediaNDK, API 26+ build | aarch64-linux-android, x86_64-linux-android |
| Web (experimental) | Manager Worker, OffscreenCanvas, WebCodecs, WebGPU or WebGL2 | wasm32-unknown-unknown |
| macOS (source only) | Desktop FFmpeg on PATH, Apple SDK required to link | aarch64-apple-darwin, x86_64-apple-darwin |

Import the matching native ZIP into Manager. Use an absolute writable save_root outside the game directory, especially on Android where a desktop home directory may be unavailable. The Android ZIP is a dynamic core, not an APK. The browser build needs a secure context and the experimental Manager Web loader. It reads local File handles by slice and sends save changes through Manager under KaleidoSaves/. Use a compatible Chromium browser with VP9 and Opus WebCodecs support.

The language defaults to Simplified Chinese. Use separate saves per game installation. Original game save interchange is unverified. Enter confirms, Escape cancels, arrows navigate, 1 or F9 opens the system menu and F8 requests a quick save.

## Local builds

Run these from the repository root. Windows users can invoke Cargo through ./x.sh.

~~~sh
cargo build --locked --release -p shinki-kaleido
cargo ndk -t arm64-v8a -t x86_64 --platform 26 build --locked --release -p shinki-kaleido
python crates/shinki/web/build.py --manager ../ShinkiEMU
~~~

For Web install wasm-bindgen-cli 0.2.130 and the wasm32-unknown-unknown Rust target. Point WASM_BINDGEN at the executable if necessary. The Web build emits target/web and target/web-feed for Manager experimental packaging. Pass crates/shinki/web/web.json as the producer descriptor to Platforms/Web/web.py after building. For native headless testing explicitly pass --audio-device nullaudiodevice to Manager. This keeps PCM mixing and timing active without testing a physical device.

## Attribution

The adapter uses CoreKit e1de471. The ABI boundary and CPU lease plumbing were adapted from shinki-emu-flyingshine 8654a92 (GPL-3.0-only). Upstream engine code comes from AlpaGit/sgre-rs bdf1bf4 (ISC). The combined core is GPL-3.0-only. Source and dependency revisions are available in the release tag and Cargo.lock.

## Catalog packages

Starting with release 0.1.1, the registered fork ID is `sgre-rs`. The engine family remains `kaleido`. For users of the earlier local package (`shinki.emu.kaleido`), select the new core and keep the existing save directory. Back up saves before switching.

The release tag names the user-facing version. Catalog ZIPs use the CoreKit fork version derived from the upstream commit, adapter commit and reviewed sequence in `.shinki/release-attribution.json`.

Use the adapter branch workflow in `.github/workflows/ci.yml`. Native jobs build through `.shinki/core-ci.py` and CoreKit, including runtime dependencies and notices. Web staging uses the same release identity. Publication requires a fresh sequence, a matching external release tag and a commit reachable from the tracked shinki adapter branch. The existing 0.1.1 sequence is already published.

## Native presentation

On Windows the adapter negotiates CoreKit GPU Interop v1 with the D3D12 v1
backend. It first renders directly into a Manager-owned target. If that
format or target is unavailable, it can submit a private texture for a GPU
copy. Older hosts can use the original shared_texture service. A host without
a compatible service receives CPU_FRAME. The same CPU path remains available
after GPU submission fails. The adapter allocates private targets and CPU
readback buffers only when needed.

These paths preserve the engine's 1920×1080 logical coordinates and fixed
internal resolution, clocked PCM and scripted screen captures. The final
texture can use host output filtering. Per-asset upscaling would require
layer or asset registration. Web uses the existing browser adapter.
