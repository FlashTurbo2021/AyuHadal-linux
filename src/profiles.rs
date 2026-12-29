//! Hadal profiles. Only opaque IDs become path components. The TDLib key is
//! generated before the profile is published, then only ever read from DPAPI.
use crate::prefs_bundle::{Personalization, MAX_WALLPAPER, WALLPAPER_DEPTH};
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path, PathBuf, Prefix},
    ptr::{null, null_mut},
    sync::atomic::{compiler_fence, Ordering},
};
use windows_sys::Win32::{
    Foundation::{LocalFree, GetLastError, ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION},
    Security::Cryptography::*,
    Storage::FileSystem::{
        MoveFileExW, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    },
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub bot: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub alias: String,
    pub chat: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub wallpaper: u8,
    pub wallpaper_speed: u16,
    pub wallpaper_intensity: u16,
    pub wallpaper_animated: bool,
    pub wallpaper_light: bool,
    pub palette: u8,
    pub accent: Option<u32>,
    pub ctrl_enter: bool,
    pub hide_typing: bool,
    pub confirm_send_text: bool,
    pub hotkeys:crate::hotkey_data::Bindings,
    pub avatars: bool,
    pub thumbnails: bool,
    pub motion: bool,
    pub emoji_sound:bool,
    pub compact_density:bool,pub quick_reply_mouse:bool,
    pub theme:u8,
    pub text_scale:u16,pub sidebar_width:u16,pub resource_profile:u8,pub build_quiet:bool,
    pub wide_channel:bool,
    pub center_chats:bool,
    pub minimize_to_tray:bool,
    pub close_to_tray:bool,
}

impl Settings{pub fn effective_motion(self)->bool{crate::visual_data::profile_policy(self.resource_profile,self.build_quiet,self.motion,self.avatars,self.thumbnails).0}pub fn effective_avatars(self)->bool{crate::visual_data::profile_policy(self.resource_profile,self.build_quiet,self.motion,self.avatars,self.thumbnails).1}pub fn effective_thumbnails(self)->bool{crate::visual_data::profile_policy(self.resource_profile,self.build_quiet,self.motion,self.avatars,self.thumbnails).2}}
impl Settings {
    pub fn personalization(self) -> Personalization {
        Personalization {
            wallpaper_speed:self.wallpaper_speed, wallpaper_intensity:self.wallpaper_intensity,
            wallpaper_animated:self.wallpaper_animated, wallpaper_light:self.wallpaper_light,
            palette:self.palette, accent:self.accent,
        }
    }
    pub fn set_personalization(&mut self, style: Personalization) {
        self.wallpaper_speed=style.wallpaper_speed;
        self.wallpaper_intensity=style.wallpaper_intensity;
        self.wallpaper_animated=style.wallpaper_animated;
        self.wallpaper_light=style.wallpaper_light;
        self.palette=style.palette;
        self.accent=style.accent;
    }
}
impl Default for Settings {
    fn default() -> Self {
        let style=Personalization::default();
        Self {
            wallpaper: 0,
            wallpaper_speed: style.wallpaper_speed, wallpaper_intensity: style.wallpaper_intensity,
            wallpaper_animated: style.wallpaper_animated, wallpaper_light: style.wallpaper_light,
            palette: style.palette, accent: style.accent,
            ctrl_enter: false,
            hide_typing: false,
            confirm_send_text: false,
            hotkeys:Default::default(),
            avatars: true,
            thumbnails: true,
            motion: true,emoji_sound:false,compact_density:false,quick_reply_mouse:false,
            theme:0,text_scale:100,sidebar_width:0,resource_profile:0,build_quiet:false,wide_channel:false,center_chats:false,
            minimize_to_tray:false,close_to_tray:true,
        }
    }
}

type Result<T> = std::result::Result<T, String>;
const UNSAFE_PATH: &str = "Недопустимый путь профиля Hadal.";
const PROFILE_ERROR: &str = "Не удалось прочитать профиль Hadal.";
const IO_ERROR: &str = "Не удалось сохранить данные профиля Hadal.";
const KEY_ERROR: &str = "Ключ базы недоступен. Проверьте профиль и учётную запись Windows.";
const ACTIVE: &str = "active-profile";
const SETTINGS: &str = "settings.json";
const TARGET_ERROR: &str = "Не удалось открыть список адресатов Астры.";
const MAX_TARGETS: usize = 32;

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

fn label(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > 64
        || name.chars().any(|c| {
            c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return Err("Введите название профиля длиной от 1 до 64 символов.".into());
    }
    Ok(name)
}

fn decode(id: &str, bytes: &[u8]) -> Result<Profile> {
    let v: Value = serde_json::from_slice(bytes).map_err(|_| PROFILE_ERROR)?;
    if !valid_id(id) || v["id"].as_str() != Some(id) || v["version"].as_u64() != Some(1) {
        return Err(PROFILE_ERROR.into());
    }
    Ok(Profile {
        id: id.into(),
        name: label(v["name"].as_str().ok_or(PROFILE_ERROR)?)?.into(),
        bot: v["bot"].as_bool().ok_or(PROFILE_ERROR)?,
    })
}

fn is_local(path: &Path) -> bool {
    let mut parts = path.components();
    matches!(parts.next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
        && matches!(parts.next(), Some(Component::RootDir))
        && parts.all(|p| matches!(p, Component::Normal(_)))
}

fn folder(path: PathBuf, create: bool) -> Result<PathBuf> {
    if create {
        match fs::create_dir(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(_) => return Err(IO_ERROR.into()),
        }
    }
    match fs::symlink_metadata(&path) {
        Ok(m) if m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 => Ok(path),
        Err(e) if !create && e.kind() == ErrorKind::NotFound => Ok(path),
        _ => Err(UNSAFE_PATH.into()),
    }
}

fn root(create: bool) -> Result<PathBuf> {
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(UNSAFE_PATH)?);
    if !is_local(&local) {
        return Err(UNSAFE_PATH.into());
    }
    folder(folder(local, false)?.join("Hadal"), create)
}

fn read_small(path: &Path, max: usize) -> Result<Vec<u8>> {
    // Do not dereference a substituted link while opening a file.
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|_| PROFILE_ERROR)?;
    let m = file.metadata().map_err(|_| PROFILE_ERROR)?;
    if !m.is_file()
        || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || m.len() > max as u64
    {
        return Err(PROFILE_ERROR.into());
    }
    let mut out = Vec::with_capacity(m.len() as usize);
    file.take(max as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| PROFILE_ERROR)?;
    if out.len() > max {
        return Err(PROFILE_ERROR.into());
    }
    Ok(out)
}

