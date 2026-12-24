//! Typed TDLib input media. Original documents always refer to the unmodified
//! local path. Bounded ISO-BMFF inspection reads headers, never video pixels.
use serde_json::{json,Value};
use std::io::{Read,Seek,SeekFrom};

#[derive(Clone,Copy,Debug,PartialEq,Eq,Default)]
pub enum Kind {#[default] Document,Photo,Video,Animation,Audio,Voice,VideoNote}
impl Kind {
    pub fn parse(s:&str)->Self{match s{"photo"=>Self::Photo,"video"=>Self::Video,"animation"=>Self::Animation,"audio"=>Self::Audio,"voice"=>Self::Voice,"video_note"=>Self::VideoNote,_=>Self::Document}}
    pub fn key(self)->&'static str{match self{Self::Document=>"document",Self::Photo=>"photo",Self::Video=>"video",Self::Animation=>"animation",Self::Audio=>"audio",Self::Voice=>"voice",Self::VideoNote=>"video_note"}}
    pub fn label(self)->&'static str{match self{Self::Document=>"Оригинал",Self::Photo=>"Фото · сжатие Telegram",Self::Video=>"Видео",Self::Animation=>"GIF",Self::Audio=>"Аудио",Self::Voice=>"Голосовое",Self::VideoNote=>"Видеосообщение"}}
    pub fn compatible(self,other:Self)->bool{matches!((self,other),(Self::Photo|Self::Video,Self::Photo|Self::Video)|(Self::Document,Self::Document)|(Self::Audio,Self::Audio))}
    pub fn caption(self)->bool{self!=Self::VideoNote}
    pub fn spoiler(self)->bool{matches!(self,Self::Photo|Self::Video|Self::Animation)}
}
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub struct Info{pub width:i32,pub height:i32,pub duration:i32,pub h264:bool,pub waveform:Option<[u8;63]>}
impl Info {
    pub fn from_json(v:&Value)->Self{Self{width:v["w"].as_i64().unwrap_or_default().clamp(0,16384) as i32,height:v["h"].as_i64().unwrap_or_default().clamp(0,16384) as i32,duration:v["duration"].as_i64().unwrap_or_default().clamp(0,86400) as i32,h264:v["h264"]==true,waveform:v["waveform"].as_str().and_then(|s|crate::calls_data::b64_decode(s,63)).and_then(|b|b.try_into().ok())}}
    pub fn json(self)->Value{json!({"w":self.width,"h":self.height,"duration":self.duration,"h264":self.h264,"waveform":self.waveform.map(|w|crate::calls_data::b64_encode(&w))})}
}
pub fn request(chat:i64,path:&str,caption:&str,kind:Kind,info:Info,spoiler:bool,seq:u64,reply:i64)->Value{
    let f=json!({"@type":"inputFileLocal","path":path});
    let caption=json!({"@type":"formattedText","text":caption,"entities":[]});
    let content=match kind{
        Kind::Photo=>json!({"@type":"inputMessagePhoto","photo":{"@type":"inputPhoto","photo":f,"thumbnail":null,"video":null,"added_sticker_file_ids":[],"width":info.width,"height":info.height},
            "caption":caption,"show_caption_above_media":false,"self_destruct_type":null,"has_spoiler":spoiler}),
        Kind::Video=>json!({"@type":"inputMessageVideo","video":{"@type":"inputVideo","video":f,"thumbnail":null,"cover":null,"start_timestamp":0,"added_sticker_file_ids":[],"duration":info.duration,"width":info.width,"height":info.height,"supports_streaming":false},
            "caption":caption,"show_caption_above_media":false,"self_destruct_type":null,"has_spoiler":spoiler}),
        Kind::Animation=>json!({"@type":"inputMessageAnimation","animation":{"@type":"inputAnimation","animation":f,"thumbnail":null,"added_sticker_file_ids":[],"duration":info.duration,"width":info.width,"height":info.height},
            "caption":caption,"show_caption_above_media":false,"has_spoiler":spoiler}),
        Kind::Audio=>json!({"@type":"inputMessageAudio","audio":{"@type":"inputAudio","audio":f,"album_cover_thumbnail":null,"duration":info.duration,"title":"","performer":""},"caption":caption}),
        Kind::Voice=>json!({"@type":"inputMessageVoiceNote","voice_note":{"@type":"inputVoiceNote","voice_note":f,"duration":info.duration,"waveform":info.waveform.map(|w|crate::calls_data::b64_encode(&w)).unwrap_or_default()},"caption":caption,"self_destruct_type":null}),
        Kind::VideoNote=>json!({"@type":"inputMessageVideoNote","video_note":{"@type":"inputVideoNote","video_note":f,"thumbnail":null,"duration":info.duration,"length":info.width},"self_destruct_type":null}),
        Kind::Document=>json!({"@type":"inputMessageDocument","document":{"@type":"inputDocument","document":f,"thumbnail":null,"disable_content_type_detection":true},"caption":caption}),
    };
    let mut req=json!({"@type":"sendMessage","chat_id":chat,"input_message_content":content,"options":{"@type":"messageSendOptions","allow_paid_broadcast":false,"paid_message_star_count":0},"@extra":{"op":"send","seq":seq,"chat":chat}});
    if reply>0{req["reply_to"]=json!({"@type":"inputMessageReplyToMessage","message_id":reply,"quote":null,"checklist_task_id":0,"poll_option_id":""});}
    req
}
fn u32b(b:&[u8])->Option<u32>{Some(u32::from_be_bytes(b.get(..4)?.try_into().ok()?))}
fn u64b(b:&[u8])->Option<u64>{Some(u64::from_be_bytes(b.get(..8)?.try_into().ok()?))}
fn boxes<R:Read+Seek>(r:&mut R,start:u64,end:u64,limit:&mut usize,mut f:impl FnMut(&mut R,[u8;4],u64,u64,&mut usize)->Option<()>)->Option<()>{
    let mut at=start;
    while at.checked_add(8)?<=end{
        if *limit==0{return None}
        *limit-=1;
        r.seek(SeekFrom::Start(at)).ok()?;
        let mut h=[0;16];r.read_exact(&mut h[..8]).ok()?;
        let ty=h[4..8].try_into().ok()?;
        let (size,header)=match u32b(&h)?{0=>(end-at,8),1=>{r.read_exact(&mut h[8..16]).ok()?;(u64b(&h[8..])?,16)},n=>(n as u64,8)};
        let next=at.checked_add(size)?;
        if size<header||next>end{return None}
        f(r,ty,at+header,next,limit)?;
        at=next;
    }
    Some(())
}
fn prefix<R:Read+Seek>(r:&mut R,start:u64,end:u64,n:usize)->Option<Vec<u8>>{
    if end.checked_sub(start)?<n as u64{return None}
    r.seek(SeekFrom::Start(start)).ok()?;let mut b=vec![0;n];r.read_exact(&mut b).ok()?;Some(b)
}
fn seconds(b:&[u8])->Option<i32>{
    let (scale,dur)=match b.first().copied()?{0=>(u32b(b.get(12..)?)?,u32b(b.get(16..)?)? as u64),1=>(u32b(b.get(20..)?)?,u64b(b.get(24..)?)?),_=>return None};
    if scale==0{return None}Some(dur.div_ceil(scale as u64).min(86400) as i32)
}
fn scan_stsd<R:Read+Seek>(r:&mut R,start:u64,end:u64,limit:&mut usize,info:&mut Info)->Option<()>{
    let b=prefix(r,start,end,8)?;
    if u32b(&b[4..])?==0{return Some(())}
    boxes(r,start+8,end,limit,|_,ty,_,_,_|{if matches!(&ty,b"avc1"|b"avc3"){info.h264=true;}Some(())})
}
fn scan_track<R:Read+Seek>(r:&mut R,start:u64,end:u64,limit:&mut usize)->Option<Info>{
    let mut info=Info::default();let mut video=false;
    boxes(r,start,end,limit,|r,ty,a,b,l|{
        match &ty{
            b"tkhd"=>{
                let n=b.checked_sub(a)?;if n>=8{
                    let p=prefix(r,b-8,b,8)?;
                    info.width=(u32b(&p[..4])?>>16).min(16384) as i32;
                    info.height=(u32b(&p[4..])?>>16).min(16384) as i32;
                }
            },
            b"mdia"=>{boxes(r,a,b,l,|r,ty,a,b,l|{
                match &ty{
                    b"hdlr"=>{video=prefix(r,a,b,12)?.get(8..12)==Some(b"vide");}
                    b"mdhd"=>{let n=((b-a).min(32)) as usize;if let Some(p)=prefix(r,a,b,n){info.duration=seconds(&p).unwrap_or_default();}}
                    b"minf"=>{boxes(r,a,b,l,|r,ty,a,b,l|{
                        if &ty==b"stbl"{ boxes(r,a,b,l,|r,ty,a,b,l|{if &ty==b"stsd"{scan_stsd(r,a,b,l,&mut info)?;}Some(())})?;}
                        Some(())
                    })?;}
                    _=>{}
                }
                Some(())
            })?;}
            _=>{}
        }
        Some(())
    })?;
    if !video{info.width=0;info.height=0;info.h264=false;}Some(info)
}
pub fn probe_mp4(path:&str)->Option<Info>{
    if path.starts_with(r"\\")||path.starts_with("//"){return None}
    let mut f=std::fs::File::open(path).ok()?;let len=f.metadata().ok()?.len();
    mp4(&mut f,len)
}
fn mp4<R:Read+Seek>(r:&mut R,len:u64)->Option<Info>{
    let mut limit=16384;let mut is_mp4=false;let mut main=Info::default();let mut duration=0;
    boxes(r,0,len,&mut limit,|r,ty,a,b,l|{
        match &ty{
            b"ftyp"=>is_mp4=true,
            b"moov"=>{boxes(r,a,b,l,|r,ty,a,b,l|{
                match &ty{
                    b"mvhd"=>{let n=((b-a).min(32)) as usize;if let Some(p)=prefix(r,a,b,n){duration=seconds(&p).unwrap_or_default();}}
                    b"trak"=>{let info=scan_track(r,a,b,l)?;if info.width>0&&info.height>0&&(main.width==0||info.h264){main=info;}else if main.width==0{main.duration=main.duration.max(info.duration);}}
                    _=>{}
                }Some(())
            })?;}
            _=>{}
        }Some(())
    })?;
    if !is_mp4{return None}
    if main.duration==0{main.duration=duration}
    Some(main)
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn compatible_and_exact_input_types(){
        assert!(Kind::Photo.compatible(Kind::Video));
        assert!(!Kind::Photo.compatible(Kind::Audio));
        assert!(!Kind::Animation.compatible(Kind::Animation));
        for (k,ty) in [(Kind::Video,"inputMessageVideo"),(Kind::Voice,"inputMessageVoiceNote"),(Kind::VideoNote,"inputMessageVideoNote"),(Kind::Audio,"inputMessageAudio"),(Kind::Animation,"inputMessageAnimation"),(Kind::Document,"inputMessageDocument")]{
            let r=request(7,"C:\\actual\\original.mp4","caption",k,Info{width:480,height:480,duration:3,h264:true,..Default::default()},true,9,10);
            assert_eq!(r["input_message_content"]["@type"],ty);
            assert_eq!(r["@extra"]["seq"],9);assert_eq!(r["reply_to"]["message_id"],10);
        }
    }
    #[test]fn malformed_mp4_is_bounded(){
        let mut bad=std::io::Cursor::new([0,0,0,4,b'f',b't',b'y',b'p']);
        assert!(mp4(&mut bad,8).is_none());
    }
}

