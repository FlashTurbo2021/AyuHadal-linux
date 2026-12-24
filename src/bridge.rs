//! One authenticated connection per GUI request. Only the GUI decides what is allowed.
use serde_json::Value;
use std::{
    ffi::OsString,
    mem::{size_of, zeroed},
    os::windows::{
        ffi::OsStringExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::PathBuf,
    ptr::{null, null_mut},
    sync::{
        mpsc::{self, Receiver, SyncSender},
        Arc, Weak,
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::*, *},
    Storage::FileSystem::*,
    System::{Pipes::*, Threading::*, IO::*},
    UI::WindowsAndMessaging::PostMessageW,
};

const LIMIT: usize = 64 * 1024;
const IO_MS: u32 = 1500;
const GUI_MS: u32 = 39_000;
const OFFLINE: &str = "Канал Hadal недоступен. Проверьте, что окно открыто и MCP включён.";
const UNKNOWN: &str = "Ответ Hadal не получен. Не повторяйте действие автоматически.";
const REJECTED: &str = "Проверка локального процесса Hadal не пройдена.";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

// All callers transfer ownership of a fresh kernel handle, never a pseudo-handle.
unsafe fn own(h: HANDLE) -> Option<OwnedHandle> {
    (!h.is_null() && h != INVALID_HANDLE_VALUE).then(|| OwnedHandle::from_raw_handle(h))
}

#[derive(PartialEq)]
struct Identity {
    logon: String,
    session: u32,
    image: PathBuf,
}

impl Identity {
    fn name(&self) -> Vec<u16> {
        wide(&format!(
            r"\\.\pipe\Hadal.Local.v1.{}.{}",
            self.session, self.logon
        ))
    }

    fn current() -> Result<Self, String> {
        unsafe { Self::of(GetCurrentProcess()) }.ok_or_else(|| REJECTED.into())
    }

    unsafe fn of(process: HANDLE) -> Option<Self> {
        let mut token = null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let token = own(token)?;
        let mut session = 0u32;
        let mut size = 0;
        // TokenLogonSid identifies this user's logon, including run-as logons.
        // The aligned buffer holds TOKEN_GROUPS with its one embedded SID.
        let mut buf = [0usize; 64];
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenSessionId,
            (&mut session as *mut u32).cast(),
            4,
            &mut size,
        ) == 0
            || GetTokenInformation(
                token.as_raw_handle(),
                TokenLogonSid,
                buf.as_mut_ptr().cast(),
                size_of::<[usize; 64]>() as u32,
                &mut size,
            ) == 0
        {
            return None;
        }
        let groups = &*buf.as_ptr().cast::<TOKEN_GROUPS>();
        let mut sid = null_mut();
        if groups.GroupCount != 1 || ConvertSidToStringSidW(groups.Groups[0].Sid, &mut sid) == 0 {
            return None;
        }
        let mut n = 0;
        while *sid.add(n) != 0 {
            n += 1;
        }
        let logon = String::from_utf16(std::slice::from_raw_parts(sid, n));
        LocalFree(sid.cast());

        let mut path = vec![0u16; 32768];
        let mut len = path.len() as u32;
        if QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, path.as_mut_ptr(), &mut len) == 0
            || len == 0
        {
            return None;
        }
        let image = std::fs::canonicalize(OsString::from_wide(&path[..len as usize])).ok()?;
        Some(Self {
            logon: logon.ok()?,
            session,
            image,
        })
    }

    // Keep the process object alive while this connection is in use.
    fn peer(&self, pipe: HANDLE, server_end: bool) -> Option<OwnedHandle> {
        unsafe {
            let mut pid = 0;
            let ok = if server_end {
                GetNamedPipeClientProcessId(pipe, &mut pid)
            } else {
                GetNamedPipeServerProcessId(pipe, &mut pid)
            };
            if ok == 0 || pid == 0 || pid == GetCurrentProcessId() {
                return None;
            }
            let process = own(OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE,
                0,
                pid,
            ))?;
            if Self::of(process.as_raw_handle())? != *self
                || WaitForSingleObject(process.as_raw_handle(), 0) != WAIT_TIMEOUT
            {
                return None;
            }
            Some(process)
        }
    }

    fn create(&self) -> Option<OwnedHandle> {
        // Only this logon. No FILE_CREATE_PIPE_INSTANCE access for clients.
        let acl = wide(&format!("D:P(A;;0x{:X};;;{})", CLIENT_RIGHTS, self.logon));
        unsafe {
            let mut sd = null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                acl.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                null_mut(),
            ) == 0
            {
                return None;
            }
            let sa = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd,
                bInheritHandle: 0,
            };
            let pipe = CreateNamedPipeW(
                self.name().as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                4096,
                4096,
                IO_MS,
                &sa,
            );
            LocalFree(sd);
            own(pipe)
        }
    }
}

