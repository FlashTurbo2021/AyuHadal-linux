//! One asynchronous Media Foundation read at a time. Only owned, tight
//! top-down BGRX pixels leave the callback. A stalled USB driver never blocks
//! the UI or the microphone pump waiting for the next image.
use super::devices::Device;
use crate::mf_lazy::{
    MFCreateAttributes, MFCreateMediaType, MFCreateSourceReaderFromMediaSource,
    MFEnumDeviceSources, MFShutdown, MFStartup,
};
use std::sync::{mpsc, Arc, RwLock};
use windows::{
    core::{implement, Interface, GUID, HRESULT},
    Win32::{Media::MediaFoundation::*, System::Com::CoTaskMemFree},
};

const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const CAMERA: &str = "Камера занята или отключена. Выбери другую камеру.";
const FORMAT: &str = "Камера не поддерживает подходящий формат видео.";
const LOST: &str = "Камера перестала передавать изображение.";
fn device_error(e: windows::core::Error) -> String {
    if e.code() == windows::Win32::Foundation::E_ACCESSDENIED {
        "Разреши доступ к камере в настройках Windows.".into()
    } else {
        format!("{CAMERA} ({:08X})", e.code().0)
    }
}

pub(super) struct Foundation;
impl Foundation {
    pub fn start() -> Result<Self, String> {
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }
            .map_err(|_| "Для камеры нужен Media Feature Pack Windows.")?;
        Ok(Self)
    }
}
impl Drop for Foundation {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
        }
    }
}

pub(super) fn attributes(size: u32) -> windows::core::Result<IMFAttributes> {
    let mut attrs = None;
    unsafe { MFCreateAttributes(&mut attrs, size)? };
    attrs.ok_or_else(|| windows::Win32::Foundation::E_POINTER.into())
}

fn property(device: &IMFActivate, key: &GUID) -> Option<String> {
    unsafe {
        let n = device.GetStringLength(key).ok()? as usize;
        if !(1..=4096).contains(&n) {
            return None;
        }
        let mut buf = vec![0; n + 1];
        device.GetString(key, &mut buf, None).ok()?;
        String::from_utf16(&buf[..n])
            .ok()
            .filter(|v| !v.contains('\0'))
    }
}