/// Remove explicit EXIF/XMP/IPTC/comment metadata while preserving compressed
/// JPEG scan bytes, or just PNG EXIF/text chunks. ICC profiles and critical
/// image chunks are retained. The source path is never modified.
pub fn strip_metadata(data:&[u8])->Option<Vec<u8>>{
    if data.len()>32*1024*1024{return None}
    if data.starts_with(b"\xff\xd8"){
        let mut out=vec![0xff,0xd8];let mut at=2;
        for _ in 0..4096{
            let begin=at;
            if *data.get(at)?!=0xff{return None}
            while data.get(at)==Some(&0xff){at+=1;}
            let marker=*data.get(at)?;at+=1;
            if marker==0xd9{
                // EOI terminates the image; trailing metadata/junk is omitted intentionally.
                out.extend_from_slice(data.get(begin..at)?);
                return Some(out)
            }
            if marker==0||marker==0xd8||marker==1||(0xd0..=0xd7).contains(&marker){return None}
            let len=u16::from_be_bytes(data.get(at..at+2)?.try_into().ok()?) as usize;
            if len<2{return None}
            let end=at.checked_add(len)?;
            let bytes=data.get(begin..end)?;
            // APP1 is EXIF/XMP, APP13 IPTC, COM comment.
            if !matches!(marker,0xe1|0xed|0xfe){out.extend_from_slice(bytes);}
            at=end;
            if marker==0xda{
                // Preserve entropy-coded scans (including escaped 0xff and RST)
                // byte-for-byte, continue inspecting markers between progressive scans.
                let scan=at;
                loop{
                    let rest=data.get(at..)?;
                    let rel=rest.iter().position(|&b|b==0xff)?;
                    let marker_at=at.checked_add(rel)?;
                    let mut code=marker_at+1;
                    while data.get(code)==Some(&0xff){code+=1;}
                    match *data.get(code)?{
                        0|0xd0..=0xd7=>{at=code+1;}
                        _=>{out.extend_from_slice(data.get(scan..marker_at)?);at=marker_at;break}
                    }
                }
            }
        }
        None
    }else if data.starts_with(b"\x89PNG\r\n\x1a\n"){
        let mut out=data[..8].to_vec();let mut at=8;
        for _ in 0..16384{
            let len=u32b(data.get(at..at+4)?)? as usize;
            let name=data.get(at+4..at+8)?;
            let end=at.checked_add(12)?.checked_add(len)?;
            let chunk=data.get(at..end)?;
            if !matches!(name,b"eXIf"|b"tEXt"|b"zTXt"|b"iTXt"){out.extend_from_slice(chunk);}
            at=end;
            if name==b"IEND"{return (len==0&&at==data.len()).then_some(out)}
        }
        None
    }else{None}
}
#[cfg(test)]mod strip_tests{
    #[test]fn jpg_keeps_scan_and_nonprivate_markers(){
        let src=b"\xff\xd8\xff\xe1\0\x06Exif\xff\xe2\0\x06ICC!\xff\xfe\0\x06text\xff\xda\0\x04\x00\x00\x77\xff\xd9";
        assert_eq!(super::strip_metadata(src).unwrap(),b"\xff\xd8\xff\xe2\0\x06ICC!\xff\xda\0\x04\x00\x00\x77\xff\xd9");
    }
}

