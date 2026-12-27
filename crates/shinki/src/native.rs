use super::*;
#[path = "player.rs"]
mod player;
use player::{CanvasShared, InputEvent, InputState};
use shinki_emu_sdk::host_audio::HostAudioSink;
use shinki_emu_sdk::native::lease_cpu;
use shinki_emu_sdk::runtime::AudioSink;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
};
use std::thread::JoinHandle;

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
    worker: Mutex<Option<JoinHandle<Option<wgpu::Instance>>>>,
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
    shared: Option<SharedOutput>,
    language: String,
    saves: Option<PathBuf>,
}

fn parse_config(entries: &[abi::ConfigEntry]) -> Result<OpenOptions, String> {
    let mut options = OpenOptions {
        shared: None,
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

pub(super) unsafe extern "C" fn open(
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
        let mut options =
            parse_config(entries).map_err(|m| (abi::INVALID_ARGUMENT, "KALEIDO_CONFIG", m))?;
        options.shared = unsafe { SharedOutput::negotiate(request) };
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
                    // On Mesa the driver owns TLS destructors. Drop the instance on
                    // the joining thread after all thread-local cleanup has run.
                    let mut instance = None;
                    let result = catch_unwind(AssertUnwindSafe(|| {
                        let mut desc = wgpu::InstanceDescriptor::default();
                        // Avoid initializing EGL in addition to Vulkan on Linux. In WSL
                        // the unused D3D12 EGL driver may unload before its TLS cleanup.
                        if cfg!(target_os = "linux") {
                            desc.backends = wgpu::Backends::VULKAN;
                        }
                        let gpu = instance.insert(wgpu::Instance::new(&desc));
                        player::run(game_dir, options, &cancel, &input, &canvas, &audio, gpu)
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
                    instance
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

pub(super) unsafe extern "C" fn input(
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

pub(super) unsafe extern "C" fn state(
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

pub(super) unsafe extern "C" fn cancel(handle: abi::Session) {
    if let Some(session) = unsafe { handle.cast::<Session>().as_ref() } {
        session.cancel.store(true, Ordering::Release);
        let _ = session.audio.cancel();
    }
}

pub(super) unsafe extern "C" fn close(handle: abi::Session, error: *mut abi::Error) -> abi::Status {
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

pub(super) unsafe extern "C" fn extension(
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

#[path = "interop.rs"]
mod interop;
use interop::SharedOutput;
