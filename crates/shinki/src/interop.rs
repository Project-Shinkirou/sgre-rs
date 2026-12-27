//! Ordered fallback: host target, private GPU target, CPU frame.
//! Only older hosts use the shared_texture compatibility service.
use super::*;

pub(super) struct SharedOutput {
    service: Option<abi::GpuInteropV1>,
    legacy: Option<abi::SharedTextureV1>,
    epoch: u64,
    host: bool,
}
// SAFETY: the callbacks are copied during open and used by one render worker.
// The owner joins that worker before releasing the host context.
unsafe impl Send for SharedOutput {}

impl SharedOutput {
    pub(super) unsafe fn negotiate(request: &abi::OpenRequest) -> Option<Self> {
        if !cfg!(windows) {
            return None;
        }
        let service = unsafe { request.gpu_interop() }
            .ok()
            .flatten()
            .map(|mut s| {
                // Negotiate exact combinations before any device or target allocation.
                for mode in [abi::GPU_HOST_OWNED, abi::GPU_CORE_OWNED] {
                    if !unsafe { s.supports(abi::GpuInteropFormatV1::opaque_rgba8(mode)) } {
                        s.modes &= !mode;
                    }
                }
                s
            })
            .filter(|s| {
                s.backend == abi::GPU_INTEROP_D3D12
                    && s.max_dimension >= 1920
                    && s.modes & (abi::GPU_HOST_OWNED | abi::GPU_CORE_OWNED) != 0
                    && unsafe { request.gpu_interop_d3d12() }
                        .ok()
                        .flatten()
                        .is_some()
            });
        let legacy = unsafe { request.shared_texture() }
            .ok()
            .flatten()
            .filter(|s| s.backend == abi::SHARED_TEXTURE_D3D12);
        if service.is_none() && legacy.is_none() {
            return None;
        }
        Some(Self {
            service,
            legacy,
            epoch: request.session_epoch,
            host: service.is_some_and(|s| s.modes & abi::GPU_HOST_OWNED != 0),
        })
    }
    pub(super) fn draw_host(
        &mut self,
        device: &wgpu::Device,
        size: wgpu::Extent3d,
        sequence: u64,
        timestamp: u64,
        draw: impl FnOnce(&wgpu::TextureView),
    ) -> bool {
        #[cfg(windows)]
        if self.host {
            if let Some(service) = self.service {
                if dx::render(service, self.epoch, device, size, sequence, timestamp, draw) {
                    return true;
                }
                self.host = false;
            }
        }
        #[cfg(not(windows))]
        let _ = (device, size, sequence, timestamp, draw);
        false
    }
    pub(super) fn present_core(
        &self,
        device: &wgpu::Device,
        texture: &wgpu::Texture,
        sequence: u64,
        timestamp: u64,
    ) -> bool {
        #[cfg(windows)]
        if dx::present(self, device, texture, sequence, timestamp) {
            return true;
        }
        #[cfg(not(windows))]
        let _ = (device, texture, sequence, timestamp);
        // Stop push output before making CPU_FRAME visible to the owner.
        unsafe {
            if let Some(s) = self.service {
                (s.release.unwrap())(s.context, self.epoch, 0);
            } else if let Some(s) = self.legacy {
                (s.present.unwrap())(s.context, self.epoch, ptr::null());
            }
        }
        false
    }
}

#[cfg(windows)]
mod dx {
    use super::*;
    use windows_core::Interface;
    type Api = wgpu::hal::api::Dx12;