// These are activation descriptors. Opening the list does not turn a camera on.
fn sources() -> Result<Vec<(Device, IMFActivate)>, String> {
    unsafe {
        let attrs = attributes(1).map_err(device_error)?;
        attrs
            .SetGUID(
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
            )
            .map_err(device_error)?;
        let mut raw = std::ptr::null_mut();
        let mut count = 0;
        MFEnumDeviceSources(&attrs, &mut raw, &mut count).map_err(device_error)?;
        if raw.is_null() {
            return Ok(Vec::new());
        }
        let mut devices = Vec::new();
        // Take each returned COM reference exactly once before freeing the array.
        for i in 0..count as usize {
            let Some(d) = raw.add(i).read() else { continue };
            let Some(id) = property(&d, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK)
            else {
                continue;
            };
            let label = property(&d, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME).unwrap_or_default();
            if let Some(item) = Device::new(id, label, "Камера", i) {
                devices.push((item, d));
            }
        }
        CoTaskMemFree(Some(raw.cast()));
        Ok(devices)
    }
}
pub(super) fn cameras() -> Result<Vec<Device>, String> {
    let _mf = Foundation::start()?;
    Ok(sources()?.into_iter().map(|(item, _)| item).collect())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Format {
    pub width: usize,
    pub height: usize,
    pub pitch: i32,
}
impl Format {
    unsafe fn read(ty: &IMFMediaType) -> Option<Self> {
        if ty.GetGUID(&MF_MT_SUBTYPE).ok()? != MFVideoFormat_RGB32 {
            return None;
        }
        let (width, height) = dimensions(ty)?;
        if !valid_size(width, height) {
            return None;
        }
        let pitch = ty
            .GetUINT32(&MF_MT_DEFAULT_STRIDE)
            .map(|p| p as i32)
            .unwrap_or(-(width as i32 * 4));
        ((width * 4..=width * 4 + 65536).contains(&(pitch.unsigned_abs() as usize))).then_some(
            Self {
                width,
                height,
                pitch,
            },
        )
    }

    fn copy_rows(self, buf: &[u8], first: usize, pitch: i32) -> Option<Vec<u8>> {
        let row = self.width.checked_mul(4)?;
        if !valid_size(self.width, self.height) || (pitch.unsigned_abs() as usize) < row {
            return None;
        }
        let last = first.checked_add_signed((self.height as isize - 1) * pitch as isize)?;
        if last.max(first).checked_add(row)? > buf.len() {
            return None;
        }
        let mut out = Vec::with_capacity(row * self.height);
        if pitch == row as i32 {
            out.extend_from_slice(&buf[first..first + row * self.height]);
        } else {
            for y in 0..self.height {
                let at = first.checked_add_signed(y as isize * pitch as isize)?;
                out.extend_from_slice(&buf[at..at + row]);
            }
        }
        Some(out)
    }
    unsafe fn pixels(self, sample: &IMFSample) -> Option<Vec<u8>> {
        let buffer = sample.ConvertToContiguousBuffer().ok()?;
        let (mut base, mut len) = (std::ptr::null_mut(), 0);
        if let Ok(plane) = buffer.cast::<IMF2DBuffer2>() {
            let (mut top, mut pitch) = (std::ptr::null_mut(), 0);
            if plane
                .Lock2DSize(
                    MF2DBuffer_LockFlags_Read,
                    &mut top,
                    &mut pitch,
                    &mut base,
                    &mut len,
                )
                .is_ok()
            {
                let pixels = if !base.is_null() && (1..=64 * 1024 * 1024).contains(&len) {
                    (top as usize)
                        .checked_sub(base as usize)
                        .and_then(|offset| {
                            self.copy_rows(
                                std::slice::from_raw_parts(base, len as usize),
                                offset,
                                pitch,
                            )
                        })
                } else {
                    None
                };
                plane.Unlock2D().ok()?;
                return pixels;
            }
        }
        buffer.Lock(&mut base, None, Some(&mut len)).ok()?;
        let pixels = if !base.is_null() && (1..=64 * 1024 * 1024).contains(&len) {
            let pitch = if len as usize == self.width * self.height * 4 {
                self.pitch.signum() * (self.width as i32 * 4)
            } else {
                self.pitch
            };
            let first = if pitch < 0 {
                (self.height - 1) * pitch.unsigned_abs() as usize
            } else {
                0
            };
            self.copy_rows(std::slice::from_raw_parts(base, len as usize), first, pitch)
        } else {
            None
        };
        buffer.Unlock().ok()?;
        pixels
    }
}
fn valid_size(w: usize, h: usize) -> bool {
    (16..=1280).contains(&w) && (16..=1280).contains(&h) && (w | h) & 1 == 0
}
unsafe fn dimensions(ty: &IMFMediaType) -> Option<(usize, usize)> {
    let v = ty.GetUINT64(&MF_MT_FRAME_SIZE).ok()?;
    Some(((v >> 32) as usize, v as u32 as usize))
}
fn score(w: usize, h: usize, fps: u32) -> (bool, bool, usize, u32, usize) {
    (
        fps < 20,
        w.max(h) > 1280,
        w.min(h).abs_diff(720),
        fps.abs_diff(30),
        w.max(h).abs_diff(1280),
    )
}

unsafe fn negotiate(reader: &IMFSourceReader) -> Result<Format, String> {
    reader
        .SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)
        .map_err(device_error)?;
    reader
        .SetStreamSelection(STREAM, true)
        .map_err(device_error)?;
    let mut modes = Vec::new();
    for index in 0..512 {
        let Ok(ty) = reader.GetNativeMediaType(STREAM, index) else {
            break;
        };
        let Some((w, h)) = dimensions(&ty) else {
            continue;
        };
        if !(16..=8192).contains(&w) || !(16..=8192).contains(&h) {
            continue;
        }
        let fps = ty
            .GetUINT64(&MF_MT_FRAME_RATE)
            .ok()
            .map_or(30, |v| (v >> 32) as u32 / (v as u32).max(1));
        modes.push((score(w, h, fps), ty, w, h));
    }
    modes.sort_by_key(|row| row.0);
    for (_, ty, w, h) in modes {
        if reader.SetCurrentMediaType(STREAM, None, &ty).is_err() {
            continue;
        }
        let rgb = MFCreateMediaType().map_err(device_error)?;
        rgb.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .map_err(device_error)?;
        rgb.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
            .map_err(device_error)?;
        if !valid_size(w, h) {
            let max = w.max(h).max(1280);
            let even = |v: usize| (v * 1280 / max).max(16) as u64 & !1;
            rgb.SetUINT64(&MF_MT_FRAME_SIZE, even(w) << 32 | even(h))
                .map_err(device_error)?;
        }
        if reader.SetCurrentMediaType(STREAM, None, &rgb).is_err() {
            continue;
        }
        if let Some(f) = reader
            .GetCurrentMediaType(STREAM)
            .ok()
            .and_then(|t| Format::read(&t))
        {
            return Ok(f);
        }
    }
    Err(FORMAT.into())
}

