//! Device commands and acknowledgement are separate from the latest preview.
//! A slow UI cannot queue seconds of stale frames or block capture/cancel.
use super::{devices::Choice, video, voice, Info, Kind, Temporary, Upload};
use crate::clip_frame::Sample;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, Sender, SyncSender},
    Arc, Mutex,
};
use std::time::Duration;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

#[derive(Debug, Clone, Copy)]
pub(super) enum Command {
    Pause,
    Resume,
    Stop,
    Cancel,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Record(Kind),
    Camera,
    Meter,
}
pub(super) enum Event {
    Started,
    Paused(bool),
    Processing,
    Poster(Sample),
    Ready(Upload),
    Error(String),
    Cancelled,
}

pub(super) struct Snapshot {
    pub frame: Option<Sample>,
    pub peaks: [u8; 96],
    pub length: usize,
    pub elapsed: f64,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            frame: None,
            peaks: [0; 96],
            length: 0,
            elapsed: 0.0,
        }
    }
}
#[derive(Default)]
struct Shared {
    cancelled: AtomicBool,
    preview: Mutex<Snapshot>,
}
pub(super) struct Session {
    pub serial: u64,
    shared: Arc<Shared>,
    commands: Receiver<Command>,
    events: Sender<Event>,
}
impl Session {
    pub fn cancelled(&self) -> bool {
        self.shared.cancelled.load(Ordering::Acquire)
    }
    pub fn notify(&self, event: Event) -> Result<(), String> {
        self.events
            .send(event)
            .map_err(|_| "Запись закрыта.".into())
    }
    pub fn next(&self, delay: Duration) -> Option<Command> {
        if self.cancelled() {
            return Some(Command::Cancel);
        }
        match self.commands.recv_timeout(delay) {
            Ok(cmd) => Some(cmd),
            Err(mpsc::RecvTimeoutError::Disconnected) => Some(Command::Cancel),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
        }
    }
    pub fn level(&self, peak: u8, at: f64) {
        if let Ok(mut s) = self.shared.preview.lock() {
            if s.length == s.peaks.len() {
                s.peaks.rotate_left(1);
                s.length -= 1
            }
            let i = s.length;
            s.peaks[i] = peak;
            s.length += 1;
            s.elapsed = at;
        }
    }
    pub fn frame(&self, frame: Option<Sample>, at: f64) {
        if let Ok(mut s) = self.shared.preview.lock() {
            if frame.is_some() {
                s.frame = frame
            }
            s.elapsed = at;
        }
    }
}

pub(super) struct Apartment;
impl Apartment {
    pub fn enter() -> Result<Self, String> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
            .map_err(|_| "Служба записи Windows недоступна.")?;
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            RoUninitialize();
        }
    }
}
pub(super) struct Capture {
    shared: Arc<Shared>,
    pub commands: SyncSender<Command>,
    pub events: Receiver<Event>,
}
impl Drop for Capture {
    fn drop(&mut self) {
        self.shared.cancelled.store(true, Ordering::Release);
        let _ = self.commands.try_send(Command::Cancel);
    }
}
impl Capture {
    pub fn cancel(&self) {
        self.shared.cancelled.store(true, Ordering::Release);
        let _ = self.commands.try_send(Command::Cancel);
    }
    pub fn channel(serial: u64) -> (Self, Session) {
        let (commands, rx) = mpsc::sync_channel(4);
        let (tx, events) = mpsc::channel();
        let shared = Arc::new(Shared::default());
        let session = Session {
            serial,
            shared: shared.clone(),
            commands: rx,
            events: tx,
        };
        (
            Self {
                shared,
                commands,
                events,
            },
            session,
        )
    }
    pub fn start(&self, session: Session, mode: Mode, choice: Choice) -> Result<(), String> {
        std::thread::Builder::new()
            .name("hadal-capture".into())
            .stack_size(6 * 1024 * 1024)
            .spawn(move || {
                let result = (|| {
                    let _apartment = Apartment::enter()?;
                    // A preview can still be releasing an exclusive device on its
                    // worker. Serialize that handoff, never the main UI thread.
                    static DEVICE: Mutex<()> = Mutex::new(());
                    let started = std::time::Instant::now();
                    let _lease = loop {
                        if session.cancelled() {
                            return Ok(None);
                        }
                        match DEVICE.try_lock() {
                            Ok(lock) => break lock,
                            Err(std::sync::TryLockError::Poisoned(p)) => break p.into_inner(),
                            Err(_) if started.elapsed() > Duration::from_secs(6) => {
                                return Err("Устройство ещё занято. Повтори попытку.".into())
                            }
                            Err(_) => std::thread::sleep(Duration::from_millis(12)),
                        }
                    };
                    match mode {
                        Mode::Meter => voice::meter(&session, &choice.mic),
                        Mode::Record(Kind::Voice) => voice::record(&session, &choice.mic),
                        Mode::Record(kind @ (Kind::Video | Kind::VideoNote)) => {
                            video::record(&session, kind, &choice)
                        }
                        Mode::Camera => video::preview(&session, &choice.camera),
                        _ => Err("Этот режим записи недоступен.".into()),
                    }
                })();
                let _ = session.notify(match result {
                    Ok(Some(file)) => Event::Ready(file),
                    Ok(None) => Event::Cancelled,
                    Err(e) => Event::Error(e),
                });
            })
            .map(|_| ())
            .map_err(|_| "Не удалось запустить запись.".into())
    }
    pub fn sample(&self, mut visit: impl FnMut(&mut Snapshot)) {
        if let Ok(mut s) = self.shared.preview.try_lock() {
            visit(&mut s)
        }
    }
}

pub(super) fn make_temp(kind: Kind) -> Result<Arc<Temporary>, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("Hadal-record-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&dir).map_err(|_| "Не удалось создать временную папку записи.")?;
    let ext = if kind == Kind::Voice { "ogg" } else { "mp4" };
    let temp = Arc::new(Temporary(dir.join(format!("Hadal-{stamp}.{ext}"))));
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp.0)
        .map_err(|_| "Не удалось создать временный файл записи.")?;
    Ok(temp)
}
pub(super) fn upload(kind: Kind, temp: Arc<Temporary>, info: Info) -> Result<Upload, String> {
    let path = temp
        .0
        .to_str()
        .ok_or("Недопустимый путь записи.")?
        .to_owned();
    let name = temp
        .0
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let lock = crate::file_tools::LockedFile::capture_temp(&path, temp.clone())?;
    Ok(Upload {
        path,
        name,
        photo: true,
        can_photo: true,
        kind,
        info,
        spoiler: false,
        strip_metadata: false,
        conversion: None,
        caption: None,
        temp: Some(temp),
        recent_lock: Some(lock),
        recent_digest: None,
    })
}
