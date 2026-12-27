//! Media Foundation post-process for Telegram video notes. Decode each camera
//! frame to RGB32, permanently black out pixels beyond an inset circle, then
//! encode H.264 and mux the original AAC audio. No external executable.
use crate::mf_lazy::{
    MFCreateAttributes, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
    MFCreateSinkWriterFromURL, MFCreateSourceReaderFromURL, MFShutdown, MFStartup,
};
use std::time::{Duration, Instant};
use windows::{core::HSTRING, Win32::Media::MediaFoundation::*};
fn error(e: windows::core::Error) -> String {
    format!("Media Foundation {}", e.code())
}
struct Mf;
impl Drop for Mf {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
        }
    }
}
/// Mask a square RGB32 frame. Padding is zeroed as well. Inset avoids detail
/// bleeding at the visible border after color conversion and H.264 filtering.
fn mask_pixels(bytes: &mut [u8], side: usize, stride: usize) -> bool {
    if !(1..=640).contains(&side)
        || stride < side * 4
        || stride.checked_mul(side).is_none_or(|n| n > bytes.len())
    {
        return false;
    }
    let radius = (side as i64 - 4).max(0);
    for (y, row) in bytes[..stride * side].chunks_exact_mut(stride).enumerate() {
        let dy = 2 * y as i64 + 1 - side as i64;
        for (x, pixel) in row[..side * 4].chunks_exact_mut(4).enumerate() {
            let dx = 2 * x as i64 + 1 - side as i64;
            if dx * dx + dy * dy > radius * radius {
                pixel.fill(0);
            }
        }
        row[side * 4..].fill(0);
    }
    bytes[stride * side..].fill(0);
    true
}
/// The H.264 decoder may expose padded storage, for example 272 rows for
/// 270 visible lines. Only accept that layout if the advertised aperture
/// describes the original visible frame exactly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layout {
    first: usize,
    stride: usize,
    width: usize,
    height: usize,
}
impl Layout {
    fn new(
        (width, height): (usize, usize),
        storage: (usize, usize),
        pitch: i32,
        aperture: Option<[u8; 16]>,
    ) -> Option<Self> {
        let (w, h) = storage;
        let stride = pitch.unsigned_abs() as usize;
        if !(8..=1280).contains(&width)
            || !(8..=1280).contains(&height)
            || !(width..=width + 128).contains(&w)
            || !(height..=height + 128).contains(&h)
            || !(w * 4..=w * 4 + 65536).contains(&stride)
        {
            return None;
        }
        let (x, top) = if (width, height) == storage {
            (0, 0)
        } else {
            // MFVideoArea has two 16.16 offsets followed by a SIZE.
            let a = aperture?;
            let read = |i| u32::from_le_bytes([a[i], a[i + 1], a[i + 2], a[i + 3]]) as usize;
            let (left, top) = (read(0), read(4));
            if (left | top) & 0xffff != 0 || (read(8), read(12)) != (width, height) {
                return None;
            }
            (left >> 16, top >> 16)
        };
        if x + width > w || top + height > h {
            return None;
        }
        let row = if pitch < 0 { h - height - top } else { top };
        Some(Self {
            first: row * stride + x * 4,
            stride,
            width,
            height,
        })
    }

    unsafe fn changed(
        ty: &IMFMediaType,
        visible: (usize, usize),
        bottom_up: bool,
    ) -> Result<Self, String> {
        let bad = "Медиаформат изменился во время записи.";
        if ty.GetGUID(&MF_MT_SUBTYPE).map_err(error)? != MFVideoFormat_RGB32 {
            return Err(bad.into());
        }
        let frame = ty.GetUINT64(&MF_MT_FRAME_SIZE).map_err(error)?;
        let dims = ((frame >> 32) as usize, frame as u32 as usize);
        let pitch = ty
            .GetUINT32(&MF_MT_DEFAULT_STRIDE)
            .map(|v| v as i32)
            .unwrap_or_else(|_| (dims.0 as i32).saturating_mul(if bottom_up { -4 } else { 4 }));
        if (pitch < 0) != bottom_up {
            return Err(bad.into());
        }
        let area = [&MF_MT_MINIMUM_DISPLAY_APERTURE, &MF_MT_GEOMETRIC_APERTURE]
            .into_iter()
            .find_map(|key| {
                let mut blob = [0; 16];
                let mut size = 0;
                ty.GetBlob(key, &mut blob, Some(&mut size)).ok()?;
                (size == 16).then_some(blob)
            });
        Self::new(visible, dims, pitch, area).ok_or_else(|| bad.into())
    }
}