// Explicit converted copies only; never change the selected original. The
// cap fits Hadal's encrypted, recoverable temporary-upload snapshots.
pub const VIDEO_COPY_CAP:u64=30*1024*1024;
pub const VIDEO_SOURCE_CAP:u64=1024*1024*1024;
pub const VIDEO_MAX_SECONDS:u32=600;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum VideoQuality{Compact,Balanced,High}
impl VideoQuality{
    pub fn parse(s:&str)->Option<Self>{Some(match s{"480"=>Self::Compact,"720"=>Self::Balanced,"1080"=>Self::High,_=>return None})}
    pub fn key(self)->&'static str{match self{Self::Compact=>"480",Self::Balanced=>"720",Self::High=>"1080"}}
    pub fn max_side(self)->u32{match self{Self::Compact=>854,Self::Balanced=>1280,Self::High=>1920}}
    pub fn bitrate(self,seconds:f64)->Option<u32>{
        if !seconds.is_finite()||seconds<=0.||seconds>f64::from(VIDEO_MAX_SECONDS){return None}
        let wanted=match self{Self::Compact=>650,Self::Balanced=>1400,Self::High=>2800};
        // Reserve headroom for muxing, AAC, actual encoder overshoot.
        let budget=(VIDEO_COPY_CAP as f64*8.*0.84/(seconds+1.)/1000.)as u32;
        let rate=wanted.min(budget.saturating_sub(112));
        (rate>=160).then_some(rate)
    }
    pub fn estimate(self,seconds:f64)->Option<u64>{
        let kbps=self.bitrate(seconds)?+96;
        Some((f64::from(kbps)*1000.*seconds*1.04/8.).ceil()as u64)
    }
}
/// Force the selected ordinary video container. Never auto-detect a playlist,
/// subtitle or network protocol from arbitrary file contents.
pub fn video_demuxer(path:&str)->Option<&'static str>{
    let ext=std::path::Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str(){"mp4"|"m4v"|"mov"=>"mov","webm"|"mkv"=>"matroska","avi"=>"avi","wmv"|"asf"=>"asf","ts"|"mts"|"m2ts"=>"mpegts",_=>return None})
}
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct SourceVideo{pub seconds:f64,pub width:u32,pub height:u32,pub audio:bool}
/// FFmpeg's fixed C-locale diagnostic from a forced local demuxer. This
/// informs the estimate; it is not a trusted security limit (the process has
/// independent time, memory, output caps and post-conversion checks).
pub fn source_video(log:&str)->Option<SourceVideo>{
    let mut in_input=false;let mut duration=None;let mut video=None;let mut audio=false;
    for line in log.lines(){
        if line.starts_with("Input #0,"){in_input=true;continue}
        if line.starts_with("Output #")||line.starts_with("Stream mapping:"){break}
        if !in_input {continue}
        if let Some(v)=line.trim_start().strip_prefix("Duration: "){
            let t=v.split(',').next()?.trim();let mut parts=t.split(':');
            let h=parts.next()?.parse::<u32>().ok()?;let m=parts.next()?.parse::<u32>().ok()?;
            let s=parts.next()?.parse::<f64>().ok()?;
            if m>=60||s<0.||s>=60.||!s.is_finite()||parts.next().is_some(){return None}
            duration=Some(f64::from(h)*3600.+f64::from(m)*60.+s);
        }
        let line=line.trim_start();
        if line.starts_with("Stream #0:"){
            if line.contains(": Audio: "){audio=true;}
            if video.is_none()&&!line.contains("(attached pic)")&&line.contains(": Video: "){
                for word in line.split_ascii_whitespace(){
                    let word=word.trim_matches(|c:char|!c.is_ascii_digit()&&c!='x');
                    let Some((w,h))=word.split_once('x')else{continue};
                    let (Ok(w),Ok(h))=(w.parse::<u32>(),h.parse::<u32>())else{continue};
                    if (16..=8192).contains(&w)&&(16..=8192).contains(&h){video=Some((w,h));break}
                }
            }
        }
    }
    let seconds=duration?;let (width,height)=video?;
    (seconds.is_finite()&&seconds>0.).then_some(SourceVideo{seconds,width,height,audio})
}

