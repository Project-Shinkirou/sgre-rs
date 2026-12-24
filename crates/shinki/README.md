# Kaleido for ShinkiEMU

Local Windows x64 development build targeting the Steam edition of STEINS;GATE RE:BOOT. Select the installed game directory with its original EXE and wind3d11data. The host must provide ABI v4 audio output and KAW recognition. Install FFmpeg on PATH for movies. Use --audio-device nullaudiodevice for headless tests.

The language defaults to Simplified Chinese. Use a separate absolute save_root for each installation. Saves are owned by this runtime. Original game save compatibility is unverified.

Build with ./x.sh build -p shinki-kaleido --release and python crates/shinki/pack.py from the checkout. The adapter uses CoreKit e1de471. The ABI boundary and CPU lease plumbing were adapted from shinki-emu-flyingshine 8654a92 (GPL-3.0-only). Upstream engine code comes from AlpaGit/sgre-rs bdf1bf4 (ISC). The combined core is GPL-3.0-only. No game resources or FFmpeg binary are included.
