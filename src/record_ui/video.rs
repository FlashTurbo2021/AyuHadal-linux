//! Windows owns the camera pipeline. Consent starts on the UI STA, then the
//! asynchronous initialization, encoder, preview reader and shutdown live on
//! the recording worker. No frames are retained in the history image cache.
use super::{Command, Event, Session, Upload};
use crate::{
    clip_frame::Sample,
    media_input::{self, Kind},
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{AgileReference, Interface, HSTRING},
    Foundation::IAsyncAction,
    Graphics::Imaging::{BitmapBufferAccessMode, BitmapPixelFormat, BitmapSize, SoftwareBitmap},
    Media::{
        Capture::{
            Frames::*, MediaCapture, MediaCaptureFailedEventHandler,
            MediaCaptureInitializationSettings, MediaCaptureMemoryPreference, MediaStreamType,
            StreamingCaptureMode,
        },
        Devices::MediaCapturePauseBehavior,
        MediaProperties::{MediaEncodingProfile, MediaEncodingSubtypes, VideoEncodingQuality},
    },
    Storage::StorageFile,
    Win32::System::WinRT::IMemoryBufferByteAccess,
};

const CAM: &str = "Камера или микрофон недоступны. Проверь разрешения Windows и другие приложения.";
const LOST: &str = "Запись прервана устройством. Проверь камеру и микрофон.";
const INVALID: &str = "Запись повреждена или видео недоступно. Запиши ещё раз.";

struct Camera(MediaCapture);
impl Drop for Camera {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}

pub(super) struct Opening {
    device: AgileReference<MediaCapture>,
    init: IAsyncAction,
}
impl Opening {
    pub(super) fn begin() -> Result<Self, String> {
        let settings = MediaCaptureInitializationSettings::new().map_err(|_| CAM)?;
        settings
            .SetStreamingCaptureMode(StreamingCaptureMode::AudioAndVideo)
            .map_err(|_| CAM)?;
        settings
            .SetMemoryPreference(MediaCaptureMemoryPreference::Cpu)
            .map_err(|_| CAM)?;
        let camera = MediaCapture::new().map_err(|_| CAM)?;
        // Marshal through WinRT. MediaCapture itself is apartment-bound.
        let device = AgileReference::new(&camera).map_err(|_| CAM)?;
        let init = camera
            .InitializeWithSettingsAsync(&settings)
            .map_err(|_| CAM)?;
        Ok(Self { device, init })
    }
}

struct Reader(MediaFrameReader);
impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.0.StopAsync().and_then(|op| op.get());
        let _ = self.0.Close();
    }
}
fn preview_size(w: u32, h: u32) -> Option<BitmapSize> {
    if !(16..=8192).contains(&w) || !(16..=8192).contains(&h) {
        return None;
    }
    let scale = (640.0 / w.max(h) as f64).min(1.0);
    Some(BitmapSize {
        Width: ((w as f64 * scale).round() as u32).max(2) & !1,
        Height: ((h as f64 * scale).round() as u32).max(2) & !1,
    })
}
impl Reader {
    fn start(camera: &MediaCapture, s: &Session) -> Option<Self> {
        let sources = camera.FrameSources().ok()?;
        let subtype = MediaEncodingSubtypes::Bgra8().ok()?;
        for stream in [MediaStreamType::VideoPreview, MediaStreamType::VideoRecord] {
            for entry in &sources {
                if s.cancelled() {
                    return None;
                }
                let Ok(source) = entry.Value() else { continue };
                let Ok(info) = source.Info() else { continue };
                if info.SourceKind().ok() != Some(MediaFrameSourceKind::Color)
                    || info.MediaStreamType().ok() != Some(stream)
                {
                    continue;
                }
                let Ok(fmt) = source.CurrentFormat().and_then(|f| f.VideoFormat()) else {
                    continue;
                };
                let Some(size) = preview_size(fmt.Width().unwrap_or(0), fmt.Height().unwrap_or(0))
                else {
                    continue;
                };
                let Ok(reader) = camera
                    .CreateFrameReaderWithSubtypeAndSizeAsync(&source, &subtype, size)
                    .and_then(|op| op.get())
                else {
                    continue;
                };
                let _ = reader.SetAcquisitionMode(MediaFrameReaderAcquisitionMode::Realtime);
                if reader.StartAsync().and_then(|op| op.get()).ok()
                    == Some(MediaFrameReaderStartStatus::Success)
                {
                    return Some(Self(reader));
                }
                let _ = reader.Close();
            }
        }
        None
    }
    fn latest(&self) -> Option<Sample> {
        let sample = self.0.TryAcquireLatestFrame().ok()?;
        let pixels = sample
            .VideoMediaFrame()
            .and_then(|v| v.SoftwareBitmap())
            .ok()
            .and_then(|image| {
                let pixels = bitmap(&image);
                let _ = image.Close();
                pixels
            });
        let _ = sample.Close();
        pixels
    }
}
fn bitmap(image: &SoftwareBitmap) -> Option<Sample> {
    if image.BitmapPixelFormat().ok()? != BitmapPixelFormat::Bgra8 {
        return None;
    }
    let width = u32::try_from(image.PixelWidth().ok()?).ok()?;
    let height = u32::try_from(image.PixelHeight().ok()?).ok()?;
    if !(1..=1280).contains(&width) || !(1..=1280).contains(&height) {
        return None;
    }
    let buf = image.LockBuffer(BitmapBufferAccessMode::Read).ok()?;
    let plane = buf.GetPlaneDescription(0).ok()?;
    let start = usize::try_from(plane.StartIndex).ok()?;
    let stride = usize::try_from(plane.Stride).ok()?;
    let row = width as usize * 4;
    if stride < row || stride > row + 65536 {
        return None;
    }
    let memory = buf.CreateReference().ok()?;
    let access = memory.cast::<IMemoryBufferByteAccess>().ok()?;
    let (mut ptr, mut available) = (std::ptr::null_mut(), 0);
    unsafe { access.GetBuffer(&mut ptr, &mut available).ok()? }
    if ptr.is_null() || start + stride * (height - 1) as usize + row > available as usize {
        return None;
    }
    let mut pixels = Vec::with_capacity(row * height as usize);
    for y in 0..height as usize {
        // Plane, reference and software bitmap all remain locked here.
        pixels.extend_from_slice(unsafe {
            std::slice::from_raw_parts(ptr.add(start + stride * y), row)
        });
    }
    Sample::new(width, height, pixels)
}