/// Map the full centre square to the Telegram size. Reuse these coefficients
/// for every frame so HD capture and the live preview have the same crop.
struct Crop {
    side: usize,
    span: usize,
    axis: Vec<(usize, usize, u32)>,
}
impl Crop {
    fn new(width: usize, height: usize) -> Self {
        let span = width.min(height);
        let side = span.min(640) / 2 * 2;
        let axis = if span == side {
            Vec::new()
        } else {
            (0..side)
                .map(|i| {
                    let p = ((2 * i + 1) * span * 128 + side / 2) / side - 128;
                    (p / 256, (p / 256 + 1).min(span - 1), (p % 256) as u32)
                })
                .collect()
        };
        Self { side, span, axis }
    }
    fn apply(&self, source: &[u8], layout: Layout, out: &mut [u8]) -> bool {
        let Layout {
            first,
            stride,
            width,
            height,
        } = layout;
        let Self {
            side,
            span,
            ref axis,
        } = *self;
        if side == 0 || span != width.min(height) || out.len() < side * side * 4 {
            return false;
        }
        let at = first + (height - span) / 2 * stride + (width - span) / 2 * 4;
        if source.len() < at + (span - 1) * stride + span * 4 {
            return false;
        }
        let row = |y: usize| &source[at + y * stride..at + y * stride + span * 4];
        for (y, dest) in out[..side * side * 4]
            .chunks_exact_mut(side * 4)
            .enumerate()
        {
            if axis.is_empty() {
                dest.copy_from_slice(row(y));
                continue;
            }
            let (a, b, fy) = axis[y];
            let (top, bottom) = (row(a), row(b));
            for (p, &(l, r, fx)) in dest.chunks_exact_mut(4).zip(axis) {
                for c in 0..3 {
                    let interp =
                        |v: &[u8]| v[l * 4 + c] as u32 * (256 - fx) + v[r * 4 + c] as u32 * fx;
                    p[c] = ((interp(top) * (256 - fy) + interp(bottom) * fy + 32768) >> 16) as u8;
                }
                p[3] = 0;
            }
        }
        mask_pixels(out, side, side * 4)
    }
}
struct Recording {
    reader: IMFSourceReader,
    audio: IMFMediaType,
    layout: Layout,
    rate: u64,
    bottom_up: bool,
    // Shutdown after releasing the reader and its media types.
    _api: Mf,
}
fn open(input: &str) -> Result<Recording, String> {
    if !crate::prerequisites::media_ready() {
        return Err("Для видеосообщений нужен Windows Media Feature Pack (Windows N/KN).".into());
    }
    unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(error)?;
    }
    let api = Mf;
    unsafe {
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 2).map_err(error)?;
        let attrs = attrs.ok_or("Нет атрибутов MF.")?;
        attrs
            .SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)
            .map_err(error)?;
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(input), &attrs).map_err(error)?;
        let vs = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let aus = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
        reader
            .SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)
            .map_err(error)?;
        reader.SetStreamSelection(vs, true).map_err(error)?;
        reader.SetStreamSelection(aus, true).map_err(error)?;
        let rgb = MFCreateMediaType().map_err(error)?;
        rgb.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .map_err(error)?;
        rgb.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
            .map_err(error)?;
        reader.SetCurrentMediaType(vs, None, &rgb).map_err(error)?;
        let current = reader.GetCurrentMediaType(vs).map_err(error)?;
        let frame = current.GetUINT64(&MF_MT_FRAME_SIZE).map_err(error)?;
        let width = (frame >> 32) as usize;
        let height = (frame & 0xffffffff) as usize;
        if !(8..=1280).contains(&width) || !(8..=1280).contains(&height) {
            return Err("Ожидался кадр не более 1280 px.".into());
        }
        let signed_stride = current
            .GetUINT32(&MF_MT_DEFAULT_STRIDE)
            .map(|v| v as i32)
            .unwrap_or(-(width as i32 * 4));
        let layout = Layout::new((width, height), (width, height), signed_stride, None)
            .ok_or("Недопустимый формат кадра.")?;
        let rate = current
            .GetUINT64(&MF_MT_FRAME_RATE)
            .ok()
            .filter(|v| v >> 32 > 0 && (*v as u32) > 0)
            .unwrap_or((30u64 << 32) | 1);
        let audio = reader.GetNativeMediaType(aus, 0).map_err(error)?;
        if audio.GetGUID(&MF_MT_SUBTYPE).map_err(error)? != MFAudioFormat_AAC {
            return Err("Ожидалась исходная AAC-дорожка.".into());
        }
        reader
            .SetCurrentMediaType(aus, None, &audio)
            .map_err(error)?;

        Ok(Recording {
            reader,
            audio,
            layout,
            rate,
            bottom_up: signed_stride < 0,
            _api: api,
        })
    }
}