// Do not return or free the OVERLAPPED/buffer until Windows has completed the I/O,
// including any cancellation. An idle listener blocks on its event indefinitely.
fn operation(h: HANDLE, ms: u32, start: impl FnOnce(*mut OVERLAPPED) -> BOOL) -> Result<u32, u32> {
    unsafe {
        let event = own(CreateEventW(null(), 1, 0, null())).ok_or(ERROR_INVALID_HANDLE)?;
        let mut op: OVERLAPPED = zeroed();
        op.hEvent = event.as_raw_handle();
        if start(&mut op) == 0 {
            let error = GetLastError();
            if error != ERROR_IO_PENDING {
                return Err(error);
            }
        }
        let mut bytes = 0;
        if GetOverlappedResultEx(h, &op, &mut bytes, ms, 0) != 0 {
            return Ok(bytes);
        }
        let error = GetLastError();
        CancelIoEx(h, &op);
        GetOverlappedResult(h, &op, &mut bytes, 1);
        Err(error)
    }
}

fn write(h: HANDLE, data: &[u8]) -> Option<()> {
    let len = data.len() as u32;
    let n = operation(h, IO_MS, |op| unsafe {
        WriteFile(h, data.as_ptr(), len, null_mut(), op)
    })
    .ok()?;
    (n == len).then_some(())
}

fn read(h: HANDLE, buf: &mut [u8], ms: u32) -> Option<usize> {
    operation(h, ms, |op| unsafe {
        ReadFile(h, buf.as_mut_ptr(), buf.len() as u32, null_mut(), op)
    })
    .ok()
    .map(|n| n as usize)
}

fn encode(value: &Value) -> Option<Vec<u8>> {
    let mut buf = vec![0; LIMIT];
    let mut out = buf.as_mut_slice();
    serde_json::to_writer(&mut out, value).ok()?;
    let len = LIMIT - out.len();
    buf.truncate(len);
    Some(buf)
}

fn receive(h: HANDLE, ms: u32) -> Option<Value> {
    let mut buf = vec![0; LIMIT];
    let n=read(h,&mut buf,ms);let value=n.and_then(|n|serde_json::from_slice(&buf[..n]).ok());for b in &mut buf{unsafe{std::ptr::write_volatile(b,0)}}value
}

const CLIENT_RIGHTS: u32 = FILE_GENERIC_READ | FILE_WRITE_DATA | FILE_WRITE_ATTRIBUTES;

pub fn request(input: &Value) -> Result<Value, String> {
    let data=SecretBytes(encode(input).ok_or("Запрос превышает 64 КиБ.")?);
    let me = Identity::current()?;
    let name = me.name();
    let open = || unsafe {
        own(CreateFileW(
            name.as_ptr(),
            CLIENT_RIGHTS,
            0,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
            null_mut(),
        ))
    };
    // Only the open may be retried, before writing any data.
    let pipe = open()
        .or_else(|| unsafe {
            if GetLastError() == ERROR_PIPE_BUSY && WaitNamedPipeW(name.as_ptr(), 500) != 0 {
                open()
            } else {
                None
            }
        })
        .ok_or(OFFLINE)?;
    let h = pipe.as_raw_handle();
    let _peer = me.peer(h, false).ok_or(REJECTED)?;
    if unsafe { SetNamedPipeHandleState(h, &PIPE_READMODE_MESSAGE, null(), null()) } == 0 {
        return Err(OFFLINE.into());
    }
    write(h,&data.0).ok_or(UNKNOWN)?;
    let reply = receive(h, GUI_MS + 2 * IO_MS).ok_or(UNKNOWN)?;
    let _ = write(h, &[1]); // receipt, never another action
    Ok(reply)
}

struct SecretBytes(Vec<u8>);
impl Drop for SecretBytes{fn drop(&mut self){for b in &mut self.0{unsafe{std::ptr::write_volatile(b,0)}}}}
struct Connection {
    pipe: Arc<OwnedHandle>,
    peer: OwnedHandle,
}

