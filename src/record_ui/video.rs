//! Camera preview and recording share one native reader. No StorageFile,
//! second camera stream, or unmasked recording is needed for video notes.
use super::{
    devices::Choice,
    encoder::Encoder,
    source::{Camera, Foundation},
    voice::{Microphone, HZ},
    Command, Event, Session, Upload,
};
use crate::{
    clip_frame::Sample,
    media_input::{self, Kind},
};
use std::time::{Duration, Instant};

const LOST: &str = "Камера перестала передавать изображение.";
const INVALID: &str = "Не удалось проверить видео. Запиши ещё раз.";
const NO_MIC: &str = "Микрофон не передаёт звук. Проверь подключение.";
const CONNECT: Duration = Duration::from_secs(8);
const STALL: Duration = Duration::from_secs(3);

fn limit(kind: Kind) -> usize {
    // Leave room for the last camera frame and encoder padding.
    let seconds = if kind == Kind::VideoNote {
        60
    } else {
        super::VIDEO_SECONDS
    };
    (seconds as usize) * HZ - HZ / 4
}
fn display(camera: &Camera, pixels: Vec<u8>) -> Option<Sample> {
    let f = camera.format;
    Sample::new(f.width as u32, f.height as u32, pixels)
}
pub(super) fn preview(s: &Session, id: &str) -> Result<Option<Upload>, String> {
    let _mf = Foundation::start()?;
    if s.cancelled() {
        return Ok(None);
    }
    let mut camera = Camera::open(id)?;
    let start = Instant::now();
    let mut last = None;
    while !s.cancelled() {
        let mut delay = Duration::from_millis(8);
        if let Some(frame) = camera.poll()? {
            if last.is_none() {
                s.notify(Event::Started)?;
            }
            last = Some(Instant::now());
            s.frame(display(&camera, frame), start.elapsed().as_secs_f64());
            // The settings pane needs a preview, not a full-rate movie.
            delay = Duration::from_millis(62);
        } else if last.map_or(start.elapsed() > CONNECT, |at: Instant| {
            at.elapsed() > STALL
        }) {
            return Err(LOST.into());
        }
        if s.next(delay).is_some() {
            break;
        }
    }
    Ok(None)
}
fn writing(e: windows::core::Error) -> String {
    format!("Не удалось записать MP4 ({:08X}).", e.code().0)
}
pub(super) fn record(s: &Session, kind: Kind, choice: &Choice) -> Result<Option<Upload>, String> {
    let _mf = Foundation::start()?;
    if s.cancelled() {
        return Ok(None);
    }
    let mut camera = Camera::open(&choice.camera)?;
    let start = Instant::now();
    // Display the first frame before the clock runs. A stalled or denied
    // camera must not start a hidden audio-only recording.
    let first = loop {
        if s.cancelled() {
            return Ok(None);
        }
        if let Some(frame) = camera.poll()? {
            break frame;
        }
        if start.elapsed() > CONNECT {
            return Err(LOST.into());
        }
        if s.next(Duration::from_millis(8)).is_some() {
            return Ok(None);
        }
    };
    let f = camera.format;
    let round = kind == Kind::VideoNote;
    let mic = Microphone::open(&choice.mic)?;
    if s.cancelled() {
        return Ok(None);
    }
    let temp = super::make_temp(kind)?;
    let path = temp.0.to_str().ok_or(INVALID)?;
    let mut encoder = Encoder::new(path, f.width, f.height, round).map_err(writing)?;
    encoder.picture(&first).map_err(writing)?;
    s.frame(display(&camera, first), 0.);
    if s.cancelled() {
        return Ok(None);
    }
    mic.start()?;
    s.notify(Event::Started)?;
    let mut video_at = Instant::now();
    let mut audio_at = video_at;
    let mut paused = false;
    let mut discard = false;
    let mut pcm = Vec::with_capacity(HZ / 50);
    let until = limit(kind);
    loop {
        let wait = Duration::from_millis(if paused { 200 } else { 6 });
        match s.next(wait) {
            Some(Command::Cancel) => return Ok(None),
            Some(Command::Stop) => break,
            Some(Command::Pause) if !paused => {
                mic.pause()?;
                paused = true;
                s.notify(Event::Paused(true))?;
            }
            Some(Command::Resume) if paused => {
                mic.start()?;
                paused = false;
                // At most one read was outstanding when paused.
                discard = true;
                video_at = Instant::now();
                audio_at = video_at;
                s.notify(Event::Paused(false))?;
            }
            _ => {}
        }
        if paused {
            continue;
        }
        for _ in 0..16 {
            if s.cancelled() {
                return Ok(None);
            }
            if !mic.read(&mut pcm)? {
                break;
            }
            audio_at = Instant::now();
            let n = pcm.len().min(until - encoder.samples);
            encoder.sound(&pcm[..n]).map_err(writing)?;
            if encoder.samples == until {
                break;
            }
        }
        if audio_at.elapsed() > STALL {
            return Err(NO_MIC.into());
        }
        if let Some(pixels) = camera.poll()? {
            video_at = Instant::now();
            if !std::mem::take(&mut discard) && encoder.picture(&pixels).map_err(writing)? {
                s.frame(display(&camera, pixels), encoder.elapsed());
            }
        }
        if video_at.elapsed() > STALL {
            return Err(LOST.into());
        }
        if encoder.samples == until {
            break;
        }
    }
    drop(mic);
    drop(camera);
    if s.cancelled() {
        return Ok(None);
    }
    s.notify(Event::Processing)?;
    let expected = encoder.elapsed();
    let size = encoder.finish()?;
    if s.cancelled() {
        return Ok(None);
    }
    finish(s, kind, temp, size, expected)
}

