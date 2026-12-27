//! Single-clock, local-only playback for round video messages and the recorder.
//! The WinRT frame server supplies the image matching the audio position. Only
//! a bounded BGRA copy crosses into Win32. Seeking replaces any older request.
use crate::{
    clip_frame::{Frame, Sample},
    paste::Temporary,
    tgs::codec,
};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{Interface, HSTRING},
    Foundation::{TimeSpan, TypedEventHandler},
    Graphics::DirectX::Direct3D11::IDirect3DSurface,
    Media::{
        Core::MediaSource,
        Playback::{MediaPlaybackState, MediaPlayer},
    },
    Storage::StorageFile,
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
            Direct3D11::*,
            Dxgi::{Common::*, IDXGISurface},
        },
        System::WinRT::{
            Direct3D11::CreateDirect3D11SurfaceFromDXGISurface, RoInitialize, RoUninitialize,
            RO_INIT_MULTITHREADED,
        },
    },
};

#[derive(Default)]
struct State {
    desired: Option<bool>,
    rate: Option<f64>,
    seek: Option<f64>,
    playing: bool,
    settled: bool,
    started: bool,
    at: f64,
    duration: f64,
    frame: Option<Sample>,
    error: Option<String>,
}
#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    closed: AtomicBool,
    ended: AtomicBool,
    failed: AtomicBool,
    image: AtomicBool,
}
impl Shared {
    fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        f(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

pub(crate) struct Clip {
    shared: Arc<Shared>,
    worker: thread::Thread,
    pub frame: Option<Frame>,
    pub started: bool,
    pub playing: bool,
    pub settled: bool,
    pub position: f64,
    pub duration: f64,
    pub error: Option<String>,
}
impl Drop for Clip {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::Release);
        self.worker.unpark();
    }
}

impl Clip {
    /// An owner is supplied only for a freshly recorded, private preview.
    /// A received or protected video is never converted or re-encoded here.
    pub fn open(path: String, video: bool, owner: Option<Arc<Temporary>>) -> Result<Self, String> {
        let shared = Arc::new(Shared::default());
        shared.with(|s| s.playing = true);
        let work = shared.clone();
        let handle = thread::Builder::new()
            .name("hadal-media-clock".into())
            .spawn(move || {
                let result = run(&work, &path, video, owner.as_ref());
                if let Err(e) = result {
                    work.with(|s| {
                        s.error = Some(e);
                        s.playing = false;
                    });
                }
            })
            .map_err(|_| "Не удалось запустить проигрыватель.")?;
        Ok(Self {
            shared,
            worker: handle.thread().clone(),
            frame: None,
            started: false,
            playing: true,
            settled: false,
            position: 0.0,
            duration: 0.0,
            error: None,
        })
    }
    pub fn poll(&mut self) {
        self.shared.with(|s| {
            self.playing = s.desired.unwrap_or(s.playing);
            self.started = s.started;
            self.settled = s.settled && s.seek.is_none() && s.desired.is_none();
            self.duration = s.duration;
            self.position = s.seek.map_or(s.at, |v| s.duration * v);
            if let Some(frame) = s.frame.take() {
                self.frame = Some(Frame::new(frame))
            }
            if let Some(e) = s.error.take() {
                self.error = Some(e)
            }
        });
    }
    pub fn toggle(&mut self) {
        let play = !self.playing;
        self.shared.with(|s| {
            s.desired = Some(play);
            s.playing = play;
            s.settled = false;
            if play && s.duration > 0.0 && s.at >= s.duration - 0.01 && s.seek.is_none() {
                s.seek = Some(0.0)
            }
        });
        self.settled = false;
        self.playing = play;
        self.worker.unpark();
    }
    pub fn rate(&mut self, rate: f64) {
        self.shared.with(|s| s.rate = Some(rate.clamp(0.5, 2.0)));
        self.worker.unpark();
    }
    pub fn seek(&mut self, ratio: f64) {
        if !ratio.is_finite() {
            return;
        }
        let ratio = ratio.clamp(0.0, 1.0);
        self.shared.with(|s| {
            s.seek = Some(ratio);
            s.at = ratio * s.duration;
            s.settled = false;
        });
        self.settled = false;
        self.position = ratio * self.duration;
        self.worker.unpark();
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}
struct Player(MediaPlayer);
impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.0.Pause();
        let _ = self.0.Close();
    }
}
const DEVICE: &str = "Не удалось открыть встроенный проигрыватель Windows.";
const SOURCE: &str = "Медиафайл недоступен. Загрузи его повторно.";
const VIDEO: &str = "Нет видеокадра. Открой видео на весь экран.";
const FAILED: &str = "Не удалось воспроизвести запись.";