fn random(data: &mut [u8]) -> Result<()> {
    let status = unsafe {
        BCryptGenRandom(
            null_mut(),
            data.as_mut_ptr(),
            data.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status < 0 {
        return Err("Windows не удалось создать случайные данные.".into());
    }
    Ok(())
}

pub(crate) fn nonce() -> Result<String> {
    let mut bytes = [0; 16];
    random(&mut bytes)?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

// File::create_new accounts for MAX_PATH, but our explicit atomic rename
// must use the same path namespace for deeply nested profile snapshots.
fn move_path(path: &Path) -> Vec<u16> {
    let mut name = path.as_os_str().encode_wide().collect::<Vec<_>>();
    if name.len() >= 248 && is_local(path) {
        for c in &mut name {
            if *c == b'/' as u16 { *c = b'\\' as u16; }
        }
        name.splice(..0, r"\\?\".encode_utf16());
    }
    name.push(0);
    name
}

// A file watcher may briefly hold the newly written file or the previous
// generation without FILE_SHARE_DELETE. Retry only the atomic rename, using
// the same flushed source and the same no-replace/replace policy each time.
fn publish_move(source: &Path, destination: &Path, flags: u32) -> bool {
    let source = move_path(source);
    let destination = move_path(destination);
    let mut backoff = [1, 2, 4, 8, 16].into_iter();
    loop {
        if unsafe { MoveFileExW(source.as_ptr(), destination.as_ptr(), flags) } != 0 {
            return true;
        }
        let error = unsafe { GetLastError() };
        if !matches!(error, ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION | ERROR_ACCESS_DENIED) {
            return false;
        }
        let Some(delay) = backoff.next() else { return false };
        std::thread::sleep(std::time::Duration::from_millis(delay));
    }
}

fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    publish_with(path, |file| file.write_all(bytes))
}
fn publish_with(path: &Path, write: impl FnOnce(&mut File) -> std::io::Result<()>) -> Result<()> {
    let temp = path.with_file_name(format!("{}.tmp", nonce()?));
    let mut file = File::create_new(&temp).map_err(|_| IO_ERROR)?;
    let result = write(&mut file).and_then(|_| file.sync_all());
    drop(file);
    // Profile identity and database encryption keys are never replaced.
    let mut flags = MOVEFILE_WRITE_THROUGH;
    if path.file_name().and_then(|s| s.to_str()).is_some_and(|s| {
        s == ACTIVE
            || s == SETTINGS
            || s == "autoload.json"
            || s.ends_with(".targets.dpapi")
            || s.ends_with(".resume.dpapi")
            || s.ends_with(".bot-history.dpapi")
            || s.ends_with(".background-notice.dpapi")
            || s.ends_with(".live-cleanup.dpapi")
            || s.ends_with(".qr-proxy-restore.dpapi")
            || s.ends_with(".secret-media-cleanup.dpapi")
            || s.ends_with(".mcp.dpapi")
            || s.ends_with(".local-extras.dpapi")
            || s.ends_with(".snippets.dpapi")
            || s.ends_with(".aux.dpapi")
            || s.ends_with(".aux-v2.dpapi")
            || s.ends_with(".aux-v3.dpapi")
            || s.ends_with(".aux-fence.dpapi")
            || s.ends_with(".notice-center.dpapi")
            || s.ends_with(".unique-local.dpapi")
    }) {
        flags |= MOVEFILE_REPLACE_EXISTING;
    }
    if result.is_err() || !publish_move(&temp, path, flags) {
        let _ = fs::remove_file(temp);
        return Err(IO_ERROR.into());
    }
    Ok(())
}

fn decode_settings(bytes: &[u8]) -> Option<Settings> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    let wallpaper = u8::try_from(value["wallpaper"].as_u64()?).ok()?;
    let version=value["version"].as_u64()?;
    let style=match version {
        // The original wallpapers were intentionally hidden in light mode.
        // Preserve that choice until the user picks a background explicitly.
        1|2 if wallpaper<=WALLPAPER_DEPTH => Personalization{
            wallpaper_light:wallpaper==0, ..Default::default()
        },
        3 if wallpaper<=MAX_WALLPAPER => Personalization::parse(&value["personalization"]).ok()?,
        _=>return None,
    };
    // Build16 wrote false even without an intentional opt-out. The requested
    // build17 default migrates that ambiguous legacy setting to true. A
    // choice saved under version 2 is explicit and must never be overwritten.
    Some(Settings {
        wallpaper,
        wallpaper_speed: style.wallpaper_speed, wallpaper_intensity: style.wallpaper_intensity,
        wallpaper_animated: style.wallpaper_animated, wallpaper_light: style.wallpaper_light,
        palette: style.palette, accent: style.accent,
        ctrl_enter: value["ctrl_enter"].as_bool().unwrap_or(false),
        hide_typing: value["hide_typing"].as_bool().unwrap_or(false),
        confirm_send_text: value["confirm_send_text"].as_bool().unwrap_or(false),
        hotkeys:if value.get("hotkeys").is_none(){Default::default()}else{crate::hotkey_data::Bindings::parse(&value["hotkeys"],value["ctrl_enter"].as_bool().unwrap_or(false)).ok()?},
        avatars: value["avatars"].as_bool()?,
        thumbnails: value["thumbnails"].as_bool()?,
        motion: value["motion"].as_bool()?,emoji_sound:value["emoji_sound"]==true,compact_density:value["compact_density"]==true,quick_reply_mouse:value["quick_reply_mouse"]==true,
        theme:value["theme"].as_u64().filter(|n|*n<=2).unwrap_or(1) as u8,
        text_scale:value["text_scale"].as_u64().filter(|v|crate::visual_data::TEXT_SCALES.contains(&(*v as u16))&&*v<=130).unwrap_or(100)as u16,sidebar_width:value["sidebar_width"].as_u64().filter(|v|*v==0||(180..=600).contains(v)).unwrap_or(0)as u16,resource_profile:value["resource_profile"].as_u64().filter(|v|*v<=3).unwrap_or(0)as u8,build_quiet:value["build_quiet"]==true,
        wide_channel:value["wide_channel"]==true,center_chats:value["center_chats"]==true,
        minimize_to_tray:value["minimize_to_tray"]==true,close_to_tray:crate::tray_policy::close_preference(version,value["close_to_tray"].as_bool()),
    })
}

fn encode_settings(s: Settings) -> Result<String> {
    s.hotkeys.validate(s.ctrl_enter)?;
    if !crate::visual_data::TEXT_SCALES.contains(&s.text_scale)||s.sidebar_width!=0&&!(180..=600).contains(&s.sidebar_width)||s.resource_profile>3{return Err("Недопустимый масштаб или ресурсный режим.".into())}
    if s.theme>2{return Err("Неизвестная тема оформления.".into())}
    if s.wallpaper > MAX_WALLPAPER {
        return Err("Неизвестный вариант обоев.".into());
    }
    let style=s.personalization().validate()?;
    Ok(json!({
        "version": 3,
        "wallpaper": s.wallpaper,
        "personalization":style.value(),
        "ctrl_enter":s.ctrl_enter,"hide_typing":s.hide_typing,"confirm_send_text":s.confirm_send_text,"hotkeys":s.hotkeys.json(),"avatars": s.avatars,
        "thumbnails": s.thumbnails,
        "motion": s.motion,"emoji_sound":s.emoji_sound,"compact_density":s.compact_density,"quick_reply_mouse":s.quick_reply_mouse,"theme":s.theme,"text_scale":s.text_scale,"sidebar_width":s.sidebar_width,"resource_profile":s.resource_profile,"build_quiet":s.build_quiet,"wide_channel":s.wide_channel,"center_chats":s.center_chats,"minimize_to_tray":s.minimize_to_tray,"close_to_tray":s.close_to_tray,
    })
    .to_string())
}

/// One local preference file shared by all profiles, including demo mode.
pub fn settings() -> Settings {
    let bytes=root(false).ok().and_then(|base|read_small(&base.join(SETTINGS),16384).ok());
    let Some(bytes)=bytes else{return Settings::default()};
    let Some(settings)=decode_settings(&bytes)else{return Settings::default()};
    // Rewrite only a valid old record using the existing atomic safe-path
    // publisher. On failure the in-memory default still works; never replace
    // invalid settings or a substituted file on read.
    if serde_json::from_slice::<Value>(&bytes).ok().is_some_and(|v|v["version"]==1){let _=save_settings(settings);}
    settings
}

pub fn save_settings(s: Settings) -> Result<()> {
    let json = encode_settings(s)?;
    let path = root(true)?.join(SETTINGS);
    match fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        _ => return Err(UNSAFE_PATH.into()),
    }
    publish(&path, json.as_bytes()).map_err(|_| "Не удалось сохранить настройки Hadal.".into())
}

/// Temporary crash-safe escrow only for the explicit QR -> phone restart.
/// TDLib owns regular proxy storage; this DPAPI file prevents losing configured
/// credentials if the app stops between destroying the unauthenticated TDLib
/// session and restoring its proxy list. A null record removes all secrets.
pub fn qr_proxy_backup(p:&Profile,data:Option<&Value>)->Result<Value>{
    if p.bot{return Err(PROFILE_ERROR.into())}let base=verify(p)?;
    let context=format!("Hadal/qr-proxy-restore/v1/{}",p.id);let path=base.join(format!("{}.qr-proxy-restore.dpapi",p.id));
    if let Some(data)=data{let mut bytes=serde_json::to_vec(data).map_err(|_|IO_ERROR)?;if bytes.len()>4*1024*1024{wipe(&mut bytes);return Err(IO_ERROR.into())}let encrypted=dpapi(&bytes,&context,true);wipe(&mut bytes);publish(&path,encrypted?.bytes())?;return Ok(Value::Null)}
    match fs::symlink_metadata(&path){Err(e)if e.kind()==ErrorKind::NotFound=>return Ok(Value::Null),Err(_)=>return Err(PROFILE_ERROR.into()),Ok(_)=>{}}
    let bytes=read_small(&path,4*1024*1024+65536)?;let clear=dpapi(&bytes,&context,false)?;serde_json::from_slice(clear.bytes()).map_err(|_|PROFILE_ERROR.into())
}

/// Explicit, DPAPI-bound consent for an inactive authenticated profile.
pub(crate) fn background_notice(p:&Profile,data:Option<&Value>)->Result<Value>{
    if p.bot{return Err(PROFILE_ERROR.into())}
    let base=verify(p)?;let path=base.join(format!("{}.background-notice.dpapi",p.id));
    let context=format!("Hadal/background-notice/v1/{}",p.id);
    if let Some(data)=data{let mut bytes=serde_json::to_vec(data).map_err(|_|IO_ERROR)?;if bytes.len()>256*1024{wipe(&mut bytes);return Err(IO_ERROR.into())}let sealed=dpapi(&bytes,&context,true);wipe(&mut bytes);publish(&path,sealed?.bytes())?;return Ok(Value::Null)}
    match fs::symlink_metadata(&path){Err(e)if e.kind()==ErrorKind::NotFound=>return Ok(Value::Null),Err(_)=>return Err(PROFILE_ERROR.into()),Ok(_)=>{}}
    let bytes=read_small(&path,320*1024)?;let clear=dpapi(&bytes,&context,false)?;serde_json::from_slice(clear.bytes()).map_err(|_|PROFILE_ERROR.into())
}

pub fn live_cleanup(p:&Profile,data:Option<&Value>)->Result<Value>{
    if p.bot||!valid_id(&p.id){return Err(PROFILE_ERROR.into())}
    let context=format!("Hadal/live-cleanup/v1/{}",p.id);
    let path=root(data.is_some())?.join(format!("{}.live-cleanup.dpapi",p.id));
    if let Some(data)=data{
        let mut bytes=serde_json::to_vec(data).map_err(|_|IO_ERROR)?;
        if bytes.len()>4096{return Err(IO_ERROR.into())}
        let encrypted=dpapi(&bytes,&context,true);wipe(&mut bytes);
        publish(&path,encrypted?.bytes())?;return Ok(Value::Null)
    }
    if !path.try_exists().map_err(|_|IO_ERROR)?{return Ok(Value::Null)}
    let bytes=read_small(&path,8192)?;let clear=dpapi(&bytes,&context,false)?;
    serde_json::from_slice(clear.bytes()).map_err(|_|PROFILE_ERROR.into())
}

/// Local device interface paths are machine-specific. Keep them out of portable
/// preferences, Telegram profiles and diagnostic exports.
pub(crate) fn recording_preferences(data: Option<&Value>) -> Result<Value> {
    const CONTEXT: &str = "Hadal/recording-devices/v1";
    const LIMIT: usize = 32768;
    let path = root(data.is_some())?.join("recording.dpapi");
    match fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {
            if data.is_none() { return Ok(Value::Null) }
        }
        _ => return Err(UNSAFE_PATH.into()),
    }
    if let Some(value) = data {
        let mut bytes = serde_json::to_vec(value).map_err(|_| IO_ERROR)?;
        let result = if bytes.len() <= LIMIT {
            dpapi(&bytes, CONTEXT, true).and_then(|sealed| publish(&path, sealed.bytes()))
        } else {
            Err(IO_ERROR.into())
        };
        wipe(&mut bytes);
        result?;
        return Ok(Value::Null);
    }
    let bytes = read_small(&path, LIMIT + 8192)?;
    let clear = dpapi(&bytes, CONTEXT, false)?;
    serde_json::from_slice(clear.bytes()).map_err(|_| PROFILE_ERROR.into())
}

