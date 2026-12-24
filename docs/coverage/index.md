# KAW Windows baseline

SGRE-SC is Steam 4012810 build 25953359, Simplified Chinese, VNDB release unknown. AlpaGit/sgre-rs bdf1bf4 runs the wind3d11data layout through Host::boot and the Squirrel 2.2.4 VM. Scope is this Steam sample only. No other release or family is inferred.

|ID|Execution path|Initial evidence|Required check|
|---|---|---|---|
|P1|Phone close, script scheduler wait and resume|closeAutoPhone:1955 suspended after rooftop|natural advance beyond phone|
|T1|PSB text, per-run layout, glyph selection|SC boxes and baseline shift in dialogue|rendered dialogue with speaker|
|S1|Backup segment save, enumeration and load|system and quick files written, Continue disabled|process restart and actual load|
|A1|Native lifecycle, frames, input, clocked audio|standalone only|Manager consumer test|

## First integration pass (before rendering and save preview fixes)

| ID | Runtime behavior | Verification | Open work |
| --- | --- | --- | --- |
| P1 | Bound environments retain weak references. The VM drops stale stack registers on coroutine swap and runs unowned script destructors between turns. The phone owner can report normal close. | Windows v2 package, two native-timed WebM movies, rooftop phone event, stairwell, conference room and following dialogue reached. No scene jump or synthesized close flag. | Later phone and mail routes are untested. Finalizers do not replace a complete cycle collector. |
| T1 | Use the game’s localized vector face for measurement and drawing, handle inline RGB/reset, escaped line breaks and template substitution. | Simplified Chinese announcement, dialogue, highlighted term, settings and load confirmation inspected at 1920×1080. | All languages, glyphs and line wraps not exhaustively compared. Blue translucent character layers remain in the stairwell and conference room. |
| S1 | DMOVE has sequential reads. Function keys have separate edge state. Unary operators suppress deferred tail calls, including the title menu’s negative save predicate. | SAVE slot 1 and cold CONTINUE → LOAD restore the same room and line. Later inputs advance dialogue. Tested default upstream FileSaveStore, isolated directory. | Thumbnails remain blank. Fixed calendar values, visible focus residue, and small message UI differences on reload. Steam saves, cloud, Quick Load and every slot are unverified. |
| A1 | CoreKit ABI v4, independent v2 core, host audio, 1920×1080 CPU leases, real video, queued mouse/key input, pause/cancel. | Manager run_manager_cli with clocked nullaudiodevice. Save pass 17700 samples, 17362 acquired frames, 402 input messages. Cold load 3260 samples, 3158 acquired frames, 20 input messages. | No device playback test. No Windows release or distribution metadata published. Only the four portable libraries checked for Android ARM64 and WebAssembly. |

Host recognition requires both script and scenario index/body pairs in wind3d11data, each with a nonempty MZS header. This probe does not rely on a per-core registration. The specific producer additionally checks the SGRe executable and resource layout. CoreKit revision e1de471. The test harness copies the first session’s isolated save directory into the second isolated environment, because normal headless runs discard all local state at exit. No game assets, script text or save files belong in this repository.

Initial issue: script/tips.nut reports a missing DialogWindow during boot. The previous host test excluded that exception. Observing a notification does not establish that the whole TIPS viewer works.

The separate Windows Manager development executable also exercised the same ZIP via its headless command with clocked null audio. It restored the isolated save after a cold launch, submitted 20 input messages and acquired 3189 frames. Its final frame matches the second run of the Manager consumer. No interactive desktop window or device output was tested. Core tests passed for 16 VM cases, 4 host cases, 2 input cases and 1 family recognition case. Tests explicitly scoped to functional units do not claim full script coverage.

## Second Windows verification pass

Tested using the desktop Manager headless command with the packaged core, the same SGRe Steam build and the explicit clocked null audio backend. The local ZIP SHA-256 is f57bd9e3a4d92302bb07b5d869552b129f0fba341108622c80cce69f68c38e98.

| ID | Changed behavior | Evidence and scope |
| --- | --- | --- |
| E2 | E-mote RGBA tint uses the low alpha byte and 128 as neutral RGB, with independent node opacity. | The press conference save shows the foreground character without blue transparency. This is a visual comparison against the earlier faulty run, not a pixel match to the original executable. |
| S2 | Render the requested screen subtree, downsample its RGBA pixels to RGB, store the native thumbnail stream, and restore it through RawTex and UID-bound motion objects. | The manual save pass ran 4,350 samples. The new record contains 136,320 RGB bytes (284 × 160), a real local timestamp and a scene preview without the save UI. The existing record with an empty thumbnail was retained. The separate 3,450-sample cold-load pass showed the preview again, restored the dialogue and continued. |
| M2 | Track elapsed time since a nested selector changed. Completed hide clips no longer retain a visible end pose. | A 3,850-sample title test entered EXTRA, returned, traversed CONTINUE to NEW GAME, and re-entered EXTRA. The retired submenu disappeared and one top-level item remained highlighted. |
| T2 | Import the missing DialogWindow base from the supplied game scripts in a separate namespace. The previous error exclusion was removed. | The instrumented host showed no thread errors at sampled checkpoints. The retail debug flag stayed off. TIPS list navigation, text and return are validated independently from notifications. |

The local host, motion, renderer and adapter library tests passed (6 + 13 + 3 + 2). Android ARM64 and wasm32-unknown-unknown cargo check passed for the archive, VM, media, host and renderer crates. No mobile frontend or physical audio device was run. Thumbnail and calendar changes apply to new saves. Existing saves keep their original metadata. The tests do not establish full route compatibility or native Steam save interchange.

The follow-up 3,980-sample TIPS replay selected entries 203 and 108 with confirm, rendered distinct Simplified Chinese descriptions, returned to EXTRA, and then returned to the top level without a stale submenu.
