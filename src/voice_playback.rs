//! One short ordinary voice note per inline player. Keep only the original
//! PCM between rate changes. Longer files use the existing bounded file path.
use super::{
    add, base, local_input, lock_local, playback_destination, playback_input, playback_to_disk,
    run, Locked, PlaybackJob, Temporary, PLAYBACK_AUDIO_CAP,
};
use crate::{
    audio_speed::{self, Rate},
    media_input,
};
use std::{
    io::{BufWriter, Cursor, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
    time::Duration,
};

const MAX_SECONDS: f64 = 60.0;
// 48 kHz mono PCM16, with room for container headers and codec padding.
const MAX_PCM: usize = 6 * 1024 * 1024;

#[derive(Clone)]
pub(crate) struct Cache(Arc<Vec<u8>>);

pub(crate) enum Source {
    Voice(Option<Cache>),
    Disk,
}

pub(crate) enum Output {
    Memory {
        original: Cache,
        playable: Arc<Vec<u8>>,
    },
    File(Arc<Temporary>),
}

fn decode(file: &Locked, format: &str, seconds: Option<f64>, cancel: &AtomicBool) -> Option<Cache> {
    if seconds.is_some_and(|s| s > MAX_SECONDS) {
        return None;
    }
    let mut args = base("error", "file,pipe");
    add(&mut args, &["-xerror"]);
    local_input(&mut args, file, format)?;
    add(
        &mut args,
        &[
            "-map",
            "0:a:0",
            "-vn",
            "-sn",
            "-dn",
            "-map_metadata",
            "-1",
            "-map_chapters",
            "-1",
            "-c:a",
            "pcm_s16le",
            "-ar",
            "48000",
            "-ac",
            "1",
            "-f",
            "wav",
            "pipe:1",
        ],
    );
    let mut pcm = run(
        &args,
        None,
        MAX_PCM,
        Duration::from_secs(30),
        512 * 1024 * 1024,
        &|| cancel.load(Ordering::Acquire),
        None,
    )
    .ok()?
    .stdout;
    // The pinned codec writes sentinel lengths to a non-seekable pipe.
    // Only fix a complete, successful and size-bounded decode.
    super::patch_secret_wav(&mut pcm)?;
    let duration = media_input::wav_seconds(&mut Cursor::new(&pcm), pcm.len() as u64)?;
    if seconds.is_some_and(|s| (duration - s).abs() > (s * 0.02).clamp(0.35, 2.0)) {
        return None;
    }
    pcm.shrink_to_fit();
    Some(Cache(Arc::new(pcm)))
}

fn render(original: Cache, rate: Rate, cancel: &AtomicBool) -> Result<Output, String> {
    if cancel.load(Ordering::Acquire) {
        return Err("Отменено.".into());
    }
    let playable = if rate == Rate::Normal {
        Arc::clone(&original.0)
    } else {
        // A 0.5x note is at most twice as long as the input. Reserve once.
        let capacity = (original.0.len() * 2).div_ceil(rate.units() as usize) + 44;
        let mut bytes = Vec::with_capacity(capacity);
        audio_speed::stretch(
            &mut Cursor::new(original.0.as_slice()),
            &mut bytes,
            rate,
            || cancel.load(Ordering::Acquire),
        )
        .map_err(|e| format!("Обработка скорости: {e}"))?;
        Arc::new(bytes)
    };
    Ok(Output::Memory { original, playable })
}

fn prepare(path: &str, rate: Rate, source: Source, cancel: &AtomicBool) -> Result<Output, String> {
    if let Source::Voice(Some(pcm)) = source {
        return render(pcm, rate, cancel);
    }
    let (file, format, probe) = playback_input(path, false, cancel)?;
    if matches!(source, Source::Voice(None)) {
        if let Some(pcm) = decode(&file, format, probe.seconds, cancel) {
            return render(pcm, rate, cancel);
        }
    }
    let pcm = playback_to_disk(&file, format, probe, false, cancel)?;
    if rate == Rate::Normal {
        return Ok(Output::File(pcm));
    }
    let dest = playback_destination(false)?;
    let _locks = crate::tgs_worker::lock_dirs(dest.0.parent().ok_or("Недоступная папка")?)
        .ok_or("Временная папка недоступна")?;
    let src = lock_local(&pcm.0, PLAYBACK_AUDIO_CAP).ok_or("PCM недоступен")?;
    let output = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&dest.0)
        .map_err(|e| e.to_string())?;
    let mut out = BufWriter::new(output);
    audio_speed::stretch(&mut &src._file, &mut out, rate, || {
        cancel.load(Ordering::Acquire)
    })
    .map_err(|e| format!("Обработка скорости: {e}"))?;
    out.flush().map_err(|e| e.to_string())?;
    if cancel.load(Ordering::Acquire) {
        return Err("Отменено.".into());
    }
    Ok(Output::File(dest))
}