#[cfg(test)]
mod video_copy_tests{
    use super::*;
    #[test]fn quality_caps_and_explicit_formats(){
        assert_eq!(VideoQuality::High.bitrate(4.),Some(2800));
        assert!(VideoQuality::High.bitrate(600.).unwrap()<600);
        assert!(VideoQuality::High.estimate(600.).unwrap()<VIDEO_COPY_CAP);
        assert_eq!(VideoQuality::High.bitrate(601.),None);
        assert_eq!(video_demuxer("test.MOV"),Some("mov"));
        assert_eq!(video_demuxer("test.webm"),Some("matroska"));
        assert_eq!(video_demuxer("evil.m3u8"),None);
    }
    #[test]fn probe_has_real_video_duration_and_audio(){
        let text="Input #0, matroska,webm, from 'test.webm':\n  Duration: 00:01:02.30, start: 0.000000, bitrate: 300 kb/s\n  Stream #0:0: Video: vp9, yuv420p, 1080x1920, 30 fps\n  Stream #0:1: Audio: opus, 48000 Hz, stereo\nStream mapping:\nOutput #0\n";
        let p=source_video(text).unwrap();
        assert_eq!((p.width,p.height,p.audio),(1080,1920,true));assert!((p.seconds-62.3).abs()<0.01);
        assert!(source_video(&text.replace("Duration: 00:01:02.30","Duration: N/A")).is_none());
        assert!(source_video(&text.replace("1080x1920","80000x20000")).is_none());
    }
}