fn run(
    shared: &Arc<Shared>,
    path: &str,
    video: bool,
    owner: Option<&Arc<Temporary>>,
) -> Result<(), String> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(|_| DEVICE)?;
    let _apartment = Apartment;
    let cancelled = || shared.closed.load(Ordering::Acquire);
    if cancelled() {
        return Ok(());
    }
    // Play the encoded note the recipient will hear. PCM is transient, made
    // by the already pinned local codec, even on Windows without Opus support.
    let pcm = if !video {
        if !owner.is_some_and(|f| f.0 == Path::new(path)) {
            return Err(SOURCE.into());
        }
        Some(codec::playback_copy(path, false, true, &shared.closed)?)
    } else {
        None
    };
    let path = pcm.as_ref().map_or(Path::new(path), |f| &f.0);
    let lock = codec::lock_local(path, crate::media_input::VIDEO_SOURCE_CAP).ok_or(SOURCE)?;
    let local = lock.path.to_str().ok_or(SOURCE)?;
    if video
        && crate::media_input::probe_mp4(local)
            .is_none_or(|v| !v.h264 || v.width < 1 || v.height < 1)
    {
        return Err(VIDEO.into());
    }
    if cancelled() {
        return Ok(());
    }
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(local))
        .and_then(|op| op.get())
        .map_err(|_| SOURCE)?;
    let source = MediaSource::CreateFromStorageFile(&file).map_err(|_| FAILED)?;
    let handle = Player(MediaPlayer::new().map_err(|_| DEVICE)?);
    let player = &handle.0;
    let clock = player.PlaybackSession().map_err(|_| DEVICE)?;
    player.SetAutoPlay(false).map_err(|_| DEVICE)?;
    player
        .CommandManager()
        .and_then(|m| m.SetIsEnabled(false))
        .map_err(|_| DEVICE)?;
    if cfg!(test) {
        player.SetIsMuted(true).map_err(|_| DEVICE)?;
    }
    let signals = shared.clone();
    player
        .MediaFailed(&TypedEventHandler::new(move |_, _| {
            signals.failed.store(true, Ordering::Release);
            Ok(())
        }))
        .map_err(|_| DEVICE)?;
    let signals = shared.clone();
    player
        .MediaEnded(&TypedEventHandler::new(move |_, _| {
            signals.ended.store(true, Ordering::Release);
            Ok(())
        }))
        .map_err(|_| DEVICE)?;
    if video {
        player
            .SetIsVideoFrameServerEnabled(true)
            .map_err(|_| VIDEO)?;
        let signals = shared.clone();
        player
            .VideoFrameAvailable(&TypedEventHandler::new(move |_, _| {
                signals.image.store(true, Ordering::Release);
                Ok(())
            }))
            .map_err(|_| VIDEO)?;
    }
    player.SetSource(&source).map_err(|_| FAILED)?;
    let mut surface = None;
    let start = Instant::now();
    let mut shown = !video;
    let mut ended = false;
    let mut applied = false;
    let mut played = false;
    let mut pending_seek = None;
    let mut playing = true;
    let mut dirty_until = start;
    loop {
        if cancelled() {
            break;
        }
        if shared.failed.load(Ordering::Acquire) {
            return Err(FAILED.into());
        }
        let mut length = clock.NaturalDuration().map_err(|_| FAILED)?.Duration as f64 / 1e7;
        if !length.is_finite() || length < 0.0 {
            length = 0.0
        }
        if shared.ended.swap(false, Ordering::AcqRel) {
            playing = false;
            ended = true
        }
        let (desired, seek) = shared.with(|s| (s.desired.take(), s.seek.take()));
        if let Some(toggle) = desired {
            if toggle && ended && seek.is_none() {
                pending_seek = Some(0.0)
            }
            playing = toggle;
        }
        if let Some(ratio) = seek {
            pending_seek = Some(ratio)
        }
        if !applied && length > 0.0 {
            if video {
                let (w, h) = (
                    clock.NaturalVideoWidth().unwrap_or(0),
                    clock.NaturalVideoHeight().unwrap_or(0),
                );
                if w > 0 && h > 0 {
                    surface = Some(unsafe { Surface::new(w, h) }.ok_or(VIDEO)?);
                }
            }
            if !video || surface.is_some() {
                applied = true
            }
        }
        if applied {
            let first = !played;
            if let Some(rate) = shared.with(|s| s.rate.take()) {
                clock
                    .SetPlaybackRate(rate)
                    .map_err(|_| "Не удалось изменить скорость видео.")?;
            }
            if length > 0.0 {
                if let Some(v) = pending_seek.take() {
                    let at = (length * v).min((length - 0.001).max(0.0));
                    clock
                        .SetPosition(TimeSpan {
                            Duration: (at * 1e7) as i64,
                        })
                        .map_err(|_| FAILED)?;
                    dirty_until = Instant::now() + Duration::from_millis(600);
                    ended = false;
                }
            }
            if first || desired.is_some() {
                if cancelled() {
                    break;
                }
                if !playing {
                    dirty_until = dirty_until.max(Instant::now() + Duration::from_millis(160));
                }
                if playing {
                    player.Play().map_err(|_| FAILED)?
                } else {
                    player.Pause().map_err(|_| FAILED)?
                }
                played = true;
            }
        }
        let state = clock.PlaybackState().map_err(|_| FAILED)?;
        let pos = clock.Position().map_err(|_| FAILED)?.Duration as f64 / 1e7;
        let pos = if ended {
            length
        } else {
            pos.clamp(0.0, length)
        };
        let frame = if let Some(surface) = &surface {
            if shared.image.swap(false, Ordering::AcqRel) || !shown && pos > 0.0 {
                unsafe { surface.read(player) }
            } else {
                None
            }
        } else {
            None
        };
        shown |= frame.is_some();
        let confirmed = state == MediaPlaybackState::Playing && shown && pos > 0.0;
        if start.elapsed() > Duration::from_secs(8) && (!applied || !shown && playing) {
            return Err(if video { VIDEO } else { FAILED }.into());
        }
        shared.with(|s| {
            // A newer command may have arrived while calling WinRT. Never
            // replace it with an older toggle or scrub position.
            if s.desired.is_none() {
                s.playing = playing && !ended;
            }
            s.settled = applied
                && !s.playing
                && s.desired.is_none()
                && s.seek.is_none()
                && Instant::now() >= dirty_until;
            s.started |= confirmed;
            if s.seek.is_none() {
                s.at = pos;
            }
            s.duration = length;
            if frame.is_some() {
                s.frame = frame
            }
        });
        let delay = if !applied {
            12
        } else if playing || Instant::now() < dirty_until {
            if video {
                18
            } else {
                65
            }
        } else {
            500
        };
        thread::park_timeout(Duration::from_millis(delay));
    }
    drop(handle);
    let _ = source.Close();
    Ok(())
}

