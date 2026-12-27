//! Native (no WebView) local codec helper, pinned by SHA-256. No command
//! shell, URLs, external demuxers, metadata export or automatic sends.
//! Every process is contained in a bounded one-process Windows job.
use super::super::*;
use crate::{media_input::{self,SourceVideo,VideoQuality,Info},paste::Temporary,tgs_data::Mode};
use std::{
    fs::{File,OpenOptions},
    io::{Read,Write,Seek,SeekFrom},
    os::windows::{fs::{MetadataExt,OpenOptionsExt},io::AsRawHandle,process::CommandExt},
    path::{Path,PathBuf},
    process::{Child,Command,Stdio},
    sync::{Arc,OnceLock,atomic::{AtomicBool,Ordering},mpsc::{self,Receiver,TryRecvError}},
    thread,time::{Duration,Instant},
};
use windows_sys::Win32::{
    Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT,FILE_ATTRIBUTE_OFFLINE,FILE_ATTRIBUTE_DEVICE,FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ,GetDriveTypeW},
    System::JobObjects::*,
};
const EXE_SHA:&str=include_str!("../native/ffmpeg.sha256");
const EXE_SIZE:&str=include_str!("../native/ffmpeg.size");
const VIDEO_LIMIT:u64=media_input::VIDEO_COPY_CAP;
pub const WEBM_LIMIT:usize=512*1024;
const WEBM_FPS:u32=15;
const WEBM_FRAMES:usize=48;
const CREATE_NO_WINDOW:u32=0x0800_0000;
const CODEC_ERR:&str="Нативный FFmpeg отсутствует или не прошёл проверку. Используй полный комплект Hadal.";
pub(crate) struct Locked{pub(crate) path:PathBuf,pub(crate) _file:File,_dirs:Vec<File>}
pub(crate) fn lock_local(path:&Path,max:u64)->Option<Locked>{
    let name=crate::pictures::local_name(path.to_str()?)?;
    let root=[name.as_bytes()[0] as u16,58,92,0];
    if !matches!(unsafe{GetDriveTypeW(root.as_ptr())},3|6){return None}
    let path=PathBuf::from(name);
    let dirs=crate::tgs_worker::lock_dirs(path.parent()?)?;
    let file=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&path).ok()?;
    let meta=file.metadata().ok()?;
    if !meta.is_file()||meta.len()==0||meta.len()>max||meta.file_attributes()&(FILE_ATTRIBUTE_REPARSE_POINT|FILE_ATTRIBUTE_OFFLINE|FILE_ATTRIBUTE_DEVICE)!=0{return None}
    Some(Locked{path,_file:file,_dirs:dirs})
}
fn executable()->Option<&'static Locked>{
    // Hold the checked read/parent locks for the process lifetime, not just
    // until spawn returns: the executable cannot be replaced between checks.
    static EXE:OnceLock<Option<Locked>>=OnceLock::new();
    EXE.get_or_init(||{
        let path=std::env::current_exe().ok()?.with_file_name("ffmpeg.exe");
        let size=EXE_SIZE.trim().parse::<u64>().ok()?;
        let mut locked=lock_local(&path,size)?;
        if locked._file.metadata().ok()?.len()!=size{return None}
        let hash=crate::tgs_worker::hash(&mut locked._file)?.iter().map(|b|format!("{b:02x}")).collect::<String>();
        (hash==EXE_SHA.trim()).then_some(locked)
    }).as_ref()
}
struct Job(HANDLE);
impl Drop for Job{fn drop(&mut self){unsafe{CloseHandle(self.0);}}}
impl Job{
    fn assign(child:&Child,memory:usize)->Option<Self>{unsafe{
        let h=CreateJobObjectW(null(),null());if h.is_null(){return None}
        let job=Self(h);let mut info:JOBOBJECT_EXTENDED_LIMIT_INFORMATION=zeroed();
        info.BasicLimitInformation.LimitFlags=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE|JOB_OBJECT_LIMIT_PROCESS_MEMORY|JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        info.BasicLimitInformation.ActiveProcessLimit=1;
        info.ProcessMemoryLimit=memory;
        if SetInformationJobObject(h,JobObjectExtendedLimitInformation,(&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()as u32)==0
            ||AssignProcessToJobObject(h,child.as_raw_handle()as HANDLE)==0{return None}
        Some(job)
    }}
}
struct Output{stdout:Vec<u8>,stderr:String}
fn run(args:&[String],input:Option<Vec<u8>>,limit:usize,timeout:Duration,memory:usize,cancel:&dyn Fn()->bool,watch:Option<(&Path,u64)>)->Result<Output,String>{
    if cancel(){return Err("Отменено.".into())}
    let exe=executable().ok_or(CODEC_ERR)?;
    let mut command=Command::new(&exe.path);
    command.args(args).current_dir(exe.path.parent().ok_or(CODEC_ERR)?)
        .creation_flags(CREATE_NO_WINDOW).stdin(if input.is_some(){Stdio::piped()}else{Stdio::null()})
        .stdout(Stdio::piped()).stderr(Stdio::piped());
    // FFmpeg is a static native binary. Don't inherit caller-controlled
    // proxy, report, codec/filter search or locale configuration.
    command.env_clear();
    if let Some(root)=std::env::var_os("SystemRoot"){command.env("SystemRoot",&root);command.env("WINDIR",&root);}
    command.env("LC_ALL","C");
    let mut child=command.spawn().map_err(|_|CODEC_ERR)?;
    let Some(_job)=Job::assign(&child,memory)else{let _=child.kill();let _=child.wait();return Err("Не удалось ограничить процесс кодека.".into())};
    let (Some(out),Some(err))=(child.stdout.take(),child.stderr.take())else{let _=child.kill();let _=child.wait();return Err(CODEC_ERR.into())};
    // Drain both streams concurrently so large raw frames or diagnostics do
    // not deadlock stdin. Read at most cap+1, then close the stream.
    let reader=thread::spawn(move||{let mut b=Vec::new();out.take((limit as u64)+1).read_to_end(&mut b).map(|_|b)});
    let errors=thread::spawn(move||{let mut b=Vec::new();err.take(256*1024+1).read_to_end(&mut b).map(|_|b)});
    let writer=input.and_then(|mut data|child.stdin.take().map(|mut w|thread::spawn(move||{let _=w.write_all(&data);for byte in &mut data{unsafe{std::ptr::write_volatile(byte,0)}}})));
    let start=Instant::now();
    let result:Result<(),String>=loop{
        if cancel(){break Err("Отменено.".into())}
        if start.elapsed()>timeout{break Err("Кодек не ответил вовремя. Исходный файл не изменён.".into())}
        if let Some((p,cap))=watch{if std::fs::metadata(p).is_ok_and(|m|m.len()>cap){break Err(format!("Локальная копия превысила лимит {} МиБ. Исходник не изменён.",cap/1048576))}}
        match child.try_wait(){Ok(Some(status))=>break if status.success(){Ok(())}else{Err("Кодек не смог обработать этот контейнер или поток.".into())},Ok(None)=>thread::sleep(Duration::from_millis(25)),Err(_)=>break Err("Не удалось дождаться кодека.".into())}
    };
    if result.is_err(){let _=child.kill();}
    let _=child.wait();if let Some(w)=writer{let _=w.join();}
    let mut stdout=reader.join().ok().and_then(Result::ok).ok_or("Ошибка чтения данных кодека.")?;
    let mut stderr=errors.join().ok().and_then(Result::ok).ok_or("Ошибка чтения диагностики кодека.")?;
    if result.is_err()||stdout.len()>limit||stderr.len()>256*1024{for byte in stdout.iter_mut().chain(stderr.iter_mut()){unsafe{std::ptr::write_volatile(byte,0)}}result?;return Err("Кодек превысил лимит вывода.".into())}
    Ok(Output{stdout,stderr:String::from_utf8_lossy(&stderr).into_owned()})
}
fn base(log:&str,protocol:&str)->Vec<String>{
    ["-hide_banner","-nostdin","-loglevel",log,"-threads","1","-filter_threads","1","-max_alloc","67108864","-protocol_whitelist",protocol].iter().map(|s|s.to_string()).collect()
}
fn add(args:&mut Vec<String>,more:&[&str]){args.extend(more.iter().map(|s|s.to_string()));}

pub struct WebmClip{frames:Vec<u8>,stride:usize}
impl Drop for WebmClip{fn drop(&mut self){for b in &mut self.frames{unsafe{std::ptr::write_volatile(b,0)}}}}
impl WebmClip{
    pub fn bytes(&self)->usize{self.frames.len()}
    pub fn frame_count(&self)->usize{self.frames.len().checked_div(self.stride).unwrap_or(0)}
    pub fn index(&self,mode:Mode,time:u32)->Option<usize>{
        let n=self.frame_count();if n==0{return None}
        let at=(u64::from(time)*u64::from(WEBM_FPS)/1000)as usize;
        Some(match mode{Mode::First=>0,Mode::Result=>n-1,Mode::Loop=>at%n,Mode::Once=>at.min(n-1)})
    }
    pub fn frame(&self,mode:Mode,time:u32)->Option<Vec<u8>>{
        let i=self.index(mode,time)?;Some(self.frames.get(i*self.stride..(i+1)*self.stride)?.to_vec())
    }
}
pub fn decode_webm(data:Vec<u8>,size:u16,full:bool,cancel:&dyn Fn()->bool)->Option<WebmClip>{
    let n=usize::from(size);if n==0||n>crate::tgs_data::MAX_SIDE||data.len()>WEBM_LIMIT||!data.starts_with(&[0x1a,0x45,0xdf,0xa3]){return None}
    let filter=format!("fps={WEBM_FPS},scale=w={n}:h={n}:force_original_aspect_ratio=decrease,format=bgra,pad={n}:{n}:(ow-iw)/2:(oh-ih)/2:color=black@0");
    let mut args=base("error","pipe");
    // libvpx's VP9 path retains the Matroska BlockAdditional alpha plane;
    // Windows Media Foundation and FFmpeg's generic vp9 decoder can lose it.
    add(&mut args,&["-probesize","524288","-analyzeduration","1000000","-f","matroska","-c:v","libvpx-vp9","-i","pipe:0","-map","0:V:0","-an","-sn","-dn","-vf",&filter,"-frames:v","48","-t","3.2","-c:v","rawvideo","-threads:v","1","-pix_fmt","bgra","-f","rawvideo","pipe:1"]);
    let stride=n*n*4;
    if !full{let i=args.iter().position(|v|v=="-frames:v")?;args[i+1]="1".into();}
    let mut output=run(&args,Some(data),stride*if full{WEBM_FRAMES}else{1},Duration::from_secs(8),256*1024*1024,cancel,None).ok()?.stdout;
    if output.is_empty()||output.len()%stride!=0{for x in &mut output{unsafe{std::ptr::write_volatile(x,0)}}return None}
    // GdiAlphaBlend requires premultiplication, not straight alpha.
    for px in output.chunks_exact_mut(4){
        let a=u16::from(px[3]);for b in &mut px[..3]{*b=((u16::from(*b)*a+127)/255)as u8;}
    }
    Some(WebmClip{frames:output,stride})
}
fn local_input(args:&mut Vec<String>,file:&Locked,format:&str)->Option<()>{
    add(args,&["-probesize","16000000","-analyzeduration","5000000","-f",format]);
    if format=="mov"{add(args,&["-enable_drefs","0","-use_absolute_path","0"]);}
    add(args,&["-i",file.path.to_str()?]);Some(())
}
fn probe(file:&Locked,format:&str,cancel:&AtomicBool)->Result<SourceVideo,String>{
    let mut args=base("info","file,pipe");
    local_input(&mut args,file,format).ok_or("Некорректный путь.")?;
    add(&mut args,&["-map","0:V:0","-an","-sn","-dn","-c","copy","-frames:v","1","-f","null","-"]);
    let p=run(&args,None,1024,Duration::from_secs(15),512*1024*1024,&||cancel.load(Ordering::Acquire),None)?;
    media_input::source_video(&p.stderr).ok_or("Не удалось определить длительность и размер видео. Отправь оригинал.".into())
}
pub struct Prepared{pub file:Arc<Temporary>,pub info:Info,pub bytes:u64}
fn destination(source:&Locked)->Result<Arc<Temporary>,String>{
    let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let dir=std::env::temp_dir().join(format!("Hadal-video-{}-{stamp}",std::process::id()));
    std::fs::create_dir(&dir).map_err(|_|"Не удалось создать временную папку.")?;
    let name=source.path.file_stem().and_then(|v|v.to_str()).filter(|v|!v.is_empty()&&!v.contains([':', '/', '\\','\0'])).map(|v|format!("{v}.mp4")).unwrap_or_else(||"Hadal-video.mp4".into());
    Ok(Arc::new(Temporary(dir.join(name))))
}
fn encode(file:&Locked,format:&str,src:SourceVideo,quality:VideoQuality,cancel:&AtomicBool)->Result<Prepared,String>{
    let bitrate=quality.bitrate(src.seconds).ok_or("Видео превышает лимит длительности 10 минут. Можно отправить оригинал.")?;
    let dest=destination(file)?;
    let dir_locks=crate::tgs_worker::lock_dirs(dest.0.parent().ok_or("Некорректный путь.")?).ok_or("Временная папка недоступна.")?;
    let max=quality.max_side();
    // Normalize square pixels using display aspect ratio, retain landscape or
    // portrait orientation and never increase the selected source's long side.
    let scale=format!("scale=w='if(gte(dar,1),trunc(min({max},iw*sar)/2)*2,-2)':h='if(gte(dar,1),-2,trunc(min({max},ih)/2)*2)',setsar=1,format=yuv420p");
    let rate=format!("{bitrate}k");let buf=format!("{}k",bitrate*2);
    let mut args=base("error","file,pipe");
    local_input(&mut args,file,format).ok_or("Некорректный путь.")?;
    add(&mut args,&["-map","0:V:0","-map","0:a:0?","-sn","-dn","-map_metadata","-1","-map_chapters","-1","-vf",&scale,
        "-c:v","libx264","-threads:v","2","-preset","veryfast","-b:v",&rate,"-maxrate",&rate,"-bufsize",&buf,"-pix_fmt","yuv420p",
        "-c:a","aac","-b:a","96k","-ac","2","-movflags","+faststart","-f","mp4","-n",dest.0.to_str().ok_or("Некорректный путь.")?]);
    // No -t/-fs: those silently truncate a file. Kill and reject overruns;
    // then validate codecs, dimensions, duration and audio presence.
    run(&args,None,1024,Duration::from_secs(20*60),768*1024*1024,&||cancel.load(Ordering::Acquire),Some((&dest.0,VIDEO_LIMIT)))?;
    let output=lock_local(&dest.0,VIDEO_LIMIT).ok_or("Не удалось проверить готовую копию.")?;
    let info=media_input::probe_mp4(dest.0.to_str().ok_or("Некорректный путь.")?).filter(|i|i.h264&&i.width>0&&i.height>0&&i.width.max(i.height)<=max as i32&&i.duration>0).ok_or("Результат не является совместимым H.264 MP4.")?;
    let result=probe(&output,"mov",cancel)?;
    let allowed=(src.seconds*0.02).clamp(0.35,2.0);
    if (result.seconds-src.seconds).abs()>allowed||src.audio&&!result.audio{return Err("Не совпали длительность или звуковая дорожка. Исходник не изменён.".into())}
    let bytes=output._file.metadata().map_err(|_|"Не удалось проверить размер.")?.len();
    drop(output);drop(dir_locks);
    Ok(Prepared{file:dest,info,bytes})
}

// Ordinary playback compatibility copy. Called only by an explicitly opened
// player after it verified the real media's current access/protection state.
// This path never sends a file and must never be used for secret/protected
// media, expiring one-time media or an automatically painted thumbnail.
const PLAYBACK_AUDIO_CAP:u64=1024*1024*1024;
const PLAYBACK_VIDEO_CAP:u64=512*1024*1024;
fn playback_probe_file(file:&Locked,format:&str,video:bool,cancel:&AtomicBool)->Result<media_input::PlaybackProbe,String>{
    let mut args=base("info","file,pipe");
    local_input(&mut args,file,format).ok_or("Некорректный путь.")?;
    if video{add(&mut args,&["-map","0:V:0","-an","-sn","-dn","-c","copy","-frames:v","1","-f","null","-"]);}
    else{add(&mut args,&["-map","0:a:0","-vn","-sn","-dn","-c","copy","-frames:a","1","-f","null","-"]);}
    let out=run(&args,None,1024,Duration::from_secs(20),512*1024*1024,&||cancel.load(Ordering::Acquire),None)?;
    media_input::playback_probe(&out.stderr).filter(|p|if video{p.video}else{p.audio}).ok_or("В локальном файле нет доступной дорожки для воспроизведения.".into())
}
fn playback_destination(video:bool)->Result<Arc<Temporary>,String>{
    let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let dir=std::env::temp_dir().join(format!("Hadal-playback-{}-{stamp}",std::process::id()));
    std::fs::create_dir(&dir).map_err(|_|"Не удалось создать временную папку воспроизведения.")?;
    Ok(Arc::new(Temporary(dir.join(if video{"playback.mp4"}else{"playback.wav"}))))
}
pub fn playback_copy(path:&str,video:bool,ordinary:bool,cancel:&AtomicBool)->Result<Arc<Temporary>,String>{
    if !ordinary{return Err("Совместимая копия защищённого или секретного медиа запрещена.".into())}
    if cancel.load(Ordering::Acquire){return Err("Отменено.".into())}
    let file=lock_local(Path::new(path),media_input::VIDEO_SOURCE_CAP).ok_or("Нужен обычный локальный медиафайл до 1 ГиБ.")?;
    let mut head=vec![0;4096];let mut source=&file._file;
    source.seek(SeekFrom::Start(0)).map_err(|_|"Не удалось прочитать медиафайл.")?;
    let n=source.read(&mut head).map_err(|_|"Не удалось прочитать контейнер.")?;head.truncate(n);
    let format=media_input::playback_demuxer(path,&head,video).ok_or("Контейнер не поддерживается локальным декодером.")?;
    let probe=playback_probe_file(&file,format,video,cancel)?;
    let cap=if video{PLAYBACK_VIDEO_CAP}else{PLAYBACK_AUDIO_CAP};
    // Do not produce a partial copy for very long media. Unknown duration is
    // fine: time, output bytes, process memory and codec result are checked.
    if probe.seconds.is_some_and(|d|d>7200.||!video&&d*192000.>cap as f64){
        return Err("Медиа слишком длительное для полной локальной копии воспроизведения.".into())
    }
    let dest=playback_destination(video)?;
    let dir_locks=crate::tgs_worker::lock_dirs(dest.0.parent().ok_or("Некорректный путь.")?).ok_or("Временная папка недоступна.")?;
    let mut args=base("error","file,pipe");
    add(&mut args,&["-xerror"]);
    local_input(&mut args,&file,format).ok_or("Некорректный путь.")?;
    if video{
        let max=1920;
        let scale=format!("scale=w='if(gte(dar,1),trunc(min({max},iw*sar)/2)*2,-2)':h='if(gte(dar,1),-2,trunc(min({max},ih)/2)*2)',setsar=1,format=yuv420p");
        add(&mut args,&["-map","0:V:0","-map","0:a:0?","-sn","-dn","-map_metadata","-1","-map_chapters","-1","-vf",&scale,
            "-c:v","libx264","-threads:v","2","-preset","veryfast","-crf","20","-pix_fmt","yuv420p",
            "-c:a","aac","-b:a","160k","-ac","2","-movflags","+faststart","-f","mp4","-n"]);
    }else{
        add(&mut args,&["-map","0:a:0","-vn","-sn","-dn","-map_metadata","-1","-map_chapters","-1",
            "-c:a","pcm_s16le","-ar","48000","-ac","2","-f","wav","-n"]);
    }
    add(&mut args,&[dest.0.to_str().ok_or("Некорректный путь.")?]);
    run(&args,None,1024,Duration::from_secs(20*60),768*1024*1024,&||cancel.load(Ordering::Acquire),Some((&dest.0,cap)))?;
    if cancel.load(Ordering::Acquire){return Err("Отменено.".into())}
    let output=lock_local(&dest.0,cap).ok_or("Не удалось проверить локальную копию.")?;
    let result_seconds=if video{
        media_input::probe_mp4(output.path.to_str().ok_or("Некорректный путь.")?).filter(|i|i.h264&&i.width>0&&i.height>0&&i.width.max(i.height)<=1920&&i.duration>0).ok_or("Результат не является совместимым H.264 MP4.")?;
        let p=playback_probe_file(&output,"mov",true,cancel)?;
        if probe.audio&&!p.audio{return Err("В совместимой копии отсутствует звуковая дорожка.".into())}
        p.seconds.ok_or("Не удалось проверить длительность MP4.")?
    }else{media_input::playback_wav(output.path.to_str().ok_or("Некорректный путь.")?).ok_or("Не удалось проверить полноценную PCM WAV дорожку.")?};
    if let Some(original)=probe.seconds{
        let allowed=(original*0.02).clamp(0.35,2.);
        if (result_seconds-original).abs()>allowed{return Err("Длительность воспроизведения не совпала с исходником; копия отклонена.".into())}
    }
    let _=crate::paste::owned::mark(&dest.0,&output._file);
    drop(output);drop(dir_locks);Ok(dest)
}

/// One cancellable off-UI playback preparation task. Dropping the view
/// invalidates the receiver and kills an in-flight codec process.
pub struct PlaybackJob{cancel:Arc<AtomicBool>,recv:Receiver<Result<Arc<Temporary>,String>>}
impl PlaybackJob{
    pub fn start(path:String,video:bool,ordinary:bool)->Result<Self,String>{
        if !ordinary{return Err("Совместимая копия защищённого медиа запрещена.".into())}
        let (tx,recv)=mpsc::sync_channel(1);let cancel=Arc::new(AtomicBool::new(false));let c=cancel.clone();
        thread::Builder::new().name("Hadal playback compatibility".into()).spawn(move||{let result=playback_copy(&path,video,ordinary,&c);let _=tx.send(result);}).map_err(|_|"Не удалось запустить нативный декодер.")?;
        Ok(Self{cancel,recv})
    }
    pub fn start_rate(path:String,rate:crate::audio_speed::Rate,ordinary:bool)->Result<Self,String>{
        if !ordinary{return Err("Изменение скорости защищённого медиа запрещено.".into())}
        let (tx,recv)=mpsc::sync_channel(1);let cancel=Arc::new(AtomicBool::new(false));let c=cancel.clone();
        thread::Builder::new().name("Hadal voice time stretch".into()).spawn(move||{
            let result=(||->Result<Arc<Temporary>,String>{let pcm=playback_copy(&path,false,true,&c)?;if rate==crate::audio_speed::Rate::Normal{return Ok(pcm)}
                let dest=playback_destination(false)?;let locks=crate::tgs_worker::lock_dirs(dest.0.parent().ok_or("Недоступная папка")?).ok_or("Временная папка недоступна")?;
                let src=lock_local(&pcm.0,PLAYBACK_AUDIO_CAP).ok_or("PCM недоступен")?;let mut src=&src._file;
                let output=std::fs::OpenOptions::new().create_new(true).write(true).open(&dest.0).map_err(|e|e.to_string())?;
                let mut out=std::io::BufWriter::new(output);crate::audio_speed::stretch(&mut src,&mut out,rate,||c.load(Ordering::Acquire)).map_err(|e|format!("Обработка скорости: {e}"))?;out.flush().map_err(|e|e.to_string())?;drop(out);drop(locks);
                if c.load(Ordering::Acquire){return Err("Отменено.".into())}Ok(dest)
            })();let _=tx.send(result);
        }).map_err(|_|"Не удалось запустить обработку скорости.")?;
        Ok(Self{cancel,recv})
    }
    pub fn poll(&self)->Option<Result<Arc<Temporary>,String>>{
        match self.recv.try_recv(){Ok(v)=>Some(v),Err(TryRecvError::Disconnected)=>Some(Err("Нативный декодер завершился без результата.".into())),Err(TryRecvError::Empty)=>None}
    }
}
impl Drop for PlaybackJob{fn drop(&mut self){self.cancel.store(true,Ordering::Release);}}
// Native progress dialog: receiver polled on its own HWND, conversion runs
// in a cancellable worker. No app RefCell/Win32 UI is touched off-thread.
struct Progress<'a,T>{
    owner:*const App,
    recv:Receiver<Result<T,String>>,
    cancel:Arc<AtomicBool>,
    done:RefCell<Option<Result<T,String>>>,
    title:String,
    guard:&'a dyn Fn()->bool,
    text:String,
    start:Instant,
}
unsafe extern "system" fn progress_proc<T>(hwnd:HWND,msg:u32,wp:usize,lp:isize)->isize{
    if msg==WM_INITDIALOG{
        let p=lp as *const Progress<'_,T>;SetWindowLongPtrW(hwnd,GWLP_USERDATA,lp);if p.is_null(){EndDialog(hwnd,IDCANCEL as isize);return 1}
        let p=&*p;SetWindowTextW(hwnd,accounts::wide(&p.title).as_ptr());
        let owner=GetWindow(hwnd,GW_OWNER);let mut bounds:RECT=zeroed();GetWindowRect(owner,&mut bounds);
        let dpi=GetDpiForWindow(owner).max(96) as i32;let s=|x:i32|x*dpi/96;
        let (width,height)=(s(430),s(180));SetWindowPos(hwnd,null_mut(),bounds.left+(bounds.right-bounds.left-width)/2,bounds.top+(bounds.bottom-bounds.top-height)/2,width,height,SWP_NOZORDER);
        let instance=GetModuleHandleW(null());
        let label=CreateWindowExW(0,w!("STATIC"),accounts::wide(&p.text).as_ptr(),WS_CHILD|WS_VISIBLE,s(16),s(16),s(390),s(58),hwnd,101 as HMENU,instance,null());
        let button=CreateWindowExW(0,w!("BUTTON"),w!("Отмена"),WS_CHILD|WS_VISIBLE|WS_TABSTOP|BS_DEFPUSHBUTTON as u32,s(290),s(84),s(110),s(30),hwnd,IDCANCEL as HMENU,instance,null());
        if label.is_null()||button.is_null(){EndDialog(hwnd,IDCANCEL as isize);return 1}
        let font=GetStockObject(DEFAULT_GUI_FONT)as usize;SendMessageW(label,WM_SETFONT,font,1);SendMessageW(button,WM_SETFONT,font,1);
        crate::visual_system::dialog_theme(hwnd);SetFocus(button);if !(p.guard)()||SetTimer(hwnd,crate::timer_ids::CODEC_PROGRESS,100,None)==0{EndDialog(hwnd,IDCANCEL as isize);return 1}return 0;
    }
    let p=GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const Progress<'_,T>;
    if p.is_null(){return 0}let p=&*p;
    match msg{
        WM_TIMER if wp==crate::timer_ids::CODEC_PROGRESS=>{
            if (*p.owner).locked.get()||IsWindow((*p.owner).hwnd)==0||!(p.guard)() {
                // Parent account lock or owner destruction invalidates the operation.
                p.cancel.store(true,Ordering::Release);KillTimer(hwnd,crate::timer_ids::CODEC_PROGRESS);EndDialog(hwnd,IDCANCEL as isize);return 1;
            }
            match p.recv.try_recv(){
                Ok(v)=>{*p.done.borrow_mut()=Some(v);KillTimer(hwnd,crate::timer_ids::CODEC_PROGRESS);EndDialog(hwnd,IDOK as isize);},
                Err(TryRecvError::Disconnected)=>{*p.done.borrow_mut()=Some(Err("Не удалось запустить кодек.".into()));KillTimer(hwnd,crate::timer_ids::CODEC_PROGRESS);EndDialog(hwnd,IDOK as isize);},
                Err(TryRecvError::Empty)=>{let text=format!("{}\nПрошло {} с",p.text,p.start.elapsed().as_secs());SetDlgItemTextW(hwnd,101,accounts::wide(&text).as_ptr());}
            }1
        }
        WM_COMMAND if (wp&0xffff)==IDCANCEL as usize=>{p.cancel.store(true,Ordering::Release);KillTimer(hwnd,crate::timer_ids::CODEC_PROGRESS);EndDialog(hwnd,IDCANCEL as isize);1}
        WM_CLOSE=>{p.cancel.store(true,Ordering::Release);KillTimer(hwnd,crate::timer_ids::CODEC_PROGRESS);EndDialog(hwnd,IDCANCEL as isize);1}
        _=>0,
    }
}
unsafe fn progress<T:Send+'static>(app:&App,text:&str,work:impl FnOnce(&AtomicBool)->Result<T,String>+Send+'static)->Result<T,String>{
    progress_named(app,"Hadal · Локальное видео",text,&||true,work)
}
pub(crate) unsafe fn progress_named<T:Send+'static>(app:&App,title:&str,text:&str,guard:&dyn Fn()->bool,work:impl FnOnce(&AtomicBool)->Result<T,String>+Send+'static)->Result<T,String>{
    progress_owned(app,app.hwnd,title,text,guard,work)
}

