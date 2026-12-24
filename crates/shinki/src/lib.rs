//! KAW ABI v4 adapter. Boundary and surface lease plumbing adapted from
//! shinki-emu-flyingshine 8654a92 (GPL-3.0-only).
#![deny(unsafe_op_in_unsafe_fn)]
mod player;
use player::{CanvasShared, InputEvent, InputState};
use shinki_emu_abi as abi;
use shinki_emu_sdk::host_audio::HostAudioSink;
use shinki_emu_sdk::native::lease_cpu;
use shinki_emu_sdk::runtime::AudioSink;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::ptr;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
};
use std::thread::JoinHandle;

const PLUGIN_ID: abi::Bytes = abi::Bytes::from_static(b"shinki.emu.kaleido");
const FAMILY_ID: abi::Bytes = abi::Bytes::from_static(b"kaleido");
const FAMILY_NAME: abi::Bytes = abi::Bytes::from_static(b"Kaleido ADV Workshop");
const FORMATS: [abi::Bytes; 1] = [FAMILY_ID];

const CONFIGS: [abi::Bytes; 4] = [
    abi::Bytes::from_static(b"schinese"),
    abi::Bytes::from_static(b"tchinese"),
    abi::Bytes::from_static(b"en"),
    abi::Bytes::from_static(b"ja"),
];
const CONFIG_LABELS: [abi::Bytes; 4] = [
    abi::Bytes::from_static(b"Simplified Chinese"),
    abi::Bytes::from_static(b"Traditional Chinese"),
    abi::Bytes::from_static(b"English"),
    abi::Bytes::from_static(b"Japanese"),
];
const LANGUAGE_FIELD: abi::ConfigField = abi::ConfigField {
    id: abi::Bytes::from_static(b"language"),
    label: abi::Bytes::from_static(b"Language"),
    group: abi::Bytes::from_static(b"Language"),
    default_value: abi::ConfigValue {
        kind: abi::VALUE_ENUM,
        reserved: 0,
        integer: 0,
        number: 0.0,
        text: CONFIGS[0],
    },
    integer_min: 0,
    integer_max: 0,
    number_min: 0.0,
    number_max: 0.0,
    max_bytes: 0,
    flags: 0,
    choices: CONFIGS.as_ptr(),
    choice_count: CONFIGS.len(),
    description: abi::Bytes::from_static(b"Game language for a new system save."),
    choice_labels: CONFIG_LABELS.as_ptr(),
    step: 0.0,
    unit: abi::Bytes::EMPTY,
};
const CONFIGURATION: [abi::ConfigField; 2] = [
    LANGUAGE_FIELD,
    abi::ConfigField {
        id: abi::Bytes::from_static(b"save_root"),
        label: abi::Bytes::from_static(b"Save directory"),
        group: abi::Bytes::from_static(b"Storage"),
        default_value: abi::ConfigValue {
            kind: abi::VALUE_STRING,
            text: abi::Bytes::EMPTY,
            ..LANGUAGE_FIELD.default_value
        },
        max_bytes: 4096,
        flags: abi::CONFIG_FLAG_DIRECTORY_PATH,
        choices: ptr::null(),
        choice_labels: ptr::null(),
        choice_count: 0,
        description: abi::Bytes::from_static(b"Separate writable directory for this game."),
        ..LANGUAGE_FIELD
    },
];