/// Bounded playback helper uses only known local demuxers. Header recognition
/// handles TDLib cache paths without a filename extension, but never opens a
/// playlist, attachment protocol or arbitrary inferred demuxer.
pub fn playback_demuxer(path:&str,head:&[u8],video:bool)->Option<&'static str>{
    let ext=std::path::Path::new(path).extension().and_then(|e|e.to_str()).unwrap_or_default().to_ascii_lowercase();
    let safe_ext=match ext.as_str(){
        "mp4"|"m4v"|"mov"|"3gp"|"3g2"|"m4a"|"m4b"=>Some("mov"),
        "webm"|"mkv"|"mka"=>Some("matroska"),"avi"=>Some("avi"),"wmv"|"asf"|"wma"=>Some("asf"),
        "ts"|"mts"|"m2ts"=>Some("mpegts"),
        "ogg"|"oga"|"opus"|"ogv"=>Some("ogg"),
        "wav"|"wave"=>Some("wav"),"mp3"=>Some("mp3"),"aac"=>Some("aac"),"flac"=>Some("flac"),
        "ac3"=>Some("ac3"),"eac3"=>Some("eac3"),"amr"=>Some("amr"),
        "aif"|"aiff"|"aifc"=>Some("aiff"),"ape"=>Some("ape"),"wv"=>Some("wv"),
        // Reject conventionally non-media sources even if purported contents
        // happen to contain a recognized signature.
        "m3u"|"m3u8"|"pls"|"url"|"sdp"|"xml"|"ffconcat"|"mhtml"|"html"=>return None,
        _=>None,
    };
    let magic=if head.starts_with(b"OggS"){Some("ogg")}
    else if head.starts_with(b"fLaC"){Some("flac")}
    else if head.starts_with(&[0x1a,0x45,0xdf,0xa3]){Some("matroska")}
    else if matches!(head.get(..4),Some(b"RIFF"|b"RF64"))&&head.get(8..12)==Some(b"WAVE"){Some("wav")}
    else if head.get(..4)==Some(b"RIFF")&&head.get(8..12)==Some(b"AVI "){Some("avi")}
    else if head.get(4..8).is_some_and(|v|matches!(v,b"ftyp"|b"moov"|b"mdat"|b"wide"|b"free")){Some("mov")}
    else if head.starts_with(&[0x30,0x26,0xb2,0x75,0x8e,0x66,0xcf,0x11]){Some("asf")}
    else if head.starts_with(b"#!AMR"){Some("amr")}
    else if head.starts_with(b"FORM")&&matches!(head.get(8..12),Some(b"AIFF"|b"AIFC")){Some("aiff")}
    else if head.starts_with(b"MAC "){Some("ape")}
    else if head.starts_with(b"wvpk"){Some("wv")}
    else if head.first()==Some(&0x47)&&head.get(188)==Some(&0x47)&&head.get(376)==Some(&0x47){Some("mpegts")}
    else if !video&&head.starts_with(b"ID3")&&safe_ext.is_none(){Some("mp3")}
    else{None};
    let format=magic.or(safe_ext)?;
    // The video branch tolerates Ogg/Theora; audio-only files are rejected
    // by the explicit stream probe, not silently treated as video.
    if video&&!matches!(format,"mov"|"matroska"|"avi"|"asf"|"mpegts"|"ogg"){None}else{Some(format)}
}
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct PlaybackProbe{pub seconds:Option<f64>,pub audio:bool,pub video:bool}
/// Fixed C-locale diagnostic from FFmpeg's forced local demuxer. Unknown
/// duration is permitted for complete non-seekable-container inputs; encode
/// itself is bounded and must complete, with no -t/-fs truncation.
pub fn playback_probe(log:&str)->Option<PlaybackProbe>{
    let mut input=false;let mut result=PlaybackProbe{seconds:None,audio:false,video:false};
    for line in log.lines(){
        if line.starts_with("Input #0,"){input=true;continue}
        if line.starts_with("Output #")||line.starts_with("Stream mapping:"){break}
        if !input{continue}
        let line=line.trim_start();
        if let Some(v)=line.strip_prefix("Duration: "){
            let t=v.split(',').next().unwrap_or("").trim();let mut parts=t.split(':');
            if let (Some(h),Some(m),Some(s))=(parts.next().and_then(|v|v.parse::<u32>().ok()),parts.next().and_then(|v|v.parse::<u32>().ok()),parts.next().and_then(|v|v.parse::<f64>().ok())){
                if m<60&&(0. ..60.).contains(&s)&&parts.next().is_none(){
                    let total=f64::from(h)*3600.+f64::from(m)*60.+s;if total>0.{result.seconds=Some(total);}
                }
            }
        }
        if line.starts_with("Stream #0:"){
            if line.contains(": Audio: "){result.audio=true}
            if line.contains(": Video: ")&&!line.contains("(attached pic)"){result.video=true}
        }
    }
    (input&&(result.audio||result.video)).then_some(result)
}
/// The helper writes a conventional PCM RIFF/WAV, 48 kHz 16-bit one or two
/// channel audio. Read only chunk headers to validate the complete output.
pub fn playback_wav(path:&str)->Option<f64>{
    let mut f=std::fs::File::open(path).ok()?;let len=f.metadata().ok()?.len();
    wav_seconds(&mut f,len)
}
fn wav_seconds<R:Read+Seek>(r:&mut R,len:u64)->Option<f64>{
    let mut head=[0u8;12];r.read_exact(&mut head).ok()?;
    if &head[..4]!=b"RIFF"||&head[8..]!=b"WAVE"{return None}
    let total=u32::from_le_bytes(head[4..8].try_into().ok()?)as u64+8;
    if total!=len{return None}
    let mut rate=None;let mut data=None;let mut at=12u64;
    for _ in 0..128{
        if at+8>len{break}
        let mut chunk=[0u8;8];r.seek(SeekFrom::Start(at)).ok()?;r.read_exact(&mut chunk).ok()?;
        let size=u32::from_le_bytes(chunk[4..].try_into().ok()?)as u64;
        let end=at.checked_add(8)?.checked_add(size)?;if end>len{return None}
        if &chunk[..4]==b"fmt "&&size>=16{
            let mut f=[0u8;16];r.read_exact(&mut f).ok()?;
            let format=u16::from_le_bytes(f[..2].try_into().ok()?);
            let channel=u16::from_le_bytes(f[2..4].try_into().ok()?);
            let hz=u32::from_le_bytes(f[4..8].try_into().ok()?);
            let bytes=u32::from_le_bytes(f[8..12].try_into().ok()?);
            let align=u16::from_le_bytes(f[12..14].try_into().ok()?);
            let bits=u16::from_le_bytes(f[14..16].try_into().ok()?);
            if format!=1||!(1..=2).contains(&channel)||hz!=48000||bits!=16||align!=channel*2||bytes!=hz*u32::from(align){return None}
            rate=Some((bytes,align));
        }else if &chunk[..4]==b"data"{data=Some(size)}
        at=end.checked_add(size%2)?;
    }
    let (rate,align)=rate?;let data=data?;
    if data==0||data%u64::from(align)!=0{return None}
    Some(data as f64/f64::from(rate))
}
#[cfg(test)]mod playback_tests{
    use super::*;
    #[test]fn forced_local_demuxers(){
        assert_eq!(playback_demuxer("cache",b"OggS",false),Some("ogg"));
        assert_eq!(playback_demuxer("message.opus",b"OggS",false),Some("ogg"));
        assert_eq!(playback_demuxer("voice.opus",b"OggS",true),Some("ogg"));
        assert_eq!(playback_demuxer("audio.m4a",b"\0\0\0\x20ftyp",false),Some("mov"));
        assert_eq!(playback_demuxer("playlist.m3u8",b"OggS",false),None);
        assert_eq!(playback_demuxer("test.exe",b"MZ",false),None);
    }
    #[test]fn probe_audio_and_pcm_bounds(){
        let p=playback_probe("Input #0, ogg, from 'voice':\n  Duration: N/A, bitrate: N/A\n  Stream #0:0: Audio: opus, 48000 Hz\nOutput #0, null").unwrap();assert!(p.audio&&!p.video&&p.seconds.is_none());
        let mut b=vec![];b.extend_from_slice(b"RIFF");b.extend_from_slice(&(44+4u32-8).to_le_bytes());b.extend_from_slice(b"WAVEfmt ");b.extend_from_slice(&16u32.to_le_bytes());b.extend_from_slice(&1u16.to_le_bytes());b.extend_from_slice(&2u16.to_le_bytes());b.extend_from_slice(&48000u32.to_le_bytes());b.extend_from_slice(&192000u32.to_le_bytes());b.extend_from_slice(&4u16.to_le_bytes());b.extend_from_slice(&16u16.to_le_bytes());b.extend_from_slice(b"data");b.extend_from_slice(&4u32.to_le_bytes());b.extend_from_slice(&[0;4]);
        let len=b.len()as u64;assert_eq!(wav_seconds(&mut std::io::Cursor::new(b.clone()),len),Some(1./48000.));
        b.pop();assert!(wav_seconds(&mut std::io::Cursor::new(b),len-1).is_none());
    }
}