pub fn autoload_policy()->crate::autoload_data::Policy{
    root(false).ok().and_then(|base|read_small(&base.join("autoload.json"),64*1024).ok())
        .and_then(|b|serde_json::from_slice::<Value>(&b).ok()).and_then(|v|crate::autoload_data::Policy::parse(&v)).unwrap_or_default()
}
pub fn save_autoload_policy(policy:&crate::autoload_data::Policy)->Result<()>{
    let path=root(true)?.join("autoload.json");
    match fs::symlink_metadata(&path){
        Ok(m) if m.is_file()&&m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT==0=>{},
        Err(e) if e.kind()==ErrorKind::NotFound=>{},
        _=>return Err(UNSAFE_PATH.into()),
    }
    publish(&path,policy.json().to_string().as_bytes())
}

fn load(base: &Path, id: &str) -> Result<Profile> {
    if !valid_id(id) {
        return Err(UNSAFE_PATH.into());
    }
    let records = folder(base.join("profiles"), false)?;
    decode(id, &read_small(&records.join(format!("{id}.json")), 2048)?)
}

pub fn list() -> Result<Vec<Profile>> {
    let base = root(false)?;
    let dir = folder(base.join("profiles"), false)?;
    let files = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(PROFILE_ERROR.into()),
    };
    let mut profiles = Vec::new();
    for entry in files {
        let name = entry.map_err(|_| PROFILE_ERROR)?.file_name();
        if let Some(id) = name
            .to_str()
            .and_then(|s| s.strip_suffix(".json"))
            .filter(|id| valid_id(id))
        {
            profiles.push(load(&base, id)?);
        }
    }
    profiles.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
    Ok(profiles)
}