/// The GPU target and the mapped staging resource stay fixed for a clip.
/// Readback only happens after a new decoded frame becomes available.
struct Surface {
    image: IDirect3DSurface,
    texture: ID3D11Texture2D,
    stage: ID3D11Texture2D,
    context: ID3D11DeviceContext,
    width: u32,
    height: u32,
}
impl Surface {
    unsafe fn new(width: u32, height: u32) -> Option<Self> {
        if width.max(height) > 8192 || width.min(height) == 0 {
            return None;
        }
        let scale = (640.0 / width.max(height) as f64).min(1.0);
        let width = ((width as f64 * scale).round() as u32).max(2) & !1;
        let height = ((height as f64 * scale).round() as u32).max(2) & !1;
        let mut device = None;
        let mut context = None;
        for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
            if D3D11CreateDevice(
                None::<&windows::Win32::Graphics::Dxgi::IDXGIAdapter>,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .is_ok()
            {
                break;
            }
        }
        let device = device?;
        let mut d = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            ..Default::default()
        };
        let mut texture = None;
        device.CreateTexture2D(&d, None, Some(&mut texture)).ok()?;
        let texture = texture?;
        let image = CreateDirect3D11SurfaceFromDXGISurface(&texture.cast::<IDXGISurface>().ok()?)
            .ok()?
            .cast()
            .ok()?;
        d.Usage = D3D11_USAGE_STAGING;
        d.BindFlags = 0;
        d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut stage = None;
        device.CreateTexture2D(&d, None, Some(&mut stage)).ok()?;
        Some(Self {
            image,
            texture,
            stage: stage?,
            context: context?,
            width,
            height,
        })
    }
    unsafe fn read(&self, p: &MediaPlayer) -> Option<Sample> {
        p.CopyFrameToVideoSurface(&self.image).ok()?;
        self.context.CopyResource(&self.stage, &self.texture);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        self.context
            .Map(&self.stage, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .ok()?;
        let pitch = mapped.RowPitch as usize;
        let row = self.width as usize * 4;
        let mut data = Vec::with_capacity(row * self.height as usize);
        if !mapped.pData.is_null() && (row..=row + 65536).contains(&pitch) {
            for y in 0..self.height as usize {
                let at = mapped.pData.cast::<u8>().add(pitch * y);
                data.extend_from_slice(std::slice::from_raw_parts(at, row));
            }
        }
        self.context.Unmap(&self.stage, 0);
        Sample::new(self.width, self.height, data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wait(p: &mut Clip, condition: impl Fn(&Clip) -> bool) {
        let t = Instant::now();
        loop {
            p.poll();
            assert!(p.error.is_none(), "preview error {:?}", p.error);
            if condition(p) {
                break;
            }
            assert!(
                t.elapsed() < Duration::from_secs(12),
                "at {} of {} playing {} image {}",
                p.position,
                p.duration,
                p.playing,
                p.frame.is_some()
            );
            thread::sleep(Duration::from_millis(20));
        }
    }
    #[test]
    #[ignore = "muted playback of synthetic files only"]
    fn native_video_clock_pause_seek_and_rate() {
        let dir = std::env::var("HADAL_TEST_FRAMES")
            .unwrap()
            .replace('/', "\\");
        for (name, w, h) in [("fixture", 480, 270), ("note", 480, 480)] {
            let path = format!("{dir}\\gallery-native-{name}.mp4");
            let mut p = Clip::open(path, true, None).unwrap();
            wait(&mut p, |v| {
                v.started && v.position >= 0.15 && v.frame.is_some()
            });
            let frame = p.frame.as_ref().unwrap();
            assert_eq!((frame.width(), frame.height()), (w, h));
            assert!((p.duration - 7.0).abs() < 0.1);
            p.toggle();
            wait(&mut p, |p| p.settled && !p.playing);
            let old = p.frame.take().unwrap();
            p.seek(0.5);
            wait(&mut p, |p| {
                p.settled && !p.playing && p.position > 3.1 && p.position < 3.9 && p.frame.is_some()
            });
            assert_eq!(p.frame.as_ref().unwrap().width(), old.width());
            p.rate(1.5);
            p.toggle();
            wait(&mut p, |p| p.playing && p.position >= 4.0);
            p.seek(0.95);
            wait(&mut p, |p| !p.playing && p.position >= 6.8);
            p.toggle();
            wait(&mut p, |p| {
                p.playing && p.position > 0.0 && p.position < 2.0
            });
        }
    }
    #[test]
    #[ignore = "muted local playback of synthetic microphone samples"]
    fn native_ogg_preview_roundtrip() {
        let upload = crate::record_ui::test_voice_file(1);
        upload.verify_bytes().unwrap();
        let file = upload.temp.clone().unwrap();
        let mut p = Clip::open(upload.path.clone(), false, Some(file.clone())).unwrap();
        wait(&mut p, |p| p.started && p.position > 0.12);
        drop(upload);
        assert!(p.frame.is_none());
        assert!((p.duration - 1.0).abs() < 0.05);
        drop(p);
        let t = Instant::now();
        while Arc::strong_count(&file) > 1 && t.elapsed() < Duration::from_secs(4) {
            thread::sleep(Duration::from_millis(30));
        }
        let path = file.0.clone();
        drop(file);
        assert!(!path.exists());
    }
}