fn finish(
    s: &Session,
    kind: Kind,
    temp: std::sync::Arc<super::Temporary>,
    size: (usize, usize),
    seconds: f64,
) -> Result<Option<Upload>, String> {
    let info = validated(temp.0.to_str().ok_or(INVALID)?, kind == Kind::VideoNote)?;
    if (info.width as usize, info.height as usize) != size
        || (kind == Kind::VideoNote && (info.width != info.height || info.width > 640))
        || info.duration.abs_diff(seconds.ceil() as i32) > 1
    {
        return Err(INVALID.into());
    }
    ready(s, kind, temp, info)
}

fn ready(
    s: &Session,
    kind: Kind,
    temp: std::sync::Arc<super::Temporary>,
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
    fn capture_limits_include_encoder_padding() {
        assert_eq!(limit(Kind::VideoNote) / HZ, 59);
        assert_eq!(limit(Kind::Video) / HZ, 299);
    }

    pub(super) fn synthetic(kind: Kind) -> Upload {
        let _apartment = super::super::capture::Apartment::enter().unwrap();
        let _mf = Foundation::start().unwrap();
        let (handle, s) = super::super::capture::Capture::channel(10);
        let temp = super::super::make_temp(kind).unwrap();
        let mut writer =
            Encoder::new(temp.0.to_str().unwrap(), 480, 270, kind == Kind::VideoNote).unwrap();
        let mut frame = vec![0; 480 * 270 * 4];
        // Red above the center, blue below. Green columns must disappear
        // completely from the square video note.
        for (i, p) in frame.chunks_exact_mut(4).enumerate() {
            p.copy_from_slice(if !(105..375).contains(&(i % 480)) {
                &[0, 255, 0, 0]
            } else if i / 480 < 135 {
                &[0, 0, 255, 0]
            } else {
                &[255, 0, 0, 0]
            });
        }
        for i in 0..36 {
            assert!(writer.picture(&frame).unwrap());
            let pcm =
                std::array::from_fn::<i16, 1600, _>(|n| (((i * 1600 + n) % 96) as i16 - 48) * 110);
            writer.sound(&pcm).unwrap();
        }
        let seconds = writer.elapsed();
        let size = writer.finish().unwrap();
        let file = finish(&s, kind, temp, size, seconds).unwrap().unwrap();
        assert_eq!(file.info.duration, 2);
        file.verify_bytes().unwrap();
        assert!(matches!(handle.events.try_recv(), Ok(Event::Poster(_))));
        let (w, h, d) = crate::video_circle::poster(&file.path).unwrap();
        let at = |x: usize, y: usize| &d[(y * w as usize + x) * 4..][..3];
        let top = at(w as usize / 2, h as usize / 4);
        let bottom = at(w as usize / 2, h as usize * 3 / 4);
        assert!(
            top[2] > 180 && bottom[0] > 180,
            "encoder orientation {top:?} {bottom:?}"
        );
        if kind == Kind::VideoNote {
            assert_eq!((w, h), (270, 270));
            assert!(at(0, 0).iter().all(|v| *v < 24));
            assert!(at(35, 135)[1] < 36);
        } else {
            assert_eq!((w, h), (480, 270));
            assert!(at(4, 135)[1] > 180);
        }
        file
    }
    #[test]
    #[ignore = "Media Foundation encoder, synthetic graphics and local PCM only"]
    fn native_video_encoder_clock_and_orientation() {
        let _ = synthetic(Kind::Video);
    }
}
#[cfg(test)]
pub(super) fn synthetic_round() -> Upload {
    tests::synthetic(Kind::VideoNote)
}