fn wipe(bytes: &mut [u8]) {
    for b in bytes {
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

// DPAPI uses the current Windows user. Each type of record has a distinct context.
struct ProtectedBuffer(CRYPT_INTEGER_BLOB);
impl ProtectedBuffer {
    fn bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.0.pbData, self.0.cbData as usize) }
    }
}
impl Drop for ProtectedBuffer {
    fn drop(&mut self) {
        unsafe {
            wipe(std::slice::from_raw_parts_mut(
                self.0.pbData,
                self.0.cbData as usize,
            ));
            LocalFree(self.0.pbData.cast());
        }
    }
}

fn dpapi(input: &[u8], context: &str, protect: bool) -> Result<ProtectedBuffer> {
    let blob = |bytes: &[u8]| CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let source = blob(input);
    let entropy = blob(context.as_bytes());
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    let ok = unsafe {
        if protect {
            CryptProtectData(
                &source,
                null(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &source,
                null_mut(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        }
    };
    if ok == 0 || out.pbData.is_null() {
        return Err(KEY_ERROR.into());
    }
    Ok(ProtectedBuffer(out))
}

pub fn create(name: &str, bot: bool) -> Result<Profile> {
    let name = label(name)?;
    let p = Profile {
        id: nonce()?,
        name: name.into(),
        bot,
    };
    let base = root(true)?;
    let records = folder(base.join("profiles"), true)?;
    let keys = folder(base.join("keys"), true)?;
    let sessions = folder(base.join("sessions"), true)?;
    // Reserve a new path exclusively, including when a previous profile is incomplete.
    fs::create_dir(sessions.join(&p.id)).map_err(|_| IO_ERROR)?;
    let mut raw = [0u8; 32];
    let envelope = random(&mut raw).and_then(|_| dpapi(&raw, &p.id, true));
    wipe(&mut raw);
    let envelope = envelope?;
    let key_file = keys.join(format!("{}.dpapi", p.id));
    publish(&key_file, envelope.bytes())?;
    let record = json!({"version":1,"id":p.id,"name":p.name,"bot":bot});
    publish(
        &records.join(format!("{}.json", p.id)),
        record.to_string().as_bytes(),
    )?;
    Ok(p)
}

fn verify(p: &Profile) -> Result<PathBuf> {
    let base = root(false)?;
    if load(&base, &p.id)? != *p {
        return Err(PROFILE_ERROR.into());
    }
    Ok(base)
}

pub fn directories(p: &Profile) -> Result<(String, String)> {
    let base = verify(p)?;
    let profiles = folder(base.join("sessions"), true)?;
    let session = folder(profiles.join(&p.id), true)?;
    let dir = |name: &str| {
        folder(session.join(name), true)?
            .into_os_string()
            .into_string()
            .map_err(|_| UNSAFE_PATH.to_string())
    };
    Ok((dir("database")?, dir("files")?))
}

fn base64(key: &[u8]) -> Result<String> {
    if key.len() != 32 {
        return Err(KEY_ERROR.into());
    }
    let mut len = 45;
    let mut encoded = vec![0u8; 45];
    let ok = unsafe {
        CryptBinaryToStringA(
            key.as_ptr(),
            32,
            CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF,
            encoded.as_mut_ptr(),
            &mut len,
        )
    };
    if ok == 0 || len != 44 || encoded[43] != b'=' || !encoded.is_ascii() {
        wipe(&mut encoded);
        return Err(KEY_ERROR.into());
    }
    encoded.truncate(44);
    String::from_utf8(encoded).map_err(|_| KEY_ERROR.into())
}

/// Never create a replacement key for an existing database, even if its DPAPI
/// file is missing or unreadable. The caller owns the returned secret string.
pub fn database_key(p: &Profile) -> Result<String> {
    let base = verify(p)?;
    let keys = folder(base.join("keys"), false)?;
    let envelope =
        read_small(&keys.join(format!("{}.dpapi", p.id)), 16 * 1024).map_err(|_| KEY_ERROR)?;
    let raw = dpapi(&envelope, &p.id, false)?;
    base64(raw.bytes())
}

pub fn active() -> Option<String> {
    let base = root(false).ok()?;
    let id = String::from_utf8(read_small(&base.join(ACTIVE), 32).ok()?).ok()?;
    load(&base, &id).ok().map(|p| p.id)
}

pub fn set_active(id: &str) -> Result<()> {
    let base = root(false)?;
    load(&base, id)?;
    publish(&base.join(ACTIVE), id.as_bytes())
}

pub fn clear_active() {
    if let Ok(base) = root(false) {
        let marker = base.join(ACTIVE);
        if read_small(&marker, 32).is_ok() {
            let _ = fs::remove_file(marker);
        }
    }
}

fn check_targets(items: &[Target]) -> Result<()> {
    if items.len() > MAX_TARGETS {
        return Err("Можно добавить до 32 адресатов.".into());
    }
    let mut names = std::collections::HashSet::with_capacity(items.len());
    let mut chats = std::collections::HashSet::with_capacity(items.len());
    for item in items {
        let alias = item.alias.as_str();
        if alias.is_empty()
            || alias.trim() != alias
            || alias.chars().count() > 48
            || alias.chars().any(|c| {
                c.is_control()
                    || matches!(c,
                '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}')
            })
        {
            return Err("Имя адресата должно содержать от 1 до 48 символов без управляющих знаков и пробелов по краям.".into());
        }
        let name = alias.to_lowercase();
        if matches!(name.as_str(), "saved" | "current") {
            return Err("Имена saved и current зарезервированы.".into());
        }
        if !names.insert(name) {
            return Err("У каждого адресата должно быть уникальное имя.".into());
        }
        if item.chat == 0 || !chats.insert(item.chat) {
            return Err("Укажите разные ненулевые ID чатов.".into());
        }
    }
    Ok(())
}

// Version 1 is bound by the DPAPI context. The envelope contains just the
// count, followed by (UTF-8 byte length, alias, signed little-endian chat ID).
// A 48-character alias takes at most 192 UTF-8 bytes.
fn encode_targets(items: &[Target]) -> Result<Vec<u8>> {
    check_targets(items)?;
    let size = items.iter().map(|t| t.alias.len() + 9).sum::<usize>();
    let mut out = Vec::with_capacity(1 + size);
    out.push(items.len() as u8);
    for item in items {
        out.push(item.alias.len() as u8);
        out.extend_from_slice(item.alias.as_bytes());
        out.extend(item.chat.to_le_bytes());
    }
    Ok(out)
}

fn decode_targets(bytes: &[u8]) -> Result<Vec<Target>> {
    let (&count, mut tail) = bytes.split_first().ok_or(TARGET_ERROR)?;
    if count as usize > MAX_TARGETS {
        return Err(TARGET_ERROR.into());
    }
    let mut items = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let (&len, rest) = tail.split_first().ok_or(TARGET_ERROR)?;
        let (name, rest) = rest.split_at_checked(len as usize).ok_or(TARGET_ERROR)?;
        let (id, rest) = rest.split_first_chunk::<8>().ok_or(TARGET_ERROR)?;
        items.push(Target {
            alias: std::str::from_utf8(name).map_err(|_| TARGET_ERROR)?.into(),
            chat: i64::from_le_bytes(*id),
        });
        tail = rest;
    }
    if !tail.is_empty() {
        return Err(TARGET_ERROR.into());
    }
    check_targets(&items)?;
    Ok(items)
}

// Separate accounts even if the same local profile later signs in as someone
// else. The filename is an opaque lookup value and contains no Telegram ID.
fn target_location(p: &Profile, me: i64, create: bool) -> Result<(PathBuf, String)> {
    if me <= 0 {
        return Err("Проверьте вход в Telegram перед настройкой адресатов.".into());
    }
    let base = verify(p)?;
    let context = format!("Hadal/Astra/targets/v1/{}/{me}", p.id);
    let mut digest = [0u8; 32];
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            null(),
            0,
            context.as_ptr(),
            context.len() as u32,
            digest.as_mut_ptr(),
            32,
        )
    };
    if status < 0 {
        return Err(TARGET_ERROR.into());
    }
    let dir = folder(base.join("targets"), create)?;
    let file = format!(
        "{:032x}.targets.dpapi",
        u128::from_be_bytes(digest[..16].try_into().unwrap())
    );
    Ok((dir.join(file), context))
}