/// Read the first frame of the actual file being offered for sending. It
/// must be viewable even if a camera only supports the recording stream.
pub fn poster(input: &str) -> Result<(u32, u32, Vec<u8>), String> {
    let source = open(input)?;
    let vs = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    let (width, height) = (source.layout.width, source.layout.height);
    let mut layout = source.layout;
    unsafe {
        for _ in 0..16 {
            let (mut flags, mut sample) = (0u32, None);
            source
                .reader
                .ReadSample(vs, 0, None, Some(&mut flags), None, Some(&mut sample))
                .map_err(error)?;
            if flags & (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_ENDOFSTREAM.0) as u32 != 0 {
                break;
            }
            if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                let ty = source.reader.GetCurrentMediaType(vs).map_err(error)?;
                layout = Layout::changed(&ty, (width, height), source.bottom_up)?;
            }
            let Some(sample) = sample else { continue };
            let buffer = sample.ConvertToContiguousBuffer().map_err(error)?;
            let (mut data, mut len) = (std::ptr::null_mut(), 0u32);
            buffer
                .Lock(&mut data, None, Some(&mut len))
                .map_err(error)?;
            let n = width * 4;
            if data.is_null() || layout.first + (height - 1) * layout.stride + n > len as usize {
                let _ = buffer.Unlock();
                break;
            }
            let mut out = Vec::with_capacity(n * height);
            for y in 0..height {
                let row = if source.bottom_up { height - 1 - y } else { y };
                let offset = layout.first + row * layout.stride;
                out.extend_from_slice(std::slice::from_raw_parts(data.add(offset), n));
            }
            buffer.Unlock().map_err(error)?;
            return Ok((width as u32, height as u32, out));
        }
    }
    Err("Не удалось прочитать первый кадр видео.".into())
}