// Measured waveform for a user's own decoded recording. Reads only bounded
// conventional PCM16 WAV and computes peak magnitude per 1/100 of the clip.
pub fn waveform_pcm_wav(path:impl AsRef<std::path::Path>)->Option<[u8;63]>{
    let mut file=std::fs::File::open(path).ok()?;let len=file.metadata().ok()?.len();waveform_from_pcm(&mut file,len)
}
fn waveform_from_pcm<R:Read+Seek>(r:&mut R,len:u64)->Option<[u8;63]>{
    if len<44||len>128*1024*1024{return None}
    let mut header=[0u8;12];r.read_exact(&mut header).ok()?;
    if &header[..4]!=b"RIFF"||&header[8..]!=b"WAVE"||u64::from(u32::from_le_bytes(header[4..8].try_into().ok()?))+8!=len{return None}
    let mut at=12;let mut channels=None;let mut data=None;
    for _ in 0..128{if at+8>len{break}r.seek(SeekFrom::Start(at)).ok()?;let mut c=[0u8;8];r.read_exact(&mut c).ok()?;let count=u64::from(u32::from_le_bytes(c[4..].try_into().ok()?));let end=at.checked_add(8)?.checked_add(count)?;if end>len{return None}
        if &c[..4]==b"fmt "&&count>=16{let mut f=[0u8;16];r.read_exact(&mut f).ok()?;let format=u16::from_le_bytes(f[..2].try_into().ok()?);let ch=u16::from_le_bytes(f[2..4].try_into().ok()?);let align=u16::from_le_bytes(f[12..14].try_into().ok()?);let bits=u16::from_le_bytes(f[14..16].try_into().ok()?);if format!=1||bits!=16||!(1..=2).contains(&ch)||align!=ch*2{return None}channels=Some(u64::from(ch));}
        else if &c[..4]==b"data"{data=Some((at+8,count));}
        at=end.checked_add(count%2)?;
    }
    let channels=channels?;let (offset,bytes)=data?;let align=channels*2;if bytes==0||bytes%align!=0{return None}
    let frames=bytes/align;r.seek(SeekFrom::Start(offset)).ok()?;let mut peaks=[0u16;100];let mut block=vec![0u8;65536];let mut frame=0u64;
    while frame<frames{let n=(frames-frame).min(block.len()as u64/align)as usize;let bytes=n*align as usize;r.read_exact(&mut block[..bytes]).ok()?;
        for samples in block[..bytes].chunks_exact(align as usize){let i=(frame*100/frames).min(99)as usize;for v in samples.chunks_exact(2){let x=i16::from_le_bytes([v[0],v[1]]).unsigned_abs();peaks[i]=peaks[i].max(x);}frame+=1;}
    }
    let max=peaks.iter().copied().max().unwrap_or(0).max(1);let samples=peaks.map(|p|((u32::from(p)*31+u32::from(max)/2)/u32::from(max))as u8);
    Some(crate::media::pack_waveform(&samples))
}
#[cfg(test)]mod waveform_tests{
    use super::*;
    #[test]fn pcm_peaks_measure_the_source_instead_of_inventing_samples(){
        let mut b=Vec::new();b.extend_from_slice(b"RIFF");b.extend_from_slice(&236u32.to_le_bytes());b.extend_from_slice(b"WAVEfmt ");b.extend_from_slice(&16u32.to_le_bytes());b.extend_from_slice(&1u16.to_le_bytes());b.extend_from_slice(&1u16.to_le_bytes());b.extend_from_slice(&48000u32.to_le_bytes());b.extend_from_slice(&96000u32.to_le_bytes());b.extend_from_slice(&2u16.to_le_bytes());b.extend_from_slice(&16u16.to_le_bytes());b.extend_from_slice(b"data");b.extend_from_slice(&200u32.to_le_bytes());
        for i in 0i16..100{let sample=if i==7{32767i16}else if i==22{16384}else{0};b.extend_from_slice(&sample.to_le_bytes());}
        let len=b.len()as u64;let packed=waveform_from_pcm(&mut std::io::Cursor::new(b),len).unwrap();let samples=crate::media::decode_waveform(&crate::calls_data::b64_encode(&packed));assert_eq!(samples.len(),100);assert_eq!(samples[7],31);assert_eq!(samples[22],16);assert!(samples.iter().enumerate().all(|(i,p)|i==7||i==22||*p==0));
    }
    #[test]fn packed_real_peaks_and_wire_roundtrip(){
        let mut peaks=[0;100];for (i,p) in peaks.iter_mut().enumerate(){*p=(i%32)as u8}
        let wave=crate::media::pack_waveform(&peaks);let coded=crate::calls_data::b64_encode(&wave);
        assert_eq!(crate::media::decode_waveform(&coded),peaks);
        let info=Info{waveform:Some(wave),..Default::default()};assert_eq!(Info::from_json(&info.json()),info);
        assert_eq!(request(1,"C:/voice.wav","",Kind::Voice,info,false,1,0)["input_message_content"]["voice_note"]["waveform"],coded);
        assert!(crate::media::decode_waveform("invalid!").is_empty());assert_eq!(crate::media::decode_waveform("HwQ="),vec![31,0,1]);
    }
}