pub fn targets(p: &Profile, me: i64) -> Result<Vec<Target>> {
    let (path, context) = target_location(p, me, false)?;
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(TARGET_ERROR.into()),
        Ok(_) => {}
    }
    let envelope = read_small(&path, 16 * 1024).map_err(|_| TARGET_ERROR)?;
    let data = dpapi(&envelope, &context, false).map_err(|_| TARGET_ERROR)?;
    decode_targets(data.bytes())
}

pub fn save_targets(p: &Profile, me: i64, items: &[Target]) -> Result<()> {
    let (path, context) = target_location(p, me, true)?;
    let mut data = encode_targets(items)?;
    let protected = dpapi(&data, &context, true);
    wipe(&mut data);
    let envelope = protected.map_err(|_| TARGET_ERROR)?;
    publish(&path, envelope.bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn settings_publish_survives_short_reader_and_respects_permanent_locks() {
        let dir = std::env::temp_dir().join(format!("hadal-publish-{}",nonce().unwrap()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join(SETTINGS);
        for n in 0..24 {
            publish(&file, &[n]).unwrap();
            assert_eq!(fs::read(&file).unwrap(), [n]);
        }
        let guard = OpenOptions::new().read(true).share_mode(1).open(&file).unwrap();
        assert!(publish(&file, b"blocked").is_err());
        assert_eq!(fs::read(&file).unwrap(), [23]);
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(4));
            drop(guard);
        });
        publish(&file, b"ready").unwrap();
        release.join().unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"ready");
        let key = dir.join("immutable");
        publish(&key, b"original").unwrap();
        assert!(publish(&key, b"replacement").is_err());
        assert_eq!(fs::read(&key).unwrap(), b"original");
        fs::remove_file(file).unwrap();
        fs::remove_file(key).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn keyboard_preferences_roundtrip_and_reject_conflict(){
        let mut s=Settings::default();let action=crate::hotkey_data::Action::Palette;
        s.hotkeys.0[action as usize]=crate::hotkey_data::CTRL|crate::hotkey_data::SHIFT|b'Y' as u16;
        let encoded=encode_settings(s).unwrap();assert_eq!(decode_settings(encoded.as_bytes()),Some(s));
        s.hotkeys.0[action as usize]=crate::hotkey_data::CTRL|b'K' as u16;
        assert!(encode_settings(s).is_err());
    }

    #[test]
    fn settings_round_trip_without_profile_or_disk() {
        let defaults = Settings::default();
        assert_eq!(defaults.wallpaper, 0);
        assert!(defaults.avatars && defaults.thumbnails && defaults.motion);
        assert!(defaults.close_to_tray&&!defaults.minimize_to_tray);
        for wallpaper in 0..=MAX_WALLPAPER {
            let s = Settings {
                wallpaper,
                wallpaper_speed:175, wallpaper_intensity:65, wallpaper_animated:false, wallpaper_light:true,
                palette:crate::visual_data::MAX_PALETTE, accent:Some(0xd67ca1),
                ctrl_enter: false,
                hide_typing: true,
                confirm_send_text: true,
                hotkeys:Default::default(),
                avatars: false,
                thumbnails: true,
                motion: false,emoji_sound:true,compact_density:true,quick_reply_mouse:true,theme:2,text_scale:125,sidebar_width:420,resource_profile:3,build_quiet:true,wide_channel:true,center_chats:true,minimize_to_tray:true,close_to_tray:false,
            };
            assert_eq!(
                decode_settings(encode_settings(s).unwrap().as_bytes()),
                Some(s)
            );
        }
    }

    #[test]
    fn build16_defaults_migrate_and_new_explicit_opt_out_survives(){
        let legacy=br#"{"version":1,"wallpaper":2,"avatars":false,"thumbnails":true,"motion":false,"ctrl_enter":true,"minimize_to_tray":true,"close_to_tray":false}"#;
        let migrated=decode_settings(legacy).unwrap();assert!(migrated.close_to_tray&&migrated.minimize_to_tray&&migrated.ctrl_enter);assert_eq!(migrated.wallpaper,2);assert!(!migrated.avatars&&!migrated.motion);
        let earlier=br#"{"version":1,"wallpaper":1,"avatars":true,"thumbnails":true,"motion":true}"#;assert!(decode_settings(earlier).unwrap().close_to_tray);
        assert!(!migrated.wallpaper_light);
        assert_eq!(migrated.wallpaper_speed,100);
        assert_eq!(migrated.wallpaper_intensity,100);
        assert!(migrated.wallpaper_animated);
        let explicit=Settings{close_to_tray:false,..migrated};let bytes=encode_settings(explicit).unwrap();assert_eq!(serde_json::from_str::<Value>(&bytes).unwrap()["version"],3);assert_eq!(decode_settings(bytes.as_bytes()),Some(explicit));
    }
    #[test]
    fn invalid_settings_fall_back_to_defaults() {
        let defaults = Settings::default();
        assert!(encode_settings(Settings {
            wallpaper: MAX_WALLPAPER + 1,
            ..defaults
        })
        .is_err());
        for raw in [
            "{",
            "{}",
            "null",
            r#"{"version":2,"wallpaper":4,"avatars":true,"thumbnails":false,"motion":false}"#,
            r#"{"version":1,"wallpaper":256,"avatars":true,"thumbnails":false,"motion":false}"#,
            r#"{"version":1,"wallpaper":0,"avatars":1,"thumbnails":false,"motion":false}"#,
            r#"{"version":99,"wallpaper":2,"avatars":true,"thumbnails":false,"motion":false}"#,
        ] {
            assert_eq!(
                decode_settings(raw.as_bytes()).unwrap_or_default(),
                defaults
            );
        }
    }

    #[test]
    fn rejects_nonlocal_paths_and_unsafe_ids() {
        assert!(is_local(Path::new(r"C:\Users\Example\AppData\Local")));
        for path in [
            r"\\example\share",
            r"C:\a\..\b",
            r"\tmp",
            r"C:relative",
            r"\\?\C:\temp",
        ] {
            assert!(!is_local(Path::new(path)));
        }
        assert!(valid_id(ID));
        for bad in [
            "..",
            r"c:\foo",
            r"..\a",
            "",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/",
        ] {
            assert!(!valid_id(bad));
        }
    }
    #[test]
    fn records_are_bound_to_their_file_name() {
        let record = json!({"version":1,"id":ID,"name":"  Работа  ","bot":true}).to_string();
        let p = decode(ID, record.as_bytes()).unwrap();
        assert!(p.bot);
        assert_eq!(p.name, "Работа");
        assert!(decode(&"a".repeat(32), record.as_bytes()).is_err());
        assert!(decode(ID, b"{}").is_err());
        for bad in [" ", "a\nb", "a\u{202e}b", &"x".repeat(65)] {
            assert!(label(bad).is_err());
        }
    }
    #[test]
    fn standard_padded_base64() {
        assert_eq!(base64(&[0; 32]).unwrap(), format!("{}=", "A".repeat(43)));
        assert_eq!(base64(&[255; 32]).unwrap(), format!("{}8=", "/".repeat(42)));
        assert!(base64(&[0; 31]).is_err());
    }

    fn recipient(alias: &str, chat: i64) -> Target {
        Target {
            alias: alias.into(),
            chat,
        }
    }

    #[test]
    fn recipient_list_preserves_order_and_signed_ids() {
        let items = [
            recipient("Личная беседа", 7),
            recipient("Канал", -1000123456789),
        ];
        let raw = encode_targets(&items).unwrap();
        assert_eq!(decode_targets(&raw).unwrap(), items);
        assert_eq!(decode_targets(&encode_targets(&[]).unwrap()).unwrap(), []);
        for i in 0..raw.len() {
            assert!(decode_targets(&raw[..i]).is_err());
        }
        assert!(decode_targets(&[0, 1]).is_err());
        assert!(decode_targets(&[33]).is_err());
    }

    #[test]
    fn invalid_or_duplicate_recipients_are_rejected() {
        for bad in [
            "",
            "  ",
            "Current",
            "sAvEd",
            "два\nслова",
            "\u{200b}",
            "x\u{202e}",
            &"я".repeat(49),
        ] {
            assert!(check_targets(&[recipient(bad, 5)]).is_err());
        }
        assert!(check_targets(&[recipient("А", 0)]).is_err());
        assert!(check_targets(&[recipient("Чат", 7), recipient("чАТ", 8)]).is_err());
        assert!(check_targets(&[recipient("Чат", 7), recipient("Канал", 7)]).is_err());
        let full: Vec<_> = (1..=33)
            .map(|id| recipient(&format!("Чат {id}"), id))
            .collect();
        assert!(check_targets(&full[..32]).is_ok());
        assert!(check_targets(&full).is_err());
        assert!(check_targets(&[recipient(&"я".repeat(48), -1)]).is_ok());
    }
}