fn profile(
    quality: VideoEncodingQuality,
    round: bool,
) -> windows::core::Result<MediaEncodingProfile> {
    let p = MediaEncodingProfile::CreateMp4(quality)?;
    let v = p.Video()?;
    v.SetBitrate(if round { 2_000_000 } else { 2_400_000 })?;
    p.SetVideo(&v)?;
    Ok(p)
}
fn limit(kind: Kind) -> Duration {
    // Allow headroom for the last sample, including AAC encoder padding.
    Duration::from_millis(if kind == Kind::VideoNote {
        59_300
    } else {
        super::VIDEO_SECONDS * 1000 - 750
    })
}
pub(super) fn record(open: Opening, kind: Kind, s: &Session) -> Result<Option<Upload>, String> {
    let Opening { device, init } = open;
    let device = Camera(device.resolve().map_err(|_| CAM)?);
    init.get().map_err(|_| CAM)?;
    if s.cancelled() {
        return Ok(None);
    }
    let temp = super::make_temp(kind)?;
    let path = temp.0.to_str().ok_or(INVALID)?;
    let stored = StorageFile::GetFileFromPathAsync(&HSTRING::from(path))
        .and_then(|v| v.get())
        .map_err(|_| "Не удалось создать видеофайл.")?;
    let round = kind == Kind::VideoNote;
    let failed = Arc::new(AtomicBool::new(false));
    let f = failed.clone();
    device
        .0
        .Failed(&MediaCaptureFailedEventHandler::new(move |_, _| {
            f.store(true, Ordering::Release);
            Ok(())
        }))
        .map_err(|_| CAM)?;
    let mut started = false;
    for quality in [VideoEncodingQuality::HD720p, VideoEncodingQuality::Vga] {
        if s.cancelled() {
            return Ok(None);
        }
        let Ok(profile) = profile(quality, round) else {
            continue;
        };
        if device
            .0
            .StartRecordToStorageFileAsync(&profile, &stored)
            .and_then(|v| v.get())
            .is_ok()
        {
            started = true;
            break;
        }
    }
    if !started {
        return Err(CAM.into());
    }
    let mut since = Instant::now();
    let mut elapsed = Duration::ZERO;
    let mut paused = false;
    s.notify(Event::Started)?;
    let reader = Reader::start(&device.0, s);
    if reader.is_none() {
        s.notify(Event::Notice("Без предпросмотра"))?;
    }
    let mut last_preview = None;
    let mut warning = false;
    let cancelled = loop {
        if s.cancelled() {
            break true;
        }
        if failed.load(Ordering::Acquire) {
            return Err(LOST.into());
        }
        let at = elapsed
            + if paused {
                Duration::ZERO
            } else {
                since.elapsed()
            };
        if at >= limit(kind) {
            break false;
        }
        if !paused {
            let frame = reader.as_ref().and_then(Reader::latest);
            if frame.is_some() {
                if warning {
                    s.notify(Event::Notice(""))?;
                    warning = false;
                }
                last_preview = Some(at)
            }
            if !warning
                && reader.is_some()
                && at.saturating_sub(last_preview.unwrap_or_default()) > Duration::from_secs(2)
            {
                warning = true;
                s.notify(Event::Notice("Нет изображения"))?;
            }
            s.frame(frame, at.as_secs_f64());
        }
        let wait = if paused {
            Duration::from_millis(250)
        } else {
            Duration::from_millis(40).min(limit(kind) - at)
        };
        match s.next(wait) {
            Some(Command::Cancel) => break true,
            Some(Command::Stop) => break false,
            Some(Command::Pause) if !paused => {
                // If a driver refuses pause, close the file immediately rather
                // than continuing to record behind a paused UI.
                if device
                    .0
                    .PauseRecordAsync(MediaCapturePauseBehavior::RetainHardwareResources)
                    .and_then(|v| v.get())
                    .is_err()
                {
                    break false;
                }
                elapsed += since.elapsed();
                paused = true;
                s.notify(Event::Paused(true))?;
            }
            Some(Command::Resume) if paused => {
                if device.0.ResumeRecordAsync().and_then(|v| v.get()).is_err() {
                    break false;
                }
                since = Instant::now();
                paused = false;
                s.notify(Event::Paused(false))?;
            }
            _ => {}
        }
    };
    if !cancelled {
        s.notify(Event::Processing)?
    }
    let stopped = device.0.StopRecordAsync().and_then(|op| op.get());
    drop(reader);
    drop(device);
    drop(stored);
    if cancelled || s.cancelled() {
        return Ok(None);
    }
    stopped.map_err(|_| LOST)?;
    let info = validated(path, round)?;
    if !round {
        return ready(s, kind, temp, info);
    }
    let masked = super::make_temp(kind)?;
    let dest = masked.0.to_str().ok_or(INVALID)?;
    std::fs::remove_file(&masked.0).map_err(|_| INVALID)?;
    if !crate::video_circle::mask(path, dest, || s.cancelled())? || s.cancelled() {
        return Ok(None);
    }
    let final_info = validated(dest, true)?;
    let side = info.width.min(info.height).min(640) / 2 * 2;
    if final_info.width != side
        || final_info.height != side
        || final_info.duration.abs_diff(info.duration) > 1
    {
        return Err("Не удалось проверить видеосообщение. Оригинал не отправлен.".into());
    }
    ready(s, kind, masked, final_info)
}

