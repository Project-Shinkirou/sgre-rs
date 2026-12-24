//! The asynchronous browser frontend owns the VM, surface and browser files.
//! The native table exposes that same worker session, never a second game loop.
use super::*;
use js_sys::{Float32Array, Function, Uint8Array};
use sgre_web::wasm_runtime::WasmRuntime;
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    rc::Rc,
};
use wasm_bindgen::prelude::*;
thread_local! { static DRIVER:RefCell<Option<Rc<Driver>>>=const {RefCell::new(None)}; }
struct Driver {
    input: Function,
    mix: Function,
    snap: Function,
    stop: Function,
    state: Cell<u32>,
    generation: Cell<u64>,
    width: Cell<u32>,
    height: Cell<u32>,
    epoch: Cell<u64>,
}
#[wasm_bindgen]
pub async fn create_game(
    canvas: web_sys::OffscreenCanvas,
    w: u32,
    h: u32,
    exe: &[u8],
    language: String,
    rate: u32,
    files: &js_sys::Map,
    saves: String,
    gl: bool,
) -> Result<WasmRuntime, JsValue> {
    let source = sgre_web::wasm_runtime::extract_seed_from_exe(exe)?;
    WasmRuntime::create_offscreen(
        canvas,
        w,
        h,
        source,
        language,
        rate,
        files,
        &js_sys::Map::new(),
        &js_sys::Map::new(),
        &saves,
        gl,
    )
    .await
}
#[wasm_bindgen]
pub fn bind_worker(
    input: Function,
    mix: Function,
    snap: Function,
    stop: Function,
    width: u32,
    height: u32,
) -> Result<(), JsValue> {
    DRIVER.with_borrow_mut(|slot| {
        if slot.is_some() {
            return Err(JsValue::from_str("Kaleido is already open"));
        }
        *slot = Some(Rc::new(Driver {
            input,
            mix,
            snap,
            stop,
            state: Cell::new(abi::SESSION_RUNNING),
            generation: Cell::new(0),
            width: Cell::new(width),
            height: Cell::new(height),
            epoch: Cell::new(0),
        }));
        Ok(())
    })
}
#[wasm_bindgen]
pub fn end_worker() {
    if let Some(d) = DRIVER.take() {
        d.state.set(abi::SESSION_FINISHED);
    }
}
#[wasm_bindgen]
pub fn present_worker(w: u32, h: u32) {
    DRIVER.with_borrow(|s| {
        if let Some(d) = s {
            d.width.set(w);
            d.height.set(h);
            d.generation.set(d.generation.get() + 1)
        }
    });
}
#[wasm_bindgen(js_name=renderAudio)]
pub fn render_audio(out: Float32Array) -> Result<(), JsValue> {
    if let Some(d) = DRIVER.with_borrow(Clone::clone) {
        if d.state.get() == abi::SESSION_RUNNING {
            d.mix.call1(&JsValue::NULL, &out)?;
        }
    }
    Ok(())
}
impl Driver {
    fn surface(&self) -> abi::SurfaceInfo {
        let raster = abi::Extent {
            width: self.width.get(),
            height: self.height.get(),
        };
        abi::SurfaceInfo {
            kind: abi::SURFACE_CPU,
            pixel_format: abi::PIXEL_RGBA8,
            color: abi::COLOR_SRGB,
            alpha: abi::ALPHA_OPAQUE,
            rows: abi::ROWS_TOP_DOWN,
            logical: raster,
            raster,
            stride: self.width.get() as u64 * 4,
        }
    }
}
fn driver(h: abi::Session) -> Option<Rc<Driver>> {
    DRIVER.with_borrow(|s| {
        s.as_ref()
            .filter(|d| Rc::as_ptr(d).cast_mut().cast::<c_void>() == h && d.epoch.get() != 0)
            .cloned()
    })
}
pub(super) unsafe extern "C" fn open(
    req: *const abi::OpenRequest,
    out: *mut abi::OpenResult,
    err: *mut abi::Error,
) -> abi::Status {
    boundary(err, || {
        let req = unsafe { req.as_ref() }.ok_or((
            abi::INVALID_ARGUMENT,
            "KAW_OPEN",
            "Missing request".into(),
        ))?;
        if !req.header.accepts::<abi::OpenRequest>() || req.session_epoch == 0 || out.is_null() {
            return Err((abi::INVALID_ARGUMENT, "KAW_OPEN", "Invalid request".into()));
        }
        let d = DRIVER.with_borrow(Clone::clone).ok_or((
            abi::UNSUPPORTED,
            "KAW_WORKER",
            "Prepare browser files and canvas first".into(),
        ))?;
        if d.epoch.get() != 0 {
            return Err((
                abi::INVALID_ARGUMENT,
                "KAW_WORKER",
                "Already attached".into(),
            ));
        }
        d.epoch.set(req.session_epoch);
        unsafe {
            out.write(abi::OpenResult {
                session: Rc::as_ptr(&d).cast_mut().cast(),
                context_epoch: 1,
                output_epoch: 1,
                surface: d.surface(),
            })
        };
        Ok(())
    })
}
pub(super) unsafe extern "C" fn input(
    h: abi::Session,
    events: *const abi::InputEvent,
    n: usize,
    _: *mut abi::Error,
) -> abi::Status {
    let Some(d) = driver(h) else {
        return abi::INVALID_ARGUMENT;
    };
    let Ok(events) = (unsafe { abi::borrowed_array(events, n, 256) }) else {
        return abi::INVALID_ARGUMENT;
    };
    for e in events {
        let Ok(name) = (unsafe { e.physical_key.text(64) }) else {
            return abi::INVALID_ARGUMENT;
        };
        let code = if e.kind == abi::INPUT_KEY {
            JsValue::from_str(name)
        } else {
            e.button.into()
        };
        if d.input
            .call5(
                &JsValue::NULL,
                &e.kind.into(),
                &e.x.into(),
                &e.y.into(),
                &code,
                &e.pressed.into(),
            )
            .is_err()
        {
            return abi::CORE_ERROR;
        }
    }
    abi::OK
}
pub(super) unsafe extern "C" fn state(
    h: abi::Session,
    out: *mut abi::SessionState,
    _: *mut abi::Error,
) -> abi::Status {
    let Some(d) = driver(h) else {
        return abi::INVALID_ARGUMENT;
    };
    if out.is_null() {
        return abi::INVALID_ARGUMENT;
    }
    unsafe {
        out.write(abi::SessionState {
            state: d.state.get(),
            flags: 0,
            context_epoch: 1,
            output_epoch: 1,
            error: Default::default(),
        })
    };
    abi::OK
}
pub(super) unsafe extern "C" fn cancel(h: abi::Session) {
    if let Some(d) = driver(h) {
        d.state.set(abi::SESSION_FINISHED);
        let _ = d.stop.call0(&JsValue::NULL);
    }
}
pub(super) unsafe extern "C" fn close(h: abi::Session, _: *mut abi::Error) -> abi::Status {
    if driver(h).is_none() {
        return abi::INVALID_ARGUMENT;
    }
    unsafe { cancel(h) };
    end_worker();
    abi::OK
}
unsafe extern "C" fn release(p: *mut c_void) {
    unsafe { drop(Box::from_raw(p.cast::<Vec<u8>>())) }
}
unsafe extern "C" fn frame(
    h: abi::Session,
    old: abi::FrameIdentity,
    out: *mut abi::FrameSurface,
    _: *mut abi::Error,
) -> abi::Status {
    let Some(d) = driver(h) else {
        return abi::INVALID_ARGUMENT;
    };
    if out.is_null() {
        return abi::INVALID_ARGUMENT;
    }
    let identity = abi::FrameIdentity {
        session_epoch: d.epoch.get(),
        output_epoch: 1,
        generation: d.generation.get(),
    };
    let info = d.surface();
    let mut cpu = abi::CpuLease {
        pixels: abi::Bytes::EMPTY,
        owner: ptr::null_mut(),
        release: None,
    };
    let state = if identity.generation == 0 {
        abi::FRAME_PENDING
    } else if old == identity {
        abi::FRAME_UNCHANGED
    } else {
        let Ok(bytes) = d.snap.call0(&JsValue::NULL) else {
            return abi::CORE_ERROR;
        };
        let buf = Box::new(Uint8Array::new(&bytes).to_vec());
        if buf.len() as u64 != info.stride * u64::from(info.raster.height) {
            return abi::CORE_ERROR;
        }
        cpu = abi::CpuLease {
            pixels: abi::Bytes::new(&buf),
            owner: Box::into_raw(buf).cast(),
            release: Some(release),
        };
        abi::FRAME_READY
    };
    unsafe {
        out.write(abi::FrameSurface {
            state,
            reserved: 0,
            identity,
            timestamp_ns: 0,
            info,
            cpu,
        })
    };
    abi::OK
}
static FRAME: abi::CpuFrameV1 = abi::CpuFrameV1 {
    header: abi::CpuFrameV1::HEADER,
    frame: Some(frame),
};
pub(super) unsafe extern "C" fn extension(
    name: abi::Bytes,
    version: u32,
    out: *mut *const c_void,
) -> abi::Status {
    if out.is_null() {
        return abi::INVALID_ARGUMENT;
    }
    unsafe { out.write(ptr::null()) };
    if version == 1
        && unsafe { name.text(64) }.is_ok_and(|s| s.as_bytes() == abi::CPU_FRAME_EXTENSION)
    {
        unsafe { out.write(ptr::from_ref(&FRAME).cast()) };
        abi::OK
    } else {
        abi::UNSUPPORTED
    }
}