/// Scoped to one writer. Never keep a second copy of the user's drafts in RAM.
#[derive(Default)]
pub(crate) struct ResumeStamp(Option<(PathBuf, aux_pages::Digest, u64, u64)>);
impl ResumeStamp {
    pub(crate) fn save(&mut self, p:&Profile, me:i64, value:&Value)->Result<bool> {
        let (path, context) = target_location(p, me, true)?;
        let path = path.with_extension("resume.dpapi");
        let mut bytes=serde_json::to_vec(value).map_err(|_|IO_ERROR)?;
        let result=(||{
            if bytes.len()>128*1024*1024{return Err(IO_ERROR.into())}
            let hash=aux_pages::digest(&bytes)?;
            let stamp=||fs::symlink_metadata(&path).ok()
                .filter(|m|m.is_file() && m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT==0)
                .map(|m|(path.clone(),hash,m.len(),m.last_write_time()));
            if self.0.is_some() && self.0==stamp() {return Ok(false)}
            let encrypted=dpapi(&bytes,&format!("{context}/resume/v1"),true)?;
            publish(&path, encrypted.bytes())?;
            self.0=stamp();
            Ok(true)
        })();
        wipe(&mut bytes);
        result
    }
}

pub fn resume(p: &Profile, me: i64, data: Option<&Value>) -> Result<Value> {
    if let Some(v)=data {
        ResumeStamp::default().save(p,me,v)?;
        return Ok(Value::Null)
    }
    let (path, context) = target_location(p, me, true)?;
    let path = path.with_extension("resume.dpapi");
    let context = format!("{context}/resume/v1");
    if !path.try_exists().map_err(|_| IO_ERROR)? {
        return Ok(Value::Null);
    }
    let blob = read_small(&path, 129 * 1024 * 1024)?;
    serde_json::from_slice(dpapi(&blob, &context, false)?.bytes()).map_err(|_| PROFILE_ERROR.into())
}

// The bot history has its own DPAPI scope, account binding and bounded file.
// An empty snapshot also serves as a migration/logout marker (legacy history
// from resume.dpapi must not come back after clearing this file).
pub fn bot_history(p: &Profile, me: i64, data: Option<&Value>) -> Result<Option<Value>> {
    if !p.bot {
        return Err(PROFILE_ERROR.into());
    }
    let (path, context) = target_location(p, me, data.is_some())?;
    let path = path.with_extension("bot-history.dpapi");
    let context = format!("{context}/bot-history/v1");
    const MAX: usize = 4 * 1024 * 1024 + 128;
    if let Some(v) = data {
        let mut bytes = serde_json::to_vec(v).map_err(|_| IO_ERROR)?;
        if bytes.len() > MAX {
            return Err(IO_ERROR.into());
        }
        let result = dpapi(&bytes, &context, true);
        wipe(&mut bytes);
        publish(&path, result?.bytes())?;
        return Ok(None);
    }
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(PROFILE_ERROR.into()),
        Ok(_) => {}
    }
    let blob = read_small(&path, MAX + 65536)?;
    let plain = dpapi(&blob, &context, false)?;
    if plain.bytes().len() > MAX {
        return Err(PROFILE_ERROR.into());
    }
    let v: Value = serde_json::from_slice(plain.bytes()).map_err(|_| PROFILE_ERROR)?;
    if v["version"] != 1 || !v["rows"].is_array() {
        return Err(PROFILE_ERROR.into());
    }
    Ok(Some(v))
}

/// Metadata-only encrypted cleanup journal. Never stores file paths or content.
pub fn secret_media_cleanup(p:&Profile,data:Option<&Value>)->Result<Value>{
    if p.bot{return Err(PROFILE_ERROR.into())}let base=verify(p)?;
    let path=base.join(format!("{}.secret-media-cleanup.dpapi",p.id));let context=format!("Hadal/secret-media-cleanup/v1/{}",p.id);
    if let Some(data)=data{let mut b=serde_json::to_vec(data).map_err(|_|IO_ERROR)?;if b.len()>8192{wipe(&mut b);return Err(IO_ERROR.into())}let enc=dpapi(&b,&context,true);wipe(&mut b);publish(&path,enc?.bytes())?;return Ok(Value::Null)}
    match fs::symlink_metadata(&path){Err(e)if e.kind()==ErrorKind::NotFound=>return Ok(Value::Null),Err(_)=>return Err(PROFILE_ERROR.into()),Ok(_)=>{}}
    let b=read_small(&path,16384)?;let c=dpapi(&b,&context,false)?;serde_json::from_slice(c.bytes()).map_err(|_|PROFILE_ERROR.into())
}