pub fn mask(
    input: &str,
    output: &str,
    mut cancelled: impl FnMut() -> bool,
) -> Result<bool, String> {
    let source = open(input)?;
    let reader = &source.reader;
    let audio = &source.audio;
    let rate = source.rate;
    let mut layout = source.layout;
    let (width, height) = (layout.width, layout.height);
    let crop = Crop::new(width, height);
    let side = crop.side;
    unsafe {
        let writer = MFCreateSinkWriterFromURL(
            &HSTRING::from(output),
            None::<&IMFByteStream>,
            None::<&IMFAttributes>,
        )
        .map_err(error)?;
        let h264 = MFCreateMediaType().map_err(error)?;
        h264.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .map_err(error)?;
        h264.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)
            .map_err(error)?;
        h264.SetUINT32(&MF_MT_AVG_BITRATE, 1_000_000)
            .map_err(error)?;
        h264.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
            .map_err(error)?;
        let square = ((side as u64) << 32) | side as u64;
        h264.SetUINT64(&MF_MT_FRAME_SIZE, square).map_err(error)?;
        h264.SetUINT64(&MF_MT_FRAME_RATE, rate).map_err(error)?;
        h264.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)
            .map_err(error)?;
        let video_out = writer.AddStream(&h264).map_err(error)?;
        let input_type = MFCreateMediaType().map_err(error)?;
        input_type
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .map_err(error)?;
        input_type
            .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
            .map_err(error)?;
        input_type
            .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
            .map_err(error)?;
        input_type
            .SetUINT64(&MF_MT_FRAME_SIZE, square)
            .map_err(error)?;
        input_type
            .SetUINT64(&MF_MT_FRAME_RATE, rate)
            .map_err(error)?;
        input_type
            .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)
            .map_err(error)?;
        let out_stride = (side as i32 * 4) * if source.bottom_up { -1 } else { 1 };
        input_type
            .SetUINT32(&MF_MT_DEFAULT_STRIDE, out_stride as u32)
            .map_err(error)?;
        input_type
            .SetUINT32(&MF_MT_FIXED_SIZE_SAMPLES, 1)
            .map_err(error)?;
        input_type
            .SetUINT32(&MF_MT_SAMPLE_SIZE, (side * side * 4) as u32)
            .map_err(error)?;
        input_type
            .SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)
            .map_err(error)?;
        writer
            .SetInputMediaType(video_out, &input_type, None::<&IMFAttributes>)
            .map_err(error)?;
        let audio_out = writer.AddStream(audio).map_err(error)?;
        writer
            .SetInputMediaType(audio_out, audio, None::<&IMFAttributes>)
            .map_err(error)?;
        writer.BeginWriting().map_err(error)?;
        let deadline = Instant::now() + Duration::from_secs(120);
        let mut video_frames = 0usize;
        let mut audio_frames = 0usize;
        let mut video_done = false;
        let mut audio_done = false;
        let mut origins = [None; 2];
        for _ in 0..20000 {
            if cancelled() {
                return Ok(false);
            }
            if Instant::now() >= deadline {
                return Err("Истекло время обработки видео.".into());
            }
            let (mut stream, mut flags, mut time, mut sample) = (0u32, 0u32, 0i64, None);
            reader
                .ReadSample(
                    MF_SOURCE_READER_ANY_STREAM.0 as u32,
                    0,
                    Some(&mut stream),
                    Some(&mut flags),
                    Some(&mut time),
                    Some(&mut sample),
                )
                .map_err(error)?;
            if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                return Err("Ошибка декодирования кадра.".into());
            }
            let kind = reader
                .GetCurrentMediaType(stream)
                .map_err(error)?
                .GetGUID(&MF_MT_MAJOR_TYPE)
                .map_err(error)?;
            let video = kind == MFMediaType_Video;
            if !video && kind != MFMediaType_Audio {
                return Err("Неожиданный поток MP4.".into());
            }
            if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                let ty = reader.GetCurrentMediaType(stream).map_err(error)?;
                if video {
                    layout = Layout::changed(&ty, (width, height), source.bottom_up)?;
                } else if ty.GetGUID(&MF_MT_SUBTYPE).map_err(error)? != MFAudioFormat_AAC {
                    return Err("Медиаформат изменился во время записи.".into());
                }
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                if video {
                    video_done = true
                } else {
                    audio_done = true
                }
                if video_done && audio_done {
                    break;
                }
                reader.SetStreamSelection(stream, false).map_err(error)?;
                continue;
            }
            let target = if video { video_out } else { audio_out };
            // MP4 readers can report a non-zero decode preroll for H.264
            // B-frames. Rebase each captured track once and keep its cadence.
            let origin = &mut origins[usize::from(video)];
            if sample.is_some() {
                origin.get_or_insert(time);
            }
            let time = time.saturating_sub(origin.unwrap_or(time)).max(0);
            if flags & MF_SOURCE_READERF_STREAMTICK.0 as u32 != 0 {
                writer.SendStreamTick(target, time.max(0)).map_err(error)?;
            }
            let Some(sample) = sample else { continue };
            let sample = if video {
                let b = sample.ConvertToContiguousBuffer().map_err(error)?;
                let dest = MFCreateMemoryBuffer((side * side * 4) as u32).map_err(error)?;
                let (mut data, mut len) = (std::ptr::null_mut(), 0u32);
                b.Lock(&mut data, None, Some(&mut len)).map_err(error)?;
                let (mut out, mut max) = (std::ptr::null_mut(), 0u32);
                if let Err(e) = dest.Lock(&mut out, Some(&mut max), None) {
                    let _ = b.Unlock();
                    return Err(error(e));
                }
                let okay = if !data.is_null()
                    && !out.is_null()
                    && len <= 64 * 1024 * 1024
                    && max >= (side * side * 4) as u32
                {
                    let bytes = std::slice::from_raw_parts(data, len as usize);
                    let dst = std::slice::from_raw_parts_mut(out, (side * side * 4) as usize);
                    crop.apply(bytes, layout, dst)
                } else {
                    false
                };
                let a = dest.Unlock();
                let bresult = b.Unlock();
                a.map_err(error)?;
                bresult.map_err(error)?;
                if !okay {
                    return Err("Не удалось закрыть пиксели вне круга.".into());
                }
                dest.SetCurrentLength((side * side * 4) as u32)
                    .map_err(error)?;
                let output_sample = MFCreateSample().map_err(error)?;
                output_sample.AddBuffer(&dest).map_err(error)?;
                if let Ok(dur) = sample.GetSampleDuration() {
                    output_sample.SetSampleDuration(dur.max(1)).map_err(error)?;
                } else {
                    let nominal = (10_000_000u64 * (rate as u32 as u64) / (rate >> 32)).max(1);
                    output_sample
                        .SetSampleDuration(nominal as i64)
                        .map_err(error)?;
                }
                video_frames += 1;
                output_sample
            } else {
                audio_frames += 1;
                sample
            };
            sample.SetSampleTime(time.max(0)).map_err(error)?;
            writer.WriteSample(target, &sample).map_err(error)?;
        }
        if !(video_done && audio_done && video_frames > 0 && audio_frames > 0) {
            return Err("Видео/звук не полностью обработаны.".into());
        }
        writer.Finalize().map_err(error)?;
        Ok(true)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn central_crop_does_not_retain_side_pixels() {
        let mut src = vec![0xff; 12 * 8 * 4];
        for row in src.chunks_exact_mut(48) {
            row[..8].fill(7);
            row[40..].fill(7);
        }
        let mut out = vec![0; 8 * 8 * 4];
        assert!(Crop::new(12, 8).apply(
            &src,
            Layout::new((12, 8), (12, 8), 48, None).unwrap(),
            &mut out
        ));
        assert!(!out.contains(&7));
        assert!(out.contains(&255));
        assert_eq!(&out[..4], &[0; 4]);
    }
    #[test]
    fn visible_area_is_required_for_padded_storage() {
        let layout = |pitch, a| Layout::new((480, 270), (480, 272), pitch, a);
        let mut area = [0; 16];
        area[8..12].copy_from_slice(&480u32.to_le_bytes());
        area[12..].copy_from_slice(&270u32.to_le_bytes());
        assert_eq!(layout(1920, Some(area)).unwrap().first, 0);
        assert_eq!(layout(-1920, Some(area)).unwrap().first, 3840);
        assert!(layout(1920, None).is_none());
        assert!(layout(1700, Some(area)).is_none());
        area[6] = 3;
        assert!(layout(1920, Some(area)).is_none());
        area[6] = 0;
        area[0] = 1;
        assert!(layout(1920, Some(area)).is_none());
    }
    #[test]
    fn hd_uses_the_full_visible_square() {
        let mut input = vec![0; 1280 * 720 * 4];
        for row in input.chunks_exact_mut(1280 * 4).take(30) {
            row.fill(255);
        }
        let mut out = vec![0; 640 * 640 * 4];
        let layout = Layout::new((1280, 720), (1280, 720), 5120, None).unwrap();
        let crop = Crop::new(1280, 720);
        assert!(crop.apply(&input, layout, &mut out));
        assert_eq!(out[(10 * 640 + 320) * 4], 255);
        assert_eq!(out[(40 * 640 + 320) * 4], 0);
        assert_eq!(out[10 * 640 * 4], 0);
        assert!(!crop.apply(&input[..200], layout, &mut out));
    }
    #[test]
    fn black_corners_and_padding() {
        let mut bytes = vec![0xff; 40 * 8];
        assert!(mask_pixels(&mut bytes, 8, 40));
        assert_eq!(&bytes[..4], &[0; 4]);
        assert_eq!(&bytes[4 * 40 + 4 * 4..4 * 40 + 5 * 4], &[255; 4]);
        assert_eq!(&bytes[32..40], &[0; 8]);
        assert!(!mask_pixels(&mut bytes, 640, 8));
    }
}