fn ready(
    s: &Session,
    kind: Kind,
    temp: Arc<super::Temporary>,
    info: media_input::Info,
) -> Result<Option<Upload>, String> {
    let file = super::upload(kind, temp, info)?;
    if s.cancelled() {
        return Ok(None);
    }
    let (w, h, pixels) = crate::video_circle::poster(&file.path)?;
    if w != info.width as u32 || h != info.height as u32 {
        return Err(INVALID.into());
    }
    let frame = Sample::new(w, h, pixels).ok_or(INVALID)?;
    s.notify(Event::Poster(frame))?;
    Ok(Some(file))
}
fn validated(path: &str, round: bool) -> Result<media_input::Info, String> {
    let cap = if round { 32 } else { 128 } * 1024 * 1024;
    let duration = if round {
        60
    } else {
        super::VIDEO_SECONDS as i32
    };
    if !std::fs::metadata(path).is_ok_and(|m| m.len() > 0 && m.len() <= cap) {
        return Err(INVALID.into());
    }
    media_input::probe_mp4(path)
        .filter(|i| {
            i.h264
                && (16..=1280).contains(&i.width)
                && (16..=1280).contains(&i.height)
                && (1..=duration).contains(&i.duration)
        })
        .ok_or_else(|| INVALID.into())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_is_proportional_and_bounded() {
        for (w, h, dw, dh) in [
            (1280, 720, 640, 360),
            (640, 480, 640, 480),
            (720, 1280, 360, 640),
        ] {
            let s = preview_size(w, h).unwrap();
            assert_eq!((s.Width, s.Height), (dw, dh));
        }
        assert!(preview_size(u32::MAX, 123).is_none());
        assert!(limit(Kind::VideoNote) < Duration::from_secs(60));
        assert!(limit(Kind::Video) > Duration::from_secs(60));
    }
}