struct Session {
    session_epoch: u64,
    output_epoch: u64,
    state: Arc<AtomicU32>,
    error: Arc<Mutex<Option<abi::Error>>>,
    audio: Arc<HostAudioSink>,
    canvas: Arc<CanvasShared>,
    leases: Arc<AtomicUsize>,
    cancel: Arc<AtomicBool>,
    input: Arc<InputState>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

fn boundary(
    error: *mut abi::Error,
    run: impl FnOnce() -> Result<(), (abi::Status, &'static str, String)>,
) -> abi::Status {
    let result = catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(|_| {
        Err((
            abi::PANICKED,
            "KALEIDO_PANICKED",
            "core callback panicked".into(),
        ))
    });
    match result {
        Ok(()) => {
            if !error.is_null() {
                unsafe { error.write(abi::Error::default()) };
            }
            abi::OK
        }
        Err((abi::NO_MATCH, _, _)) => {
            if !error.is_null() {
                unsafe { error.write(abi::Error::default()) };
            }
            abi::NO_MATCH
        }
        Err((status, code, message)) => {
            if !error.is_null() {
                let mut e = abi::Error::default();
                e.set(code, &message);
                unsafe { error.write(e) }
            }
            status
        }
    }
}

unsafe extern "C" fn describe(output: *mut abi::Descriptor, error: *mut abi::Error) -> abi::Status {
    boundary(error, || {
        if output.is_null() {
            return Err((
                abi::INVALID_ARGUMENT,
                "KALEIDO_DESCRIBE",
                "null descriptor".into(),
            ));
        }
        let descriptor = abi::Descriptor {
            header: abi::Header::of::<abi::Descriptor>(),
            family_id: FAMILY_ID,
            plugin_id: PLUGIN_ID,
            version: abi::Bytes::from_static(env!("CARGO_PKG_VERSION").as_bytes()),
            behavior: Some(abi::behaviors!(abi::CAP_CPU_SURFACE => 1)),
            formats: FORMATS.as_ptr(),
            format_count: FORMATS.len(),
            configuration: CONFIGURATION.as_ptr(),
            configuration_count: CONFIGURATION.len(),
            display_name: abi::Bytes::from_static(b"Kaleido ADV Workshop"),
            family_name: FAMILY_NAME,
            render: abi::RenderExtentSupport::default(),
        };
        unsafe { output.write(descriptor) };
        Ok(())
    })
}

thread_local! {
    static GAME_ID: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

fn supported(dir: &std::path::Path) -> bool {
    dir.join("sgre_steam.exe").is_file()
        && ["scenario", "script", "font", "motion", "image"]
            .iter()
            .all(|part| {
                ["_info.psb.m", "_body.bin"].iter().all(|suffix| {
                    dir.join("wind3d11data")
                        .join(format!("{part}{suffix}"))
                        .is_file()
                })
            })
}
unsafe extern "C" fn probe(
    path: abi::Bytes,
    output: *mut abi::ProbeResult,
    error: *mut abi::Error,
) -> abi::Status {
    boundary(error, || {
        if output.is_null() {
            return Err((
                abi::INVALID_ARGUMENT,
                "KALEIDO_PROBE",
                "null probe output".into(),
            ));
        }
        let path_text = unsafe { path.text(32768) }.map_err(|_| {
            (
                abi::INVALID_ARGUMENT,
                "KALEIDO_PROBE",
                "invalid path".into(),
            )
        })?;
        let dir = std::path::Path::new(path_text);
        if !supported(dir) {
            return Err((abi::NO_MATCH, "", String::new()));
        }
        let game_id = GAME_ID.with(|storage| {
            let mut id = storage.borrow_mut();
            *id = dir.file_name().map_or_else(
                || "kaleido".to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            abi::Bytes::new(id.as_bytes())
        });
        unsafe {
            output.write(abi::ProbeResult {
                game_id,
                format: FAMILY_ID,
                confidence_permyriad: 10_000,
                reserved: 0,
            });
        }
        Ok(())
    })
}

unsafe extern "C" fn initialize(
    _diagnostics: *const abi::Diagnostics,
    error: *mut abi::Error,
) -> abi::Status {
    boundary(error, || Ok(()))
}

struct OpenOptions {
    language: String,
    saves: Option<PathBuf>,
}

fn parse_config(entries: &[abi::ConfigEntry]) -> Result<OpenOptions, String> {
    let mut options = OpenOptions {
        language: "schinese".into(),
        saves: None,
    };
    for entry in entries {
        let id =
            unsafe { entry.id.text(128) }.map_err(|_| "invalid configuration id".to_string())?;
        let field = CONFIGURATION
            .iter()
            .find(|f| unsafe { f.id.text(128) }.ok() == Some(id))
            .ok_or_else(|| format!("unknown configuration field {id}"))?;
        let accepts = unsafe { field.accepts(&entry.value) }
            .map_err(|_| format!("invalid value for {id}"))?;
        if !accepts {
            return Err(format!("invalid value for {id}"));
        }
        let value = unsafe { entry.value.text.text(4096) }.map_err(|_| "invalid config text")?;
        match id {
            "language" => options.language = value.into(),
            "save_root" if !value.is_empty() => options.saves = Some(value.into()),
            _ => {}
        }
    }
    Ok(options)
}

unsafe extern "C" fn open(
    raw_request: *const abi::OpenRequest,
    output: *mut abi::OpenResult,
    error: *mut abi::Error,
) -> abi::Status {
    boundary(error, || {
        if output.is_null() {
            return Err((
                abi::INVALID_ARGUMENT,
                "KALEIDO_OPEN",
                "null open output".into(),
            ));
        }
        unsafe { (&raw mut (*output).session).write(ptr::null_mut()) };
        if !raw_request.is_aligned() {
            return Err((
                abi::INVALID_ARGUMENT,
                "KALEIDO_OPEN",
                "misaligned request".into(),
            ));
        }
        let request = unsafe { raw_request.as_ref() }
            .ok_or_else(|| (abi::INVALID_ARGUMENT, "KALEIDO_OPEN", "null request".into()))?;
        if !request.header.accepts::<abi::OpenRequest>()
            || !request.host.header.accepts::<abi::HostServices>()
            || request.session_epoch == 0
            || request.host.cancellation.is_cancelled.is_none()
        {
            return Err((
                abi::INVALID_ARGUMENT,
                "KALEIDO_OPEN",
                "invalid open request".into(),
            ));
        }
        if request.render_extent != abi::Extent::default() {
            return Err((
                abi::INVALID_ARGUMENT,
                "KALEIDO_OPEN",
                "dynamic render extent is not supported".into(),
            ));
        }
        let entries = unsafe {
            abi::borrowed_array(
                request.configuration,
                request.configuration_count,
                CONFIGURATION.len() + 8,
            )
        }
        .map_err(|_| {
            (
                abi::INVALID_ARGUMENT,
                "KALEIDO_OPEN",
                "invalid configuration array".into(),
            )
        })?;
        if entries.len() > CONFIGURATION.len() {
            return Err((
                abi::INVALID_ARGUMENT,
                "KALEIDO_OPEN",
                "too many configuration entries".into(),
            ));
        }
        let options =
            parse_config(entries).map_err(|m| (abi::INVALID_ARGUMENT, "KALEIDO_CONFIG", m))?;
        let path_text = unsafe { request.game_path.text(32768) }.map_err(|_| {
            (
                abi::INVALID_ARGUMENT,
                "KALEIDO_OPEN",
                "invalid game path".into(),
            )
        })?;
        let game_dir = PathBuf::from(path_text);
        if !game_dir.is_dir() {
            return Err((
                abi::INVALID_ARGUMENT,
                "KALEIDO_OPEN",
                "game path is not a directory".into(),
            ));
        }
        if !supported(&game_dir) {
            return Err((abi::NO_MATCH, "", String::new()));
        }
        let sink = unsafe { HostAudioSink::from_request(raw_request) }.map_err(|_| {
            (
                abi::CORE_ERROR,
                "KALEIDO_AUDIO_SERVICE",
                "invalid audio output service".into(),
            )
        })?;
        let cancel = Arc::new(AtomicBool::new(false));
        let input = Arc::new(InputState::new());
        let canvas = Arc::new(CanvasShared::new());
        let audio = Arc::new(sink.ok_or((
            abi::UNSUPPORTED,
            "KALEIDO_AUDIO",
            "Host audio output required".into(),
        ))?);
        let state = Arc::new(AtomicU32::new(abi::SESSION_RUNNING));
        let error = Arc::new(Mutex::new(None));
        let worker = {
            let (state, err, cancel, input, canvas, audio) = (
                state.clone(),
                error.clone(),
                cancel.clone(),
                input.clone(),
                canvas.clone(),
                audio.clone(),
            );
            std::thread::Builder::new()
                .name("kaleido".into())
                .stack_size(32 * 1024 * 1024)
                .spawn(move || {
                    let result = catch_unwind(AssertUnwindSafe(|| {
                        player::run(game_dir, options, &cancel, &input, &canvas, &audio)
                    }));
                    match result {
                        Ok(Ok(())) => state.store(abi::SESSION_FINISHED, Ordering::Release),
                        other => {
                            let message = match other {
                                Ok(Err(e)) => format!("{e:#}"),
                                _ => "runtime panic".to_string(),
                            };
                            let mut report = abi::Error::default();
                            report.set("KALEIDO_RUNTIME", &message);
                            *err.lock().unwrap() = Some(report);
                            state.store(abi::SESSION_FAILED, Ordering::Release);
                        }
                    }
                })
                .map_err(|e| (abi::CORE_ERROR, "KALEIDO_WORKER", e.to_string()))?
        };
        let session = Box::new(Session {
            session_epoch: request.session_epoch,
            output_epoch: 1,
            state,
            error,
            audio,
            canvas,
            leases: Arc::new(AtomicUsize::new(0)),
            cancel,
            input,
            worker: Mutex::new(Some(worker)),
        });
        unsafe {
            output.write(abi::OpenResult {
                session: Box::into_raw(session).cast(),
                context_epoch: 1,
                output_epoch: 1,
                surface: abi::SurfaceInfo {
                    kind: abi::SURFACE_CPU,
                    pixel_format: abi::PIXEL_RGBA8,
                    color: abi::COLOR_SRGB,
                    alpha: abi::ALPHA_OPAQUE,
                    rows: abi::ROWS_TOP_DOWN,
                    logical: abi::Extent {
                        width: 1920,
                        height: 1080,
                    },
                    raster: abi::Extent {
                        width: 1920,
                        height: 1080,
                    },
                    stride: 7680,
                },
            });
        }
        Ok(())
    })
}

fn translate_input(event: &abi::InputEvent) -> Option<InputEvent> {
    player::translate(event)
}

unsafe extern "C" fn input(
    handle: abi::Session,
    events: *const abi::InputEvent,
    count: usize,
    error: *mut abi::Error,
) -> abi::Status {
    boundary(error, || {
        let session = unsafe { handle.cast::<Session>().as_ref() }.ok_or_else(|| {
            (
                abi::INVALID_ARGUMENT,
                "KALEIDO_INPUT",
                "null session".into(),
            )
        })?;
        let events = unsafe { abi::borrowed_array(events, count, 256) }.map_err(|_| {
            (
                abi::INVALID_ARGUMENT,
                "KALEIDO_INPUT",
                "invalid input array".into(),
            )
        })?;
        for event in events {
            if let Some(translated) = translate_input(event) {
                session.input.push(translated);
            }
        }
        Ok(())
    })
}

unsafe extern "C" fn control(
    handle: abi::Session,
    code: u32,
    error: *mut abi::Error,
) -> abi::Status {
    boundary(error, || {
        let session = unsafe { handle.cast::<Session>().as_ref() }.ok_or_else(|| {
            (
                abi::INVALID_ARGUMENT,
                "KALEIDO_CONTROL",
                "null session".into(),
            )
        })?;
        match code {
            abi::CONTROL_PAUSE | abi::CONTROL_RESUME => {
                session.input.pause(code == abi::CONTROL_PAUSE);
                Ok(())
            }
            _ => Err((
                abi::UNSUPPORTED,
                "KALEIDO_CONTROL",
                "unsupported control".into(),
            )),
        }
    })
}

unsafe extern "C" fn state(
    handle: abi::Session,
    output: *mut abi::SessionState,
    error: *mut abi::Error,
) -> abi::Status {
    boundary(error, || {
        let session = unsafe { handle.cast::<Session>().as_ref() }.ok_or_else(|| {
            (
                abi::INVALID_ARGUMENT,
                "KALEIDO_STATE",
                "null session".into(),
            )
        })?;
        if output.is_null() {
            return Err((
                abi::INVALID_ARGUMENT,
                "KALEIDO_STATE",
                "null state output".into(),
            ));
        }
        let mut state_value = session.state.load(Ordering::Acquire);
        if session.cancel.load(Ordering::Acquire) && state_value == abi::SESSION_RUNNING {
            state_value = abi::SESSION_FINISHED;
        }
        let err = if state_value == abi::SESSION_FAILED {
            session.error.lock().unwrap().clone().unwrap_or_else(|| {
                let mut e = abi::Error::default();
                e.set("KALEIDO_RUNTIME", "session failed");
                e
            })
        } else {
            abi::Error::default()
        };
        unsafe {
            output.write(abi::SessionState {
                state: state_value,
                flags: 0,
                context_epoch: 1,
                output_epoch: session.output_epoch,
                error: err,
            });
        }
        Ok(())
    })
}

unsafe extern "C" fn frame_extension(
    handle: abi::Session,
    previous: abi::FrameIdentity,
    output: *mut abi::FrameSurface,
    error: *mut abi::Error,
) -> abi::Status {
    boundary(error, || {
        let session = unsafe { handle.cast::<Session>().as_ref() }.ok_or_else(|| {
            (
                abi::INVALID_ARGUMENT,
                "KALEIDO_FRAME",
                "null session".into(),
            )
        })?;
        if output.is_null() {
            return Err((
                abi::INVALID_ARGUMENT,
                "KALEIDO_FRAME",
                "null frame output".into(),
            ));
        }
        let info = abi::SurfaceInfo {
            kind: abi::SURFACE_CPU,
            pixel_format: abi::PIXEL_RGBA8,
            color: abi::COLOR_SRGB,
            alpha: abi::ALPHA_OPAQUE,
            rows: abi::ROWS_TOP_DOWN,
            logical: abi::Extent {
                width: 1920,
                height: 1080,
            },
            raster: abi::Extent {
                width: 1920,
                height: 1080,
            },
            stride: 7680,
        };
        let mut surface = abi::FrameSurface {
            state: abi::FRAME_PENDING,
            reserved: 0,
            identity: abi::FrameIdentity {
                session_epoch: session.session_epoch,
                output_epoch: session.output_epoch,
                generation: 0,
            },
            timestamp_ns: 0,
            info,
            cpu: abi::CpuLease {
                pixels: abi::Bytes::EMPTY,
                owner: ptr::null_mut(),
                release: None,
            },
        };
        if let Some(published) = session.canvas.output.lock().unwrap().as_ref() {
            surface.identity.generation = published.generation;
            surface.timestamp_ns = published.timestamp_ns;
            if surface.identity == previous {
                surface.state = abi::FRAME_UNCHANGED;
            } else if let Some(lease) = lease_cpu(&published.pixels, &session.leases, |pixels| {
                pixels.as_slice()
            }) {
                surface.cpu = lease;
                surface.state = abi::FRAME_READY;
            }
        }
        unsafe { output.write(surface) };
        Ok(())
    })
}

unsafe extern "C" fn cancel(handle: abi::Session) {
    if let Some(session) = unsafe { handle.cast::<Session>().as_ref() } {
        session.cancel.store(true, Ordering::Release);
        let _ = session.audio.cancel();
    }
}

unsafe extern "C" fn close(handle: abi::Session, error: *mut abi::Error) -> abi::Status {
    boundary(error, || {
        if handle.is_null() {
            return Err((
                abi::INVALID_ARGUMENT,
                "KALEIDO_CLOSE",
                "null session".into(),
            ));
        }
        let session = unsafe { Box::from_raw(handle.cast::<Session>()) };
        session.cancel.store(true, Ordering::Release);
        let _ = session.audio.cancel();
        if let Some(worker) = session.worker.lock().unwrap().take() {
            let _ = worker.join();
        }
        Ok(())
    })
}

static PROBE: abi::ProbeV1 = abi::ProbeV1 {
    header: abi::ProbeV1::HEADER,
    probe: Some(probe),
};
static CPU_FRAME: abi::CpuFrameV1 = abi::CpuFrameV1 {
    header: abi::CpuFrameV1::HEADER,
    frame: Some(frame_extension),
};
static SESSION_CONTROL: abi::SessionControlV1 = abi::SessionControlV1 {
    header: abi::SessionControlV1::HEADER,
    control: Some(control),
};
static DIAGNOSTICS: abi::DiagnosticsSinkV1 = abi::DiagnosticsSinkV1 {
    header: abi::DiagnosticsSinkV1::HEADER,
    initialize: Some(initialize),
};

unsafe extern "C" fn extension(
    name: abi::Bytes,
    version: u32,
    output: *mut *const c_void,
) -> abi::Status {
    if output.is_null() {
        return abi::INVALID_ARGUMENT;
    }
    unsafe { output.write(ptr::null()) };
    if version != 1 {
        return abi::UNSUPPORTED;
    }
    let Ok(name) = (unsafe { name.text(64) }) else {
        return abi::INVALID_ARGUMENT;
    };
    let table: Option<*const c_void> = match name.as_bytes() {
        abi::PROBE_EXTENSION => Some(ptr::from_ref(&PROBE).cast()),
        abi::CPU_FRAME_EXTENSION => Some(ptr::from_ref(&CPU_FRAME).cast()),
        abi::SESSION_CONTROL_EXTENSION => Some(ptr::from_ref(&SESSION_CONTROL).cast()),
        abi::DIAGNOSTICS_EXTENSION => Some(ptr::from_ref(&DIAGNOSTICS).cast()),
        abi::AUDIO_OUTPUT_EXTENSION => Some(ptr::from_ref(&abi::AUDIO_OUTPUT_MARKER).cast()),
        _ => None,
    };
    if let Some(table) = table {
        unsafe { output.write(table) };
        abi::OK
    } else {
        abi::UNSUPPORTED
    }
}

static CORE_API: abi::CoreApi = abi::CoreApi {
    header: abi::Header::of::<abi::CoreApi>(),
    layout: abi::CORE_LAYOUT,
    describe: Some(describe),
    open: Some(open),
    input: Some(input),
    state: Some(state),
    cancel: Some(cancel),
    close: Some(close),
    extension: Some(extension),
};

/// Query entry for a dynamically loaded core package.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shinki_emu_query(
    version: u32,
    output: *mut *const abi::CoreApi,
) -> abi::Status {
    if output.is_null() {
        return abi::INVALID_ARGUMENT;
    }
    unsafe { output.write(ptr::null()) };
    if version != abi::ABI_VERSION {
        return abi::UNSUPPORTED;
    }
    unsafe { output.write(&CORE_API) };
    abi::OK
}