pub struct Pending {
    pub value: Value,
    origin: Weak<Connection>,
    until: Instant,
    reply: SyncSender<Value>,
}

impl Drop for Pending{fn drop(&mut self){crate::config::clear_value(&mut self.value);}}
impl Pending {
    pub fn expired(&self) -> bool {
        let Some(c) = self.origin.upgrade() else {
            return true;
        };
        let mut queued = 0;
        unsafe {
            WaitForSingleObject(c.peer.as_raw_handle(), 0) != WAIT_TIMEOUT
                || PeekNamedPipe(
                    c.pipe.as_raw_handle(),
                    null_mut(),
                    0,
                    null_mut(),
                    &mut queued,
                    null_mut(),
                ) == 0
                || queued != 0
                || Instant::now() >= self.until
        }
    }

    pub fn respond(self,mut reply:Value){if self.expired(){crate::config::clear_value(&mut reply);return}if let Err(e)=self.reply.try_send(reply){let mut value=match e{mpsc::TrySendError::Full(v)|mpsc::TrySendError::Disconnected(v)=>v};crate::config::clear_value(&mut value);}}
}

fn exchange(
    pipe: &Arc<OwnedHandle>,
    me: &Identity,
    ui: &SyncSender<Pending>,
    hwnd: isize,
    msg: u32,
) -> Option<()> {
    let h = pipe.as_raw_handle();
    let origin = Arc::new(Connection {
        pipe: pipe.clone(),
        peer: me.peer(h, true)?,
    });
    let value = receive(h, IO_MS)?;
    let (reply, result) = mpsc::sync_channel(1);
    let until = Instant::now() + Duration::from_millis(GUI_MS.into());
    ui.try_send(Pending {
        value,
        origin: Arc::downgrade(&origin),
        until,
        reply,
    })
    .ok()?;
    if unsafe { PostMessageW(hwnd as HWND, msg, 0, 0) } == 0 {
        return None;
    }
    let mut answer=result.recv_timeout(until.saturating_duration_since(Instant::now())).ok()?;let encoded=encode(&answer);crate::config::clear_value(&mut answer);let encoded=SecretBytes(encoded?);write(h,&encoded.0)?;
    // DisconnectNamedPipe discards unread bytes. Wait for a bounded receipt
    // instead of an unbounded FlushFileBuffers, then discard any extra data.
    read(h, &mut [0], IO_MS)?;
    Some(())
}

pub fn listen(hwnd: isize, msg: u32) -> Result<Receiver<Pending>, String> {
    if hwnd == 0 {
        return Err(OFFLINE.into());
    }
    let me = Identity::current()?;
    let pipe = Arc::new(me.create().ok_or(OFFLINE)?);
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("Hadal IPC".into())
        .spawn(move || {
            let h = pipe.as_raw_handle();
            loop {
                match operation(h, INFINITE, |op| unsafe { ConnectNamedPipe(h, op) }) {
                    Ok(_) | Err(ERROR_PIPE_CONNECTED) => {
                        let _ = exchange(&pipe, &me, &tx, hwnd, msg);
                    }
                    Err(ERROR_NO_DATA | ERROR_BROKEN_PIPE) => {}
                    Err(_) => break,
                }
                if unsafe { DisconnectNamedPipe(h) } == 0 {
                    break;
                }
            }
        })
        .map_err(|_| OFFLINE.to_owned())?;
    Ok(rx)
}

/// Exercise Pending's normal liveness checks without binding the named pipe.
#[cfg(test)]
pub(crate) fn memory_call(value: Value, dispatch: impl FnOnce(Pending)) -> Value {
    let (reader, _writer, peer) = unsafe {
        let (mut r, mut w) = (null_mut(), null_mut());
        assert_ne!(CreatePipe(&mut r, &mut w, null(), 0), 0);
        (
            own(r).unwrap(),
            own(w).unwrap(),
            own(OpenProcess(SYNCHRONIZE, 0, GetCurrentProcessId())).unwrap(),
        )
    };
    let origin = Arc::new(Connection {
        pipe: Arc::new(reader),
        peer,
    });
    let (reply, result) = mpsc::sync_channel(1);
    dispatch(Pending {
        value,
        origin: Arc::downgrade(&origin),
        until: Instant::now() + Duration::from_secs(5),
        reply,
    });
    result
        .try_recv()
        .expect("expected one synchronous GUI reply")
}