pub(crate) fn start(
    path: String,
    rate: Rate,
    ordinary: bool,
    source: Source,
) -> Result<PlaybackJob<Output>, String> {
    if !ordinary {
        return Err("Изменение скорости защищённого медиа запрещено.".into());
    }
    let (tx, recv) = mpsc::sync_channel(1);
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = Arc::clone(&cancel);
    thread::Builder::new()
        .name("Hadal voice playback".into())
        .spawn(move || {
            let _ = tx.send(prepare(&path, rate, source, &stop));
        })
        .map_err(|_| "Не удалось запустить обработку скорости.")?;
    Ok(PlaybackJob { cancel, recv })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn silence() -> Vec<u8> {
        let mut wav = b"RIFF\xff\xff\xff\xffWAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        wav.extend(48000_u32.to_le_bytes());
        wav.extend(96000_u32.to_le_bytes());
        wav.extend(b"\x02\0\x10\0data\xff\xff\xff\xff");
        wav.resize(44 + 9600, 0);
        super::super::patch_secret_wav(&mut wav).unwrap();
        wav
    }

    #[test]
    fn voice_rate_changes_reuse_pcm_without_a_source_file() {
        let original = Cache(Arc::new(silence()));
        for rate in Rate::ALL {
            let source = Source::Voice(Some(original.clone()));
            let output = prepare("", rate, source, &AtomicBool::new(false)).unwrap();
            let Output::Memory {
                original: cached,
                playable,
            } = output
            else {
                panic!()
            };
            assert!(Arc::ptr_eq(&cached.0, &original.0));
            assert_eq!(Arc::ptr_eq(&original.0, &playable), rate == Rate::Normal);
            let length = media_input::wav_seconds(
                &mut Cursor::new(playable.as_slice()),
                playable.len() as u64,
            )
            .unwrap();
            assert!((length * rate.factor() - 0.1).abs() < 0.0001);
        }
        assert!(render(original, Rate::Normal, &AtomicBool::new(true)).is_err());
        assert!(start(String::new(), Rate::Normal, false, Source::Voice(None)).is_err());
    }

    #[test]
    #[ignore = "requires the bundled ffmpeg.exe alongside the test executable"]
    fn native_short_voice_uses_memory() {
        let tmp = playback_destination(false).unwrap();
        std::fs::write(&tmp.0, silence()).unwrap();
        let output = prepare(
            tmp.0.to_str().unwrap(),
            Rate::Normal,
            Source::Voice(None),
            &AtomicBool::new(false),
        )
        .unwrap();
        let Output::Memory { playable, .. } = output else {
            panic!("unexpected disk fallback")
        };
        assert!(playable.len() < MAX_PCM);
    }

    #[test]
    #[ignore = "requires Windows Media Foundation and an audio output"]
    fn native_wav_stream_plays_silence() {
        use std::{
            ptr::{null, null_mut},
            time::Instant,
        };
        use windows::Win32::System::Com::{
            CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
        };
        use windows_sys::{core::w, Win32::UI::WindowsAndMessaging::*};
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let window = CreateWindowExW(
                0,
                w!("STATIC"),
                null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            assert!(!window.is_null());
            let mut wav = silence();
            wav.resize(44 + 96000, 0);
            super::super::patch_secret_wav(&mut wav).unwrap();
            let player = crate::player::Player::open_wav(window, &wav).unwrap();
            drop(wav);
            let start = Instant::now();
            let mut playing = false;
            while start.elapsed() < Duration::from_secs(5) {
                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let (at, length) = player.time();
                if player.playing() && at > 0. && (length - 1.).abs() < 0.01 {
                    playing = true;
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            drop(player);
            DestroyWindow(window);
            CoUninitialize();
            assert!(playing, "no position updates for an in-memory WAV");
        }
    }
}
