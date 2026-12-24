//! KAW ABI v4 adapter. Boundary and surface lease plumbing adapted from
//! shinki-emu-flyingshine 8654a92 (GPL-3.0-only).
#![deny(unsafe_op_in_unsafe_fn)]
use shinki_emu_abi as abi;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
};

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
use native::*;
#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
use browser::*;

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
