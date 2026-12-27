use super::*;
use anyhow::{Result, ensure};
use m2_host::{FrameInput, FsArchiveProvider, Host, HostConfig, key};
use m2_render::{DEFAULT_VRAM_BUDGET_BYTES, Renderer};
#[cfg(target_os = "android")]
use sgre_android::{
    audio::AudioBridge,
    save_store::FileSaveStore,
    video::{VideoManager, VideoSourceBackend},
};
#[cfg(target_os = "android")]
#[allow(dead_code)]
#[path = "../../sgre-app/src/config.rs"]
mod config;
#[cfg(not(target_os = "android"))]
use sgre_app::{audio::AudioBridge, config, save_store::FileSaveStore, video::VideoManager};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

pub struct Frame {
    pub pixels: Arc<Vec<u8>>,
    pub generation: u64,
    pub timestamp_ns: u64,
}
#[derive(Default)]
pub struct CanvasShared {
    pub output: Mutex<Option<Frame>>,
}
impl CanvasShared {
    pub fn new() -> Self {
        Self::default()
    }
}
#[derive(Default)]
pub struct InputState {
    queue: Mutex<VecDeque<InputEvent>>,
    paused: AtomicBool,
}
pub enum InputEvent {
    Function(u32, bool),
    Key(u32, bool),
    Move(f32, f32),
    Button(u32, bool, f32, f32),
    Wheel(f32),
    Reset,
}
pub fn translate(e: &abi::InputEvent) -> Option<InputEvent> {
    let (x, y) = (e.x as f32, e.y as f32);
    Some(match e.kind {
        abi::INPUT_KEY if e.repeat == 0 => {
            let name = unsafe { e.physical_key.text(64) }.ok()?;
            let fun = match name {
                "F2" => 2,
                "F3" => 4,
                "F4" => 8,
                "F8" => 128,
                "Digit1" | "F9" => 256,
                _ => 0,
            };
            if fun != 0 {
                return Some(InputEvent::Function(fun, e.pressed != 0));
            }
            let mask = match name {
                "Enter" | "KeyZ" | "Space" => key::A,
                "Escape" | "KeyX" | "Backspace" => key::B,
                "ArrowUp" | "KeyW" => key::UP,
                "ArrowDown" | "KeyS" => key::DOWN,
                "ArrowLeft" | "KeyA" => key::LEFT,
                "ArrowRight" | "KeyD" => key::RIGHT,
                "Tab" | "ControlRight" => key::R,
                "KeyB" | "PageUp" => key::L,
                "KeyM" | "KeyI" => key::START,
                "KeyC" => key::Y,
                _ => return None,
            };
            InputEvent::Key(mask, e.pressed != 0)
        }
        abi::INPUT_POINTER_MOVE => InputEvent::Move(x, y),
        abi::INPUT_POINTER_CANCEL => InputEvent::Reset,
        abi::INPUT_POINTER_BUTTON if (1..=3).contains(&e.button) => {
            InputEvent::Button(1 << (e.button - 1), e.pressed != 0, x, y)
        }
        abi::INPUT_WHEEL => InputEvent::Wheel(y),
        _ => return None,
    })
}
impl InputState {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn pause(&self, p: bool) {
        self.paused.store(p, Ordering::Release);
        if p {
            let mut q = self.queue.lock().unwrap();
            q.clear();
            q.push_back(InputEvent::Reset);
        }
    }
    pub fn push(&self, event: InputEvent) {
        let mut q = self.queue.lock().unwrap();
        if q.len() >= 512 {
            q.clear();
            q.push_back(InputEvent::Reset);
        }
        if matches!(event, InputEvent::Move(..)) && matches!(q.back(), Some(InputEvent::Move(..))) {
            q.pop_back();
        }
        q.push_back(event);
    }
    fn next(&self, f: &mut FrameInput) {
        f.mouse_wheel = 0.;
        let mut q = self.queue.lock().unwrap();
        match q.pop_front() {
            Some(InputEvent::Reset) => *f = FrameInput::default(),
            Some(InputEvent::Function(k, p)) => {
                if p {
                    f.function_keys |= k
                } else {
                    f.function_keys &= !k
                }
            }
            Some(InputEvent::Key(k, p)) => {
                if p {
                    f.keys |= k
                } else {
                    f.keys &= !k
                }
            }
            Some(InputEvent::Move(x, y)) => {
                f.mouse_x = x;
                f.mouse_y = y;
            }
            Some(InputEvent::Button(k, p, x, y)) => {
                if p && (f.mouse_x != x || f.mouse_y != y) {
                    q.push_front(InputEvent::Button(k, p, x, y));
                } else if p {
                    f.mouse_buttons |= k
                } else {
                    f.mouse_buttons &= !k
                }
                f.mouse_x = x;
                f.mouse_y = y;
            }
            Some(InputEvent::Wheel(w)) => f.mouse_wheel = w,
            None => (),
        }
    }
}
pub fn run(
    dir: PathBuf,
    options: OpenOptions,
    cancel: &AtomicBool,
    input: &InputState,
    canvas: &CanvasShared,
    sink: &HostAudioSink,
    instance: &wgpu::Instance,
) -> Result<()> {
    let root = dir.canonicalize()?;
    let saves = options.saves.unwrap_or_else(|| {
        #[cfg(target_os = "android")]
        if let Some(base) = std::env::var_os("SHINKI_EMU_DATA_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
        {
            return base.join("saves/kaleido/sgre");
        }
        config::resolve_save_dir(None)
            .with_file_name("shinki-kaleido")
            .join("sgre")
    });
    ensure!(
        saves.is_absolute() && !saves.starts_with(&dir),
        "A separate absolute save directory is required"
    );
    std::fs::create_dir_all(&saves)?;
    ensure!(
        !saves.canonicalize()?.starts_with(&root),
        "Saves must be outside the game directory"
    );
    let data = root.join("wind3d11data");
    let seed = config::resolve_seed(&root)?;
    let budget = if cfg!(target_os = "android") {
        192 * 1024 * 1024
    } else {
        DEFAULT_VRAM_BUDGET_BYTES
    };
    let mut shared = options.shared;
    let mut r = if shared.is_some() {
        let dx = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            ..Default::default()
        });
        pollster::block_on(Renderer::headless_on(&dx, budget)).or_else(|_| {
            shared = None;
            pollster::block_on(Renderer::headless_on(instance, budget))
        })?
    } else {
        pollster::block_on(Renderer::headless_on(instance, budget))?
    };
    #[cfg(target_os = "android")]
    let mut v = VideoManager::new(VideoSourceBackend::Local {
        data_root: data.clone(),
        seed: seed.clone(),
    });
    #[cfg(not(target_os = "android"))]
    let mut v = VideoManager::new(&data, &seed);
    #[cfg(not(target_os = "android"))]
    ensure!(v.is_available(), "ffmpeg is required for video playback");
    let (mut ab, mut mixer) = AudioBridge::for_host();
    let mut cfg = HostConfig::new(seed);
    cfg.steam_os = true;
    cfg.language = options.language;
    cfg.external_movie_clock = true;
    #[cfg(target_os = "android")]
    {
        cfg.vfs_cache_limit_bytes = 32 * 1024 * 1024;
    }
    let mut h = Host::new(
        cfg,
        Box::new(FsArchiveProvider::new(&data)),
        Box::new(FileSaveStore::new(&saves)),
    );
    h.boot()?;
    let mut f = FrameInput::default();
    let size = wgpu::Extent3d {
        width: 1920,
        height: 1080,
        depth_or_array_layers: 1,
    };
    // Host-owned sessions never allocate a private presentation texture.
    let mut local: Option<(wgpu::Texture, wgpu::TextureView)> = None;
    // Keep the native allocation alive through the host's return fence,
    // including cancellation and unwind. No CPU wait in the frame loop.
    struct Drain(wgpu::Queue, wgpu::Device);
    impl Drop for Drain {
        fn drop(&mut self) {
            let done = self.0.submit(std::iter::empty());
            self.1.poll(wgpu::Maintain::WaitForSubmissionIndex(done));
        }
    }
    let _drain = shared
        .as_ref()
        .map(|_| Drain(r.queue().clone(), r.device().clone()));
    let device = r.device().clone();
    let result = std::thread::scope(|scope| -> Result<()> {
        use std::sync::mpsc::{TrySendError, sync_channel};
        // Bound GPU work to two in-flight frames. FIFO publication preserves identity.
        let (recycle, free) = sync_channel(2);
        // Shared sessions need no MAP_READ storage. Allocate only on fallback.
        let mut initialize = Some(recycle.clone());
        let (submit, pending) = sync_channel::<(wgpu::Buffer, u64, u64)>(2);
        let read_device = device.clone();
        let reader = scope.spawn(move || -> Result<()> {
            let mut pixels = Vec::new();
            for (buffer, generation, timestamp_ns) in pending {
                let slice = buffer.slice(..);
                let (tx, rx) = sync_channel(1);
                slice.map_async(wgpu::MapMode::Read, move |status| {
                    let _ = tx.send(status);
                });
                read_device.poll(wgpu::Maintain::Wait);
                rx.recv()??;
                pixels.clear();
                pixels.extend_from_slice(&slice.get_mapped_range());
                buffer.unmap();
                let previous = canvas.output.lock().unwrap().replace(Frame {
                    pixels: Arc::new(pixels),
                    generation,
                    timestamp_ns,
                });
                pixels = previous
                    .and_then(|p| Arc::try_unwrap(p.pixels).ok())
                    .unwrap_or_default();
                if recycle.send(buffer).is_err() {
                    break;
                }
            }
            Ok(())
        });
        // One block may queue behind the writer. Recycle PCM without dropping samples.
        let (send_audio, blocks) = sync_channel::<Vec<f32>>(1);
        let (give_back, pool) = sync_channel(3);
        for _ in 0..3 {
            give_back.send(vec![0.; 1600]).unwrap();
        }
        let writer = scope.spawn(move || -> Result<()> {
            for pcm in blocks {
                let Some(buffer) = sink.write(pcm).map_err(|e| anyhow::anyhow!("{e:?}"))? else {
                    break;
                };
                if give_back.send(buffer).is_err() {
                    break;
                }
            }
            Ok(())
        });
        let start = Instant::now();
        let tick = Duration::from_secs_f64(1. / 60.);
        let mut last = start;
        let mut accumulated = tick;
        let mut generation = 0;
        let trace = std::env::var_os("SHINKI_SGRE_TIMINGS").is_some();
        let mut report = start;
        let mut elapsed = [Duration::ZERO; 4];
        let mut draws = 0u64;
        let mut steps = 0u64;
        let playback = (|| -> Result<()> {
            'frames: while !cancel.load(Ordering::Acquire) && !h.exit_requested() {
                if input.paused.load(Ordering::Acquire) {
                    #[cfg(target_os = "android")]
                    v.set_paused(true);
                    while input.paused.load(Ordering::Acquire) && !cancel.load(Ordering::Acquire) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    #[cfg(target_os = "android")]
                    v.set_paused(false);
                    last = Instant::now();
                    accumulated = tick;
                    continue;
                }
                let now = Instant::now();
                // Bound total debt as well as catch-up work. A stalled output
                // must not put every future draw into catch-up mode.
                accumulated =
                    (accumulated + now.duration_since(last)).min(Duration::from_millis(100));
                last = now;
                if accumulated < tick {
                    std::thread::sleep(tick - accumulated);
                    continue;
                }
                // As in sgre-app, catch up simulation before drawing, never skip
                // the draw merely because the current step missed its deadline.
                for _ in 0..4 {
                    if accumulated < tick || h.exit_requested() || cancel.load(Ordering::Acquire) {
                        break;
                    }
                    let step_start = Instant::now();
                    input.next(&mut f);
                    h.step(f)?;
                    ab.sync_with_host(&mut h);
                    v.update(&mut h, &mut r, Some(&mut ab), 1000. / 60.);
                    elapsed[0] += step_start.elapsed();
                    let audio_start = Instant::now();
                    let Ok(mut pcm) = pool.recv() else {
                        break 'frames;
                    };
                    mixer.render_interleaved_f32(&mut pcm);
                    let paced = match send_audio.try_send(pcm) {
                        Ok(()) => false,
                        Err(TrySendError::Disconnected(_)) => break 'frames,
                        Err(TrySendError::Full(block)) => {
                            if send_audio.send(block).is_err() {
                                break 'frames;
                            }
                            true
                        }
                    };
                    elapsed[1] += audio_start.elapsed();
                    steps += 1;
                    accumulated -= tick;
                    // A full queue means the host audio clock is already pacing
                    // us. Don't wait for a second audio period before drawing.
                    if paced {
                        accumulated = accumulated.min(tick);
                        break;
                    }
                }
                if h.exit_requested() || cancel.load(Ordering::Acquire) {
                    break;
                }
                r.capture_screens(&mut h.scene().borrow_mut(), &mut h.vfs().borrow_mut())?;
                let draw_start = Instant::now();
                generation += 1;
                let timestamp = start.elapsed().as_nanos() as u64;
                let draw = |r: &mut Renderer, view: &wgpu::TextureView| {
                    r.render_scene(
                        &h.scene().borrow(),
                        &mut h.vfs().borrow_mut(),
                        view,
                        size.width,
                        size.height,
                    );
                };
                let hosted = shared.as_mut().is_some_and(|output| {
                    output.draw_host(&device, size, generation, timestamp, |view| {
                        draw(&mut r, view)
                    })
                });
                if !hosted {
                    let (target, view) = local.get_or_insert_with(|| {
                        let texture = device.create_texture(&wgpu::TextureDescriptor {
                            label: Some("SGRE private presentation"),
                            size,
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format: wgpu::TextureFormat::Rgba8Unorm,
                            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                                | wgpu::TextureUsages::COPY_SRC,
                            view_formats: &[],
                        });
                        let view = texture.create_view(&Default::default());
                        (texture, view)
                    });
                    draw(&mut r, view);
                    let sent = shared.as_ref().is_some_and(|output| {
                        output.present_core(&device, target, generation, timestamp)
                    });
                    if !sent {
                        shared = None;
                        if let Some(recycle) = initialize.take() {
                            for _ in 0..2 {
                                recycle
                                    .send(r.device().create_buffer(&wgpu::BufferDescriptor {
                                        label: Some("SGRE readback"),
                                        size: 1920 * 1080 * 4,
                                        usage: wgpu::BufferUsages::COPY_DST
                                            | wgpu::BufferUsages::MAP_READ,
                                        mapped_at_creation: false,
                                    }))
                                    .unwrap();
                            }
                        }
                        let waiting = Instant::now();
                        let Ok(buffer) = free.recv() else { break };
                        elapsed[2] += waiting.elapsed();
                        let mut encoder = r.device().create_command_encoder(&Default::default());
                        encoder.copy_texture_to_buffer(
                            target.as_image_copy(),
                            wgpu::TexelCopyBufferInfo {
                                buffer: &buffer,
                                layout: wgpu::TexelCopyBufferLayout {
                                    offset: 0,
                                    bytes_per_row: Some(1920 * 4),
                                    rows_per_image: Some(1080),
                                },
                            },
                            size,
                        );
                        r.queue().submit([encoder.finish()]);
                        if submit
                            .send((buffer, generation, start.elapsed().as_nanos() as u64))
                            .is_err()
                        {
                            break;
                        }
                    }
                }
                elapsed[3] += draw_start.elapsed();
                draws += 1;
                if trace && report.elapsed() >= Duration::from_secs(5) {
                    eprintln!(
                        "SGRE {:.2} submitted fps, {} draws, {} steps, cumulative step/audio/readback wait/submit {:?}",
                        draws as f64 / report.elapsed().as_secs_f64(),
                        draws,
                        steps,
                        elapsed
                    );
                    draws = 0;
                    steps = 0;
                    elapsed = [Duration::ZERO; 4];
                    report = Instant::now();
                }
            }
            Ok(())
        })();
        drop(submit);
        drop(send_audio);
        reader
            .join()
            .map_err(|_| anyhow::anyhow!("readback thread panicked"))??;
        writer
            .join()
            .map_err(|_| anyhow::anyhow!("audio thread panicked"))??;
        playback
    });
    v.stop_all(&mut r, Some(&ab));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_arrives_before_press_and_release() {
        let queue = InputState::new();
        let mut frame = FrameInput::default();
        queue.push(InputEvent::Button(1, true, 330., 800.));
        queue.push(InputEvent::Button(1, false, 330., 800.));
        queue.next(&mut frame);
        assert_eq!(
            (frame.mouse_x, frame.mouse_y, frame.mouse_buttons),
            (330., 800., 0)
        );
        queue.next(&mut frame);
        assert_eq!(frame.mouse_buttons, 1);
        queue.next(&mut frame);
        assert_eq!(frame.mouse_buttons, 0);
    }

    #[test]
    fn pause_clears_pending_and_held_keys() {
        let queue = InputState::new();
        let mut frame = FrameInput::default();
        queue.push(InputEvent::Function(256, true));
        queue.next(&mut frame);
        assert_eq!(frame.function_keys, 256);
        queue.push(InputEvent::Key(key::A, true));
        queue.pause(true);
        queue.pause(false);
        queue.next(&mut frame);
        queue.next(&mut frame);
        assert_eq!((frame.keys, frame.function_keys), (0, 0));
    }
}