/// Independent MCP account scope. Reservations are committed synchronously with
/// file.sync_all and MOVEFILE_WRITE_THROUGH before UI enqueues Telegram sends.
/// Invalid or substituted existing storage is never reset implicitly.
pub fn mcp_store(p:&Profile,me:i64,data:Option<&Value>)->Result<Value>{
    let (old,context)=target_location(p,me,data.is_some())?;let path=old.with_extension("mcp.dpapi");let context=format!("{context}/mcp-ledger/v2");mcp_store_at(&path,&context,data)
}
fn mcp_store_at(path:&Path,context:&str,data:Option<&Value>)->Result<Value>{
    const MAX:usize=4*1024*1024;
    match fs::symlink_metadata(&path){Ok(m) if m.is_file()&&m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT==0=>{},Err(e) if e.kind()==ErrorKind::NotFound=>{if data.is_none(){return Ok(Value::Null)}},_=>return Err(UNSAFE_PATH.into())}
    if let Some(v)=data{let mut bytes=serde_json::to_vec(v).map_err(|_|IO_ERROR)?;if bytes.len()>MAX{wipe(&mut bytes);return Err(IO_ERROR.into())}let sealed=dpapi(&bytes,&context,true);wipe(&mut bytes);publish(&path,sealed?.bytes())?;return Ok(Value::Null)}
    let sealed=read_small(&path,MAX+65536)?;let clear=dpapi(&sealed,&context,false)?;if clear.bytes().len()>MAX{return Err(PROFILE_ERROR.into())}serde_json::from_slice(clear.bytes()).map_err(|_|PROFILE_ERROR.into())
}
pub fn mcp_token()->Result<String>{let mut bytes=[0u8;32];random(&mut bytes)?;let token=bytes.iter().map(|b|format!("{b:02x}")).collect::<String>();wipe(&mut bytes);Ok(token)}
pub fn mcp_nonce()->Result<String>{nonce()}
fn mcp_hash_bytes(data:&[u8])->Result<String>{let mut digest=[0u8;32];let status=unsafe{BCryptHash(BCRYPT_SHA256_ALG_HANDLE,null(),0,data.as_ptr(),data.len()as u32,digest.as_mut_ptr(),digest.len()as u32)};if status<0{return Err(PROFILE_ERROR.into())}let text=digest.iter().map(|b|format!("{b:02x}")).collect();wipe(&mut digest);Ok(text)}
pub fn mcp_hash(token:&str)->Result<String>{if !crate::mcp_scope::token(token){return Err(PROFILE_ERROR.into())}mcp_hash_bytes(token.as_bytes())}
pub fn mcp_payload_hash(route:&str,key:&str,question:bool,text:&str)->Result<String>{let mut data=crate::mcp_scope::payload_material(route,key,question,text).ok_or(PROFILE_ERROR)?;let result=mcp_hash_bytes(&data);wipe(&mut data);result}


#[cfg(test)]mod mcp_file_test{use super::*;#[test]fn actual_dpapi_sync_publish_round_trip_and_corruption_refusal(){
    let dir=std::env::temp_dir().join(format!("Hadal-mcp-test-{}",nonce().unwrap()));fs::create_dir(&dir).unwrap();let path=dir.join("synthetic.mcp.dpapi");let context="Hadal/test/mcp-synthetic";
    assert!(mcp_store_at(&path,context,None).unwrap().is_null());let initial=json!({"version":2,"reservation":"unknown"});mcp_store_at(&path,context,Some(&initial)).unwrap();assert_eq!(mcp_store_at(&path,context,None).unwrap(),initial);assert!(mcp_store_at(&path,"other-account",None).is_err());
    let final_=json!({"version":2,"reservation":"sent","id":123});mcp_store_at(&path,context,Some(&final_)).unwrap();assert_eq!(mcp_store_at(&path,context,None).unwrap(),final_);fs::write(&path,b"corrupted synthetic record").unwrap();assert!(mcp_store_at(&path,context,None).is_err());fs::remove_file(&path).unwrap();fs::remove_dir(&dir).unwrap();}}

// Independent local-only snippet collection; DPAPI and account-scoped atomic replacement.
pub fn snippet_store(p:&Profile,me:i64,data:Option<&Value>)->Result<Value>{
    let (old,context)=target_location(p,me,data.is_some())?;
    mcp_store_at(&old.with_extension("snippets.dpapi"),&format!("{context}/snippets/v1"),data)
}

pub fn local_extras(p:&Profile,me:i64,data:Option<&Value>)->Result<Value>{
    let (old,context)=target_location(p,me,true)?;
    mcp_store_at(&old.with_extension("local-extras.dpapi"),&format!("{context}/local-extras/v1"),data)
}

#[cfg(test)]mod local_extra_native_test{
 use super::*;
 #[test]fn local_metadata_dpapi_account_binding_roundtrip(){let dir=std::env::temp_dir().join(format!("Hadal-local-extra-{}",nonce().unwrap()));fs::create_dir(&dir).unwrap();let path=dir.join("synthetic.local-extras.dpapi");let mut d=crate::local_extras_data::Data::default();assert!(d.set(9,crate::local_extras_data::Row{label:Some(crate::local_extras_data::Label::Project),note:"synthetic private note".into()}));let v=d.packet("p",42);mcp_store_at(&path,"Hadal/test/local-extra/p/42",Some(&v)).unwrap();let blob=fs::read(&path).unwrap();assert!(!blob.windows(b"synthetic private note".len()).any(|w|w==b"synthetic private note"));assert_eq!(mcp_store_at(&path,"Hadal/test/local-extra/p/42",None).unwrap(),v);assert!(mcp_store_at(&path,"Hadal/test/local-extra/p/43",None).is_err());assert!(d.set(9,crate::local_extras_data::Row::default()));let v=d.packet("p",42);mcp_store_at(&path,"Hadal/test/local-extra/p/42",Some(&v)).unwrap();assert_eq!(mcp_store_at(&path,"Hadal/test/local-extra/p/42",None).unwrap(),v);let snippets=dir.join("synthetic.snippets.dpapi");mcp_store_at(&snippets,"Hadal/test/snippets",Some(&json!([1]))).unwrap();mcp_store_at(&snippets,"Hadal/test/snippets",Some(&json!([2]))).unwrap();assert_eq!(mcp_store_at(&snippets,"Hadal/test/snippets",None).unwrap(),json!([2]));fs::remove_file(snippets).unwrap();fs::remove_file(path).unwrap();fs::remove_dir(dir).unwrap();}
}

