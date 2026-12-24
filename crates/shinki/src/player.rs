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
    let mut r = pollster::block_on(Renderer::headless_on(instance, budget))?;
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
    let mut pcm = vec![0.; 1600];
    let start = Instant::now();
    let mut next = start;
    let mut pixels = Vec::new();
    let result = (|| -> Result<()> {
        let step = Duration::from_secs_f64(1. / 60.);
        let mut generation = 0;
        let mut catch_up = 0;
        loop {
            if cancel.load(Ordering::Acquire) || h.exit_requested() {
                break;
            }
            if input.paused.load(Ordering::Acquire) {
                #[cfg(target_os = "android")]
                v.set_paused(true);
                while input.paused.load(Ordering::Acquire) && !cancel.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(10));
                }
                #[cfg(target_os = "android")]
                v.set_paused(false);
                next = Instant::now();
                continue;
            }
            input.next(&mut f);
            h.step(f)?;
            ab.sync_with_host(&mut h);
            v.update(&mut h, &mut r, Some(&mut ab), 1000. / 60.);
            mixer.render_interleaved_f32(&mut pcm);
            let Some(buffer) = sink.write(pcm).map_err(|e| anyhow::anyhow!("{e:?}"))? else {
                break;
            };
            pcm = buffer;
            r.capture_screens(&mut h.scene().borrow_mut(), &mut h.vfs().borrow_mut())?;
            next += step;
            // Keep the simulation, movie time and 800-frame PCM blocks in lockstep
            // when software rendering takes longer than one presentation period.
            if generation > 0 && next < Instant::now() && catch_up < 5 {
                catch_up += 1;
                continue;
            }
            catch_up = 0;
            generation += 1;
            r.render_scene_to_rgba8(
                &h.scene().borrow(),
                &mut h.vfs().borrow_mut(),
                1920,
                1080,
                &mut pixels,
            )?;
            let frame = Frame {
                pixels: Arc::new(std::mem::take(&mut pixels)),
                generation,
                timestamp_ns: start.elapsed().as_nanos() as u64,
            };

            let previous = canvas.output.lock().unwrap().replace(frame);
            pixels = previous
                .and_then(|p| Arc::try_unwrap(p.pixels).ok())
                .unwrap_or_default();

            if next.elapsed() > Duration::from_millis(100) {
                next = Instant::now();
            }
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
        }
        Ok(())
    })();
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