    fn binding(device: &wgpu::Device) -> Option<abi::GpuInteropD3D12FrameV1> {
        let queue = unsafe { device.as_hal::<Api, _, _>(|d| d.map(|d| d.raw_queue().as_raw())) }?;
        Some(abi::GpuInteropD3D12FrameV1 {
            header: abi::Header::of::<abi::GpuInteropD3D12FrameV1>(),
            queue,
            resource: ptr::null_mut(),
        })
    }
    fn frame(
        native: &mut abi::GpuInteropD3D12FrameV1,
        size: wgpu::Extent3d,
        sequence: u64,
        timestamp_ns: u64,
        ownership: u32,
    ) -> abi::GpuInteropFrameV1 {
        let format = abi::GpuInteropFormatV1::opaque_rgba8(ownership);
        let raster = abi::Extent {
            width: size.width,
            height: size.height,
        };
        abi::GpuInteropFrameV1 {
            header: abi::Header::of::<abi::GpuInteropFrameV1>(),
            backend: abi::GPU_INTEROP_D3D12,
            ownership,
            logical: raster,
            raster,
            pixel_format: format.pixel_format,
            color: format.color,
            alpha: format.alpha,
            rows: format.rows,
            usage: format.usage,
            sequence,
            timestamp_ns,
            ticket: 0,
            native: ptr::from_mut(native).cast(),
        }
    }
    struct Ticket(abi::GpuInteropV1, u64, u64);
    impl Drop for Ticket {
        fn drop(&mut self) {
            if self.2 != 0 {
                unsafe {
                    (self.0.release.unwrap())(self.0.context, self.1, self.2);
                }
            }
        }
    }
    pub(super) fn render(
        s: abi::GpuInteropV1,
        epoch: u64,
        device: &wgpu::Device,
        size: wgpu::Extent3d,
        sequence: u64,
        timestamp: u64,
        draw: impl FnOnce(&wgpu::TextureView),
    ) -> bool {
        let Some(mut native) = binding(device) else {
            return false;
        };
        let mut f = frame(&mut native, size, sequence, timestamp, abi::GPU_HOST_OWNED);
        if unsafe { (s.acquire.unwrap())(s.context, epoch, &mut f) } != abi::OK {
            return false;
        }
        let mut ticket = Ticket(s, epoch, f.ticket);
        if native.resource.is_null() {
            return false;
        }
        // Acquire transfers exactly one COM reference in COMMON. A fresh
        // wgpu 24 import starts in COMMON and ends this render in COLOR_TARGET.
        let texture = unsafe {
            let resource = Interface::from_raw(native.resource);
            if f.ticket == 0 {
                return false;
            }
            let format = wgpu::TextureFormat::Rgba8Unorm;
            let dimension = wgpu::TextureDimension::D2;
            let raw =
                wgpu::hal::dx12::Device::texture_from_raw(resource, format, dimension, size, 1, 1);
            device.create_texture_from_hal::<Api>(
                raw,
                &wgpu::TextureDescriptor {
                    label: Some("Manager render target"),
                    size,
                    format,
                    dimension,
                    mip_level_count: 1,
                    sample_count: 1,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                },
            )
        };
        draw(&texture.create_view(&Default::default()));
        let ok = unsafe { (s.present.unwrap())(s.context, epoch, &f) } == abi::OK;
        if ok {
            ticket.2 = 0;
        }
        ok
    }
    pub(super) fn present(
        out: &SharedOutput,
        device: &wgpu::Device,
        texture: &wgpu::Texture,
        sequence: u64,
        timestamp: u64,
    ) -> bool {
        let Some(mut native) = binding(device) else {
            return false;
        };
        let Some(resource) =
            (unsafe { texture.as_hal::<Api, _, _>(|t| t.map(|t| t.raw_resource().as_raw())) })
        else {
            return false;
        };
        native.resource = resource;
        let f = frame(
            &mut native,
            texture.size(),
            sequence,
            timestamp,
            abi::GPU_CORE_OWNED,
        );
        if let Some(s) = out.service {
            return s.modes & abi::GPU_CORE_OWNED != 0
                && unsafe { (s.present.unwrap())(s.context, out.epoch, &f) } == abi::OK;
        }
        let Some(s) = out.legacy else { return false };
        let legacy = abi::SharedTextureFrameV1 {
            header: abi::Header::of::<abi::SharedTextureFrameV1>(),
            backend: abi::SHARED_TEXTURE_D3D12,
            logical: f.logical,
            raster: f.raster,
            sequence,
            resource,
            queue: native.queue,
        };
        unsafe { (s.present.unwrap())(s.context, out.epoch, &legacy) == abi::OK }
    }
}
