//! Single-pass H.264 + AAC. The PCM clock is the only time base; pausing
//! never adds a gap to either stream. Video notes are masked before encoding.
use super::{source::attributes, voice::HZ};
use crate::{
    mf_lazy::{MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample, MFCreateSinkWriterFromURL},
    video_circle::Crop,
};
use windows::{
    core::{Result, HSTRING},
    Win32::Media::MediaFoundation::*,
};

const TICKS: u64 = 10_000_000;
pub(super) const FPS: u64 = 30;

fn video_type(w: usize, h: usize, encoded: bool, round: bool) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(
            &MF_MT_SUBTYPE,
            if encoded {
                &MFVideoFormat_H264
            } else {
                &MFVideoFormat_RGB32
            },
        )?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64)?;
        t.SetUINT64(&MF_MT_FRAME_RATE, (FPS << 32) | 1)?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)?;
        if encoded {
            t.SetUINT32(
                &MF_MT_AVG_BITRATE,
                if round { 1_200_000 } else { 2_400_000 },
            )?;
        } else {
            t.SetUINT32(&MF_MT_DEFAULT_STRIDE, (w * 4) as u32)?;
            t.SetUINT32(&MF_MT_FIXED_SIZE_SAMPLES, 1)?;
            t.SetUINT32(&MF_MT_SAMPLE_SIZE, (w * h * 4) as u32)?;
            t.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
        }
        Ok(t)
    }
}
fn audio_type(encoded: bool) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(
            &MF_MT_SUBTYPE,
            if encoded {
                &MFAudioFormat_AAC
            } else {
                &MFAudioFormat_PCM
            },
        )?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 1)?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, HZ as u32)?;
        t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        if encoded {
            t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 12_000)?;
            t.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
        } else {
            t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, (HZ * 2) as u32)?;
            t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 2)?;
            t.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
        }
        Ok(t)
    }
}
fn sample(data: &[u8], start: u64, duration: u64) -> Result<IMFSample> {
    unsafe {
        let length =
            u32::try_from(data.len()).map_err(|_| windows::Win32::Foundation::E_INVALIDARG)?;
        let b = MFCreateMemoryBuffer(length)?;
        let mut bytes = std::ptr::null_mut();
        let mut cap = 0;
        b.Lock(&mut bytes, Some(&mut cap), None)?;
        if bytes.is_null() || cap < length {
            let _ = b.Unlock();
            return Err(windows::Win32::Foundation::E_POINTER.into());
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), bytes, data.len());
        b.Unlock()?;
        b.SetCurrentLength(length)?;
        let s = MFCreateSample()?;
        s.AddBuffer(&b)?;
        s.SetSampleTime(start as i64)?;
        s.SetSampleDuration(duration.max(1) as i64)?;
        Ok(s)
    }
}

pub(super) struct Encoder {
    writer: IMFSinkWriter,
    video: u32,
    audio: u32,
    source: (usize, usize),
    crop: Option<Crop>,
    masked: Vec<u8>,
    pub size: (usize, usize),
    frames: u64,
    pub samples: usize,
    last_video: usize,
}

impl Encoder {
    pub fn new(path: &str, width: usize, height: usize, round: bool) -> Result<Self> {
        if !(16..=1280).contains(&width)
            || !(16..=1280).contains(&height)
            || (width | height) & 1 != 0
        {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        let crop = round.then(|| Crop::new(width, height));
        let size = crop
            .as_ref()
            .map_or((width, height), |c| (c.side(), c.side()));
        let masked = if round {
            vec![0; size.0 * size.1 * 4]
        } else {
            Vec::new()
        };
        unsafe {
            let attrs = attributes(1)?;
            attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
            let writer =
                MFCreateSinkWriterFromURL(&HSTRING::from(path), None::<&IMFByteStream>, &attrs)?;
            let video = writer.AddStream(&video_type(size.0, size.1, true, round)?)?;
            let audio = writer.AddStream(&audio_type(true)?)?;
            writer.SetInputMediaType(
                video,
                &video_type(size.0, size.1, false, round)?,
                None::<&IMFAttributes>,
            )?;
            writer.SetInputMediaType(audio, &audio_type(false)?, None::<&IMFAttributes>)?;
            writer.BeginWriting()?;
            Ok(Self {
                writer,
                video,
                audio,
                source: (width, height),
                crop,
                masked,
                size,
                frames: 0,
                samples: 0,
                last_video: 0,
            })
        }
    }
    pub fn elapsed(&self) -> f64 {
        self.samples as f64 / HZ as f64
    }
    fn timestamp(samples: usize) -> u64 {
        samples as u64 * TICKS / HZ as u64
    }
    pub fn sound(&mut self, pcm: &[i16]) -> Result<()> {
        if pcm.is_empty() {
            return Ok(());
        }
        let at = Self::timestamp(self.samples);
        let count = self.samples + pcm.len();
        let duration = Self::timestamp(count) - at;
        // The Windows PCM input negotiated above is 16-bit little endian.
        let data = unsafe {
            std::slice::from_raw_parts(pcm.as_ptr().cast::<u8>(), std::mem::size_of_val(pcm))
        };
        unsafe {
            self.writer
                .WriteSample(self.audio, &sample(data, at, duration)?)?;
        }
        self.samples = count;
        Ok(())
    }
    pub fn picture(&mut self, pixels: &[u8]) -> Result<bool> {
        // Coalesce bursts from high-frequency webcams. Each output frame
        // keeps the corresponding audio timestamp even on slower cameras.
        let n = self.samples as u64 * FPS / HZ as u64;
        if self.frames > 0 && n <= self.last_video as u64 * FPS / HZ as u64 {
            return Ok(false);
        }
        let (w, h) = self.source;
        if pixels.len() != w * h * 4 {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        let data = if let Some(crop) = self.crop.as_ref() {
            if !crop.frame(w, h, pixels, &mut self.masked) {
                return Err(windows::Win32::Foundation::E_INVALIDARG.into());
            }
            self.masked.as_slice()
        } else {
            pixels
        };
        let at = Self::timestamp(self.samples);
        unsafe {
            self.writer
                .WriteSample(self.video, &sample(data, at, TICKS / FPS)?)?;
        }
        self.frames += 1;
        self.last_video = self.samples;
        Ok(true)
    }
    pub fn finish(self) -> std::result::Result<(usize, usize), String> {
        if self.frames < 2 || self.samples < HZ / 3 {
            return Err("Слишком короткая запись. Запиши ещё раз.".into());
        }
        if self.samples.saturating_sub(self.last_video) > HZ * 2 {
            return Err("Камера перестала передавать изображение.".into());
        }
        unsafe { self.writer.Finalize() }
            .map_err(|e| format!("Не удалось сохранить видео ({:08X}).", e.code().0))?;
        Ok(self.size)
    }
}