/// Separate account-bound atomic DPAPI envelopes.
fn resume_section_location(p:&Profile,me:i64,name:&str)->Result<(PathBuf,String,bool)>{
 let (old,context)=target_location(p,me,true)?;let path=old.with_extension(format!("{name}.dpapi"));let context=format!("{context}/{name}/v1");
 let exists=match fs::symlink_metadata(&path){Ok(m)if m.is_file()&&m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT==0=>true,Err(e)if e.kind()==ErrorKind::NotFound=>false,_=>return Err(UNSAFE_PATH.into())};Ok((path,context,exists))
}
fn resume_section(p:&Profile,me:i64,name:&str,max:usize,data:Option<&Value>)->Result<Value>{
 let (path,context,exists)=resume_section_location(p,me,name)?;
 if let Some(v)=data{let mut b=serde_json::to_vec(v).map_err(|_|IO_ERROR)?;if b.len()>max{wipe(&mut b);return Err(IO_ERROR.into())}let enc=dpapi(&b,&context,true);wipe(&mut b);publish(&path,enc?.bytes())?;return Ok(Value::Null)}
 if !exists{return Ok(Value::Null)}
 let b=read_small(&path,max+65536)?;let d=dpapi(&b,&context,false)?;if d.bytes().len()>max{return Err(PROFILE_ERROR.into())}serde_json::from_slice(d.bytes()).map_err(|_|PROFILE_ERROR.into())
}
pub(crate) const AUX_MAX_BYTES:usize=112*1024*1024;
// A versioned filename prevents older clients from replacing a migrated archive
// with an empty one after failing to read the new envelope. Atomically move the
// original first, so a failed migration leaves one intact, readable record.
#[path="profiles_aux.rs"]mod aux_stream;
#[path="profiles_pages.rs"]pub(crate) mod aux_pages;
pub(crate) const AUX_PAGE_ERROR:&str="Не удалось прочитать все блоки локального архива. Исходные данные сохранены. Повтори загрузку клавишей F5.";
pub(crate) const AUX_VERSION_CONFLICT: &str =
    "После отката найдены разные версии архива. Чтение и запись приостановлены. Закрой Hadal и сохрани резервную копию всей папки профилей вместе с блоками архива. Верни версию, записавшую новый архив. Перемести старые файлы aux за пределы профиля только после резервного копирования и нажми F5.";
struct AuxLocation{legacy:PathBuf,current:PathBuf,paged:PathBuf,context:String,legacy_exists:bool,current_exists:bool,paged_exists:bool}
fn aux_location(p:&Profile,me:i64)->Result<AuxLocation>{
 let(legacy,context,legacy_exists)=resume_section_location(p,me,"aux")?;
 let(current,_,current_exists)=resume_section_location(p,me,"aux-v2")?;
 let(paged,_,paged_exists)=resume_section_location(p,me,"aux-v3")?;
 if [legacy_exists,current_exists,paged_exists].into_iter().filter(|v|*v).count()>1{return Err(AUX_VERSION_CONFLICT.into())}
 Ok(AuxLocation{legacy,current,paged,context,legacy_exists,current_exists,paged_exists})
}
pub(crate) fn resume_aux_stream(p:&Profile,me:i64,write:impl FnOnce(&mut dyn Write)->std::io::Result<()>)->Result<()> {
 let loc=aux_location(p,me)?;
 if loc.paged_exists{return Err(AUX_VERSION_CONFLICT.into())}
 if loc.legacy_exists&&!publish_move(&loc.legacy,&loc.current,MOVEFILE_WRITE_THROUGH){return Err(IO_ERROR.into())}
 aux_stream::write_file(&loc.current,&loc.context,write)
}
pub(crate) fn unique_store(p:&Profile,me:i64,data:Option<&Value>)->Result<Value>{resume_section(p,me,"unique-local",4*1024*1024,data)}
pub(crate) fn notice_center(p:&Profile,me:i64,data:Option<&Value>)->Result<Value>{resume_section(p,me,"notice-center",128*1024,data)}
pub fn resume_aux(p:&Profile,me:i64,data:Option<&Value>)->Result<Value>{
 if let Some(v)=data{resume_aux_stream(p,me,|out|serde_json::to_writer(out,v).map_err(std::io::Error::other))?;return Ok(Value::Null)}
 let loc=aux_location(p,me)?;
 if loc.paged_exists {aux_pages::read(&loc).map_err(|_|AUX_PAGE_ERROR.to_owned())}
 else if loc.current_exists {aux_stream::read_file(&loc.current,&loc.context)}
 else if loc.legacy_exists {aux_stream::read_file(&loc.legacy,&loc.context)}
 else {Ok(Value::Null)}
}
pub fn resume_fence(p:&Profile,me:i64,data:Option<&Value>)->Result<Value>{resume_section(p,me,"aux-fence",8192,data)}
fn draft_blob_dir(p:&Profile,me:i64)->Result<(PathBuf,String)>{let (old,context)=target_location(p,me,true)?;Ok((folder(old.with_extension("draft-blobs"),true)?,format!("{context}/draft-blob/v1")))}
pub fn draft_blob_put(p:&Profile,me:i64,bytes:&[u8])->Result<String>{
 if bytes.is_empty()||bytes.len()as u64>crate::resume_data::MAX_TEMP_BYTES{return Err(IO_ERROR.into())}let id=mcp_hash_bytes(bytes)?;let (dir,ctx)=draft_blob_dir(p,me)?;let path=dir.join(format!("{id}.snapshot.dpapi"));
 match fs::symlink_metadata(&path){Ok(m)if m.is_file()&&m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT==0=>{if draft_blob_get(p,me,&id)?!=bytes{return Err(PROFILE_ERROR.into())}return Ok(id)},Err(e)if e.kind()==ErrorKind::NotFound=>{},_=>return Err(UNSAFE_PATH.into())}
 let enc=dpapi(bytes,&format!("{ctx}/{id}"),true)?;publish(&path,enc.bytes())?;Ok(id)
}
pub fn draft_blob_get(p:&Profile,me:i64,id:&str)->Result<Vec<u8>>{
 if !crate::mcp_scope::token(id){return Err(PROFILE_ERROR.into())}let (dir,ctx)=draft_blob_dir(p,me)?;let b=read_small(&dir.join(format!("{id}.snapshot.dpapi")),crate::resume_data::MAX_TEMP_BYTES as usize+65536)?;let plain=dpapi(&b,&format!("{ctx}/{id}"),false)?;if plain.bytes().len()as u64>crate::resume_data::MAX_TEMP_BYTES||mcp_hash_bytes(plain.bytes())?!=id{return Err(PROFILE_ERROR.into())}Ok(plain.bytes().to_vec())
}
// Only exact owned content-addressed names, never symlinks.
pub fn draft_blob_gc(p:&Profile,me:i64,live:&std::collections::BTreeSet<String>){let Ok((dir,_))=draft_blob_dir(p,me)else{return};let Ok(entries)=fs::read_dir(dir)else{return};for entry in entries.flatten(){let name=entry.file_name();let Some(id)=name.to_str().and_then(|n|n.strip_suffix(".snapshot.dpapi"))else{continue};if crate::mcp_scope::token(id)&&!live.contains(id)&&entry.metadata().is_ok_and(|m|m.is_file()&&m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT==0){let _=fs::remove_file(entry.path());}}}


// Encrypted warning only: no media, file ID or path is transferred across sessions.
pub(crate) fn reader_cleanup_notice(p:&Profile,data:Option<bool>)->Result<bool>{
    let base=verify(p)?;let path=base.join(format!("{}.reader-cleanup-notice.dpapi",p.id));
    let context=format!("Hadal/reader-cleanup-notice/v1/{}",p.id);
    if let Some(value)=data{let enc=dpapi(if value{b"1"}else{b"0"},&context,true)?;publish(&path,enc.bytes())?;return Ok(value)}
    match fs::symlink_metadata(&path){Err(e)if e.kind()==ErrorKind::NotFound=>return Ok(false),Err(_)=>return Err(PROFILE_ERROR.into()),Ok(_)=>{}}
    let bytes=read_small(&path,1024)?;let clear=dpapi(&bytes,&context,false)?;match clear.bytes(){b"0"=>Ok(false),b"1"=>Ok(true),_=>Err(PROFILE_ERROR.into())}
}