pub(crate) unsafe fn progress_owned<T:Send+'static>(
    app:&App,owner:HWND,title:&str,text:&str,guard:&dyn Fn()->bool,
    work:impl FnOnce(&AtomicBool)->Result<T,String>+Send+'static,
)->Result<T,String>{
    if IsWindow(owner)==0 || !guard() {return Err("Окно больше недоступно.".into())}
    let (tx,recv)=mpsc::sync_channel(1);let cancel=Arc::new(AtomicBool::new(false));let c=cancel.clone();
    thread::Builder::new().name("Hadal local operation".into()).spawn(move||{let value=work(&c);let _=tx.send(value);}).map_err(|_|"Не удалось запустить обработку файла.")?;
    let p=Progress{owner:app,recv,cancel,done:RefCell::new(None),title:title.into(),guard,text:text.into(),start:Instant::now()};
    let template=[(WS_POPUP|WS_CAPTION|WS_SYSMENU|WS_CLIPCHILDREN|DS_MODALFRAME as u32),0,0,0,0,0];
    let enabled=IsWindowEnabled(owner)!=0;
    let was_busy=app.busy.replace(true);
    let n=DialogBoxIndirectParamW(GetModuleHandleW(null()),template.as_ptr().cast(),owner,
        Some(progress_proc::<T>),(&p as *const Progress<'_,T>)as isize);
    p.cancel.store(true,Ordering::Release);
    app.busy.set(was_busy||app.locked.get());
    if enabled&&IsWindow(owner)!=0&&IsWindowEnabled(owner)==0 {EnableWindow(owner,1);}
    if n==IDOK as isize && guard() {
        p.done.into_inner().unwrap_or_else(||Err("Обработка файла завершилась без результата.".into()))
    }else{Err("Операция отменена. Файл не изменён.".into())}
}
struct Preview<'a>{
    owner:*const App,
    copy:&'a Prepared,
    player:RefCell<Option<crate::player::Player>>,
    com:Cell<bool>,
    preview_hwnd:Cell<HWND>,
    muted:Cell<bool>,
}
#[link(name="ole32")]
extern "system"{fn CoInitializeEx(p:*mut std::ffi::c_void,mode:u32)->i32;fn CoUninitialize();}
impl Drop for Preview<'_>{
    fn drop(&mut self){unsafe{
        self.player.get_mut().take();
        if self.com.get(){CoUninitialize();}
    }}
}
unsafe extern "system" fn preview_proc(hwnd:HWND,msg:u32,wp:usize,lp:isize)->isize{
    if msg==WM_INITDIALOG{
        SetWindowLongPtrW(hwnd,GWLP_USERDATA,lp);
        let p=&*(lp as *const Preview<'_>);
        SetWindowTextW(hwnd,w!("Hadal · Предпросмотр MP4"));
        let owner=GetWindow(hwnd,GW_OWNER);let mut bounds:RECT=zeroed();GetWindowRect(owner,&mut bounds);
        let dpi=GetDpiForWindow(owner).max(96) as i32;let s=|x:i32|x*dpi/96;
        let mut work:MONITORINFO=zeroed();work.cbSize=std::mem::size_of::<MONITORINFO>()as u32;
        GetMonitorInfoW(MonitorFromWindow(owner,MONITOR_DEFAULTTONEAREST),&mut work);
        let max_w=work.rcWork.right-work.rcWork.left;
        let max_h=work.rcWork.bottom-work.rcWork.top;
        let width=s(640).min(max_w.max(s(420)));let height=s(485).min(max_h.max(s(350)));
        SetWindowPos(hwnd,null_mut(),(bounds.left+(bounds.right-bounds.left-width)/2).clamp(work.rcWork.left,(work.rcWork.right-width).max(work.rcWork.left)),(bounds.top+(bounds.bottom-bounds.top-height)/2).clamp(work.rcWork.top,(work.rcWork.bottom-height).max(work.rcWork.top)),width,height,SWP_NOZORDER);
        let mut client:RECT=zeroed();GetClientRect(hwnd,&mut client);let (cw,ch)=(client.right,client.bottom);
        let instance=GetModuleHandleW(null());
        let child=|class,text,style,id,x,y,w,h|CreateWindowExW(0,class,text,WS_CHILD|WS_VISIBLE|style,x,y,w,h,hwnd,id as HMENU,instance,null());
        let video=child(w!("STATIC"),null(),4u32,120,s(12),s(12),cw-s(24),(ch-s(110)).max(s(90)));
        let desc=format!("{}×{} · {} с · {:.1} МиБ · H.264 MP4. Исходник останется без изменений.",p.copy.info.width,p.copy.info.height,p.copy.info.duration,p.copy.bytes as f64/1048576.);
        let label=child(w!("STATIC"),accounts::wide(&desc).as_ptr(),0,121,s(12),ch-s(90),cw-s(24),s(40));
        let play=child(w!("BUTTON"),w!("▶ / Пауза"),WS_TABSTOP|BS_PUSHBUTTON as u32,122,s(12),ch-s(42),s(104),s(30));
        let mute=child(w!("BUTTON"),w!("Звук"),WS_TABSTOP|BS_PUSHBUTTON as u32,123,s(122),ch-s(42),s(76),s(30));
        let cancel=child(w!("BUTTON"),w!("Отмена"),WS_TABSTOP|BS_PUSHBUTTON as u32,IDCANCEL,cw-s(244),ch-s(42),s(100),s(30));
        let accept=child(w!("BUTTON"),w!("Использовать MP4"),WS_TABSTOP|BS_DEFPUSHBUTTON as u32,IDOK,cw-s(138),ch-s(42),s(126),s(30));
        if [video,label,play,mute,cancel,accept].iter().any(|h|h.is_null()){EndDialog(hwnd,IDCANCEL as isize);return 1}
        for h in [label,play,mute,cancel,accept]{SendMessageW(h,WM_SETFONT,GetStockObject(DEFAULT_GUI_FONT)as usize,1);}
        p.preview_hwnd.set(video);
        if CoInitializeEx(null_mut(),2)>=0{
            p.com.set(true);
            if let Ok(player)=crate::player::Player::open(video,&p.copy.file.0){
                player.mute(true);p.player.replace(Some(player));
            }
        }
        if p.player.borrow().is_none(){
            SetWindowTextW(label,accounts::wide(&format!("{desc}\nWindows не смог показать видео; можно отменить.")).as_ptr());
            EnableWindow(play,0);EnableWindow(mute,0);
        }
        crate::visual_system::dialog_theme(hwnd);SetFocus(accept);SetTimer(hwnd,crate::timer_ids::CODEC_PREVIEW,100,None);return 0;
    }
    let raw=GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const Preview<'_>;
    if raw.is_null(){return 0}let p=&*raw;
    let close=|code:i32|{KillTimer(hwnd,crate::timer_ids::CODEC_PREVIEW);p.player.borrow_mut().take();EndDialog(hwnd,code as isize);};
    match msg{
        WM_TIMER if wp==crate::timer_ids::CODEC_PREVIEW=>{
            if (*p.owner).locked.get()||IsWindow((*p.owner).hwnd)==0{close(IDCANCEL);}
            else if let Some(player)=p.player.borrow().as_ref(){player.update();}
            1
        }
        WM_COMMAND=>{
            match (wp&0xffff)as i32{
                IDOK=>close(IDOK),IDCANCEL=>close(IDCANCEL),
                122=>if let Some(player)=p.player.borrow().as_ref(){player.toggle();},
                123=>if let Some(player)=p.player.borrow().as_ref(){p.muted.set(!p.muted.get());player.mute(p.muted.get());},_=>{}
            }
            1
        }
        WM_CLOSE=>{close(IDCANCEL);1}
        WM_NCDESTROY=>{p.player.borrow_mut().take();SetWindowLongPtrW(hwnd,GWLP_USERDATA,0);0}
        _=>0,
    }
}
unsafe fn confirm_preview(app:&App,copy:&Prepared)->bool{
    let p=Preview{owner:app,copy,player:RefCell::new(None),com:Cell::new(false),preview_hwnd:Cell::new(null_mut()),muted:Cell::new(true)};
    let template=[(WS_POPUP|WS_CAPTION|WS_SYSMENU|WS_CLIPCHILDREN|DS_MODALFRAME as u32),0,0,0,0,0];
    let enabled=IsWindowEnabled(app.hwnd)!=0;app.busy.set(true);
    let result=DialogBoxIndirectParamW(GetModuleHandleW(null()),template.as_ptr().cast(),app.hwnd,Some(preview_proc),(&p as *const Preview<'_>)as isize);
    app.busy.set(app.locked.get());
    if enabled&&IsWindow(app.hwnd)!=0&&IsWindowEnabled(app.hwnd)==0{EnableWindow(app.hwnd,1);}
    result==IDOK as isize&&!app.locked.get()
}
pub unsafe fn prepare(app:&App,path:&str,quality:VideoQuality)->Result<Prepared,String>{
    let demuxer=media_input::video_demuxer(path).ok_or("Этот контейнер не поддерживается для перекодирования.")?;
    let pathname=PathBuf::from(path);
    let (file,src)=progress(app,"Проверяю локальный файл…",move|cancel|{
        let file=lock_local(&pathname,media_input::VIDEO_SOURCE_CAP).ok_or("Нужен обычный локальный видеофайл до 1 ГиБ.")?;
        let src=probe(&file,demuxer,cancel)?;Ok((file,src))
    })?;
    let estimate=quality.estimate(src.seconds).ok_or("Видео длиннее 10 минут или превышает лимит копии. Можно отправить оригинал.")?;
    let bitrate=quality.bitrate(src.seconds).unwrap_or_default();
    let text=format!("Источник: {}×{}, {:.1} с.\nКопия H.264/AAC: до {} px, {} кбит/с, ориентировочно {:.1} МиБ. {}\nИсходник не изменится. Выбрать оригинал можно в меню вложения.",src.width,src.height,src.seconds,quality.max_side(),bitrate,estimate as f64/1048576.,if src.audio{"Первая аудиодорожка останется."}else{"Без звука."});
    if !app.approve("Подготовить копию MP4?",&text,"Подготовить"){return Err("Перекодирование отменено; исходник не изменён.".into())}
    let result=progress(app,"Подготавливаю MP4. Это может занять несколько минут…",move|cancel|encode(&file,demuxer,src,quality,cancel))?;
    if !confirm_preview(app,&result){return Err("Отправка копии отменена; исходник не изменён.".into())}
    Ok(result)
}

/// Separate secret viewer memory; no ordinary fallback/temp file API is used.
/// Both input diagnostics and output bytes are wiped on all return paths.
pub(crate) struct SecretBytes(pub(crate) Vec<u8>);
impl Drop for SecretBytes{fn drop(&mut self){for b in &mut self.0{unsafe{std::ptr::write_volatile(b,0)}}}}
impl SecretBytes{pub(crate) fn take(mut self)->Vec<u8>{std::mem::take(&mut self.0)}}
/// Read a validated local path under a stable handle. The viewer must first
/// authorize this exact Telegram file id from getMessage; this function has
/// no download or export capability of its own.
pub(crate) fn secret_bytes(path:&str,max:u64)->Option<SecretBytes>{
    let file=lock_local(Path::new(path),max)?;let f=&file._file;let len=f.metadata().ok()?.len();let mut b=SecretBytes(Vec::new());b.0.try_reserve_exact(len as usize).ok()?;
    if f.take(max+1).read_to_end(&mut b.0).ok()? as u64!=len{return None}Some(b)
}
/// A pipe-only compatibility decode. It does not create, reuse or export a
/// plaintext file and stops on close/lock. Use only after file ownership and
/// message expiry have been verified by the secret viewer.
pub(crate) fn secret_memory_playback(path:&str,video:bool,max:u64,cancel:&AtomicBool)->Option<(SecretBytes,&'static str)>{
    let file=lock_local(Path::new(path),max)?;let mut first=SecretBytes(vec![0;4096]);let n=(&file._file).read(&mut first.0).ok()?;first.0.truncate(n);
    let format=media_input::playback_demuxer(path,&first.0,video)?;drop(first);
    if cancel.load(Ordering::Acquire){return None}
    let mut args=base("error","file,pipe");add(&mut args,&["-xerror"]);local_input(&mut args,&file,format)?;
    if video{add(&mut args,&["-map","0:V:0","-map","0:a:0?","-sn","-dn","-map_metadata","-1","-map_chapters","-1","-vf","scale=w='if(gte(dar,1),trunc(min(1280,iw*sar)/2)*2,-2)':h='if(gte(dar,1),-2,trunc(min(1280,ih)/2)*2)',setsar=1,format=yuv420p","-c:v","libx264","-threads:v","2","-preset","veryfast","-crf","23","-pix_fmt","yuv420p","-c:a","aac","-b:a","128k","-ac","2","-movflags","+frag_keyframe+empty_moov+default_base_moof","-f","mp4","pipe:1"]);}
    else{add(&mut args,&["-map","0:a:0","-vn","-sn","-dn","-map_metadata","-1","-map_chapters","-1","-c:a","pcm_s16le","-ar","48000","-ac","1","-f","wav","pipe:1"]);}
    let exe=executable()?;let mut command=Command::new(&exe.path);command.args(&args).current_dir(exe.path.parent()?).creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).env_clear();
    // The pinned program has network disabled. No environment-controlled
    // reports, filters or plugin paths are inherited.
    if let Some(root)=std::env::var_os("SystemRoot"){command.env("SystemRoot",&root);command.env("WINDIR",&root);}command.env("LC_ALL","C");
    let mut child=command.spawn().ok()?;let Some(_job)=Job::assign(&child,512*1024*1024)else{let _=child.kill();let _=child.wait();return None};
    let (Some(out),Some(err))=(child.stdout.take(),child.stderr.take())else{let _=child.kill();let _=child.wait();return None};
    let cap=256*1024*1024u64;
    let output=thread::spawn(move||{let mut b=SecretBytes(Vec::new());out.take(cap+1).read_to_end(&mut b.0).ok()?;Some(b)});
    let diagnostics=thread::spawn(move||{let mut b=SecretBytes(Vec::new());let _=err.take(256*1024+1).read_to_end(&mut b.0);});
    let start=Instant::now();let ok=loop{if cancel.load(Ordering::Acquire)||start.elapsed()>Duration::from_secs(180){break false}match child.try_wait(){Ok(Some(x))=>break x.success(),Ok(None)=>thread::sleep(Duration::from_millis(20)),Err(_)=>break false}};
    if !ok{let _=child.kill();}let _=child.wait();let _=diagnostics.join();let mut bytes=output.join().ok()??;
    // Scrub path-bearing command argument strings as well as native bytes.
    for arg in &mut args{crate::config::wipe(arg);}
    if !ok||cancel.load(Ordering::Acquire)||bytes.0.is_empty()||bytes.0.len()as u64>cap{return None}
    if video{
        if bytes.0.get(4..8)!=Some(b"ftyp")||!bytes.0.windows(4).any(|x|x==b"moof")||!bytes.0.windows(4).any(|x|x==b"mdat"){return None}
        Some((bytes,"media.mp4"))
    }else{
        patch_secret_wav(&mut bytes.0)?;Some((bytes,"media.wav"))
    }
}
/// Pipe-mode WAV has unknown RIFF/data lengths; fix them from the bounded
/// complete output. It is not a lossy/truncated copy; failed/partial output
/// is rejected before this helper is reached.
fn patch_secret_wav(b:&mut [u8])->Option<()> {
    if b.len()<44||&b[..4]!=b"RIFF"||&b[8..12]!=b"WAVE"{return None}
    let total=u32::try_from(b.len()-8).ok()?;b[4..8].copy_from_slice(&total.to_le_bytes());
    let mut at=12usize;let mut fmt=false;
    for _ in 0..128{let end=at.checked_add(8)?;if end>b.len(){return None}let size=u32::from_le_bytes(b[at+4..end].try_into().ok()?)as usize;
        if &b[at..at+4]==b"data"{let data=b.len().checked_sub(end)?;if !fmt||data==0||data%2!=0{return None}b[at+4..end].copy_from_slice(&(u32::try_from(data).ok()?).to_le_bytes());return Some(())}
        let next=end.checked_add(size)?.checked_add(size%2)?;if next>b.len(){return None}
        if &b[at..at+4]==b"fmt "{if size<16||b[end..end+2]!=[1,0]||b[end+2..end+4]!=[1,0]||b[end+4..end+8]!=48000u32.to_le_bytes()||b[end+14..end+16]!=[16,0]{return None}fmt=true;}
        at=next;
    }None
}
/// Secret attachment metadata inspection; no media output or temporary file.
/// The result has only duration/tracks; diagnostic metadata is wiped.
pub(crate) fn secret_audio_duration(path:&str,max:u64)->Option<i32>{
    let file=lock_local(Path::new(path),max)?;let mut first=SecretBytes(vec![0;4096]);let n=(&file._file).read(&mut first.0).ok()?;first.0.truncate(n);let format=media_input::playback_demuxer(path,&first.0,false)?;
    let mut args=base("info","file,pipe");local_input(&mut args,&file,format)?;add(&mut args,&["-map","0:a:0","-vn","-sn","-dn","-c","copy","-frames:a","1","-f","null","-"]);
    let out=run(&args,None,1024,Duration::from_secs(8),512*1024*1024,&||false,None);for a in &mut args{crate::config::wipe(a)}
    let mut out=out.ok()?;let result=media_input::playback_probe(&out.stderr).filter(|x|x.audio).and_then(|x|x.seconds).filter(|s|s.is_finite()&&*s>0.&&*s<=86400.);crate::config::wipe(&mut out.stderr);for b in &mut out.stdout{unsafe{std::ptr::write_volatile(b,0)}}result.map(|s|s.ceil()as i32)
}