enum Read {
    Pixels(Vec<u8>),
    Changed,
    Skip,
    Failed(String),
}
#[implement(IMFSourceReaderCallback)]
struct Receiver {
    format: Arc<RwLock<Option<Format>>>,
    tx: mpsc::SyncSender<Read>,
}
impl IMFSourceReaderCallback_Impl for Receiver_Impl {
    fn OnReadSample(
        &self,
        status: HRESULT,
        _stream: u32,
        flags: u32,
        _time: i64,
        sample: Option<&IMFSample>,
    ) -> windows::core::Result<()> {
        let value = if status.is_err() {
            Read::Failed(device_error(status.into()))
        } else if flags & (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_ENDOFSTREAM.0) as u32 != 0
        {
            Read::Failed(LOST.into())
        } else if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
            Read::Changed
        } else if let Some(sample) = sample {
            let state = self.format.read().ok().and_then(|v| *v);
            match state.and_then(|f| unsafe { f.pixels(sample) }) {
                Some(pixels) => Read::Pixels(pixels),
                None => Read::Failed(FORMAT.into()),
            }
        } else {
            Read::Skip
        };
        let _ = self.tx.try_send(value);
        Ok(())
    }
    fn OnFlush(&self, _stream: u32) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnEvent(&self, _stream: u32, _event: Option<&IMFMediaEvent>) -> windows::core::Result<()> {
        Ok(())
    }
}

struct Active(IMFActivate);
impl Drop for Active {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.ShutdownObject();
        }
    }
}
pub(super) struct Camera {
    pub format: Format,
    reader: IMFSourceReader,
    _active: Active,
    output: Arc<RwLock<Option<Format>>>,
    rx: mpsc::Receiver<Read>,
}
impl Camera {
    pub fn open(id: &str) -> Result<Self, String> {
        let (_, activate) = sources()?
            .into_iter()
            .find(|(d, _)| id.is_empty() || d.id == id)
            .ok_or(if id.is_empty() {
                "Камера не найдена."
            } else {
                "Выбранная камера отключена. Смени её в настройках."
            })?;
        unsafe {
            let source: IMFMediaSource = activate.ActivateObject().map_err(device_error)?;
            let active = Active(activate);
            let output = Arc::new(RwLock::new(None));
            let (tx, rx) = mpsc::sync_channel(1);
            let cb: IMFSourceReaderCallback = Receiver {
                format: output.clone(),
                tx,
            }
            .into();
            let attrs = attributes(3).map_err(device_error)?;
            attrs
                .SetUnknown(&MF_SOURCE_READER_ASYNC_CALLBACK, &cb)
                .map_err(device_error)?;
            attrs
                .SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)
                .map_err(device_error)?;
            attrs
                .SetUINT32(&MF_SOURCE_READER_DISCONNECT_MEDIASOURCE_ON_SHUTDOWN, 1)
                .map_err(device_error)?;
            let reader =
                MFCreateSourceReaderFromMediaSource(&source, &attrs).map_err(device_error)?;
            let format = negotiate(&reader)?;
            *output.write().map_err(|_| FORMAT)? = Some(format);
            let camera = Self {
                format,
                reader,
                _active: active,
                output,
                rx,
            };
            camera.request()?;
            Ok(camera)
        }
    }
    fn request(&self) -> Result<(), String> {
        unsafe { self.reader.ReadSample(STREAM, 0, None, None, None, None) }.map_err(device_error)
    }
    pub fn poll(&mut self) -> Result<Option<Vec<u8>>, String> {
        let value = match self.rx.try_recv() {
            Ok(Read::Pixels(v)) => Some(v),
            Ok(Read::Failed(e)) => return Err(e),
            Ok(Read::Changed) => {
                let format = unsafe {
                    self.reader
                        .GetCurrentMediaType(STREAM)
                        .ok()
                        .and_then(|t| Format::read(&t))
                }
                .ok_or(FORMAT)?;
                if (format.width, format.height) != (self.format.width, self.format.height) {
                    return Err(FORMAT.into());
                }
                self.format = format;
                *self.output.write().map_err(|_| FORMAT)? = Some(format);
                None
            }
            Ok(Read::Skip) => None,
            Err(mpsc::TryRecvError::Disconnected) => return Err(LOST.into()),
            Err(mpsc::TryRecvError::Empty) => return Ok(None),
        };
        self.request()?;
        Ok(value)
    }
}
impl Drop for Camera {
    fn drop(&mut self) {
        unsafe {
            let _ = self.reader.Flush(STREAM);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn camera_rows_preserve_orientation_and_ignore_padding() {
        let f = Format {
            width: 16,
            height: 16,
            pitch: 72,
        };
        let mut src = vec![0xff; 72 * 16];
        for (i, row) in src.chunks_mut(72).enumerate() {
            row[..64].fill(i as u8);
        }
        let normal = f.copy_rows(&src, 0, 72).unwrap();
        let flipped = f.copy_rows(&src, 72 * 15, -72).unwrap();
        assert_eq!((normal[0], flipped[0]), (0, 15));
        assert_eq!(normal.len(), 16 * 16 * 4);
        assert!(normal.iter().all(|v| *v < 16));
        assert!(f.copy_rows(&src[..1080], 0, 72).is_none());
        assert!(f.copy_rows(&src, 0, -72).is_none());
    }
    #[test]
    fn prefer_realtime_to_high_resolution_still_capture() {
        assert!(score(640, 480, 30) < score(1280, 720, 5));
        assert!(score(1280, 720, 30) < score(1920, 1080, 30));
        assert!(score(1280, 720, 30) < score(1280, 720, 60));
    }
}
