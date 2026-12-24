//! Explicit direct media URLs only. An embedded web page's HTML is never
//! interpreted, even to extract a URL. No provider scraping, HLS, DASH,
//! playlists, redirects or credential-bearing URLs enter the native fetcher.
use crate::reader_media_data::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Format {
    Jpeg, Png, Webp, Gif,
    Mp4, Mov, Webm, Mkv, Avi, Wmv, Ts, Ogv,
    Mp3, Wav, M4a, Ogg, Opus, Flac, Aac, Mka, Wma, Aiff, Ac3, Eac3, Amr, Ape, Wv,
}
impl Format {
    fn from_suffix(ext: &str) -> Option<Self> {
        Some(match ext.to_ascii_lowercase().as_str() {
            "jpeg" | "jpg" => Self::Jpeg, "png" => Self::Png, "webp" => Self::Webp,"gif" => Self::Gif,
            "mp4" | "m4v" => Self::Mp4, "mov" => Self::Mov,"webm" => Self::Webm,"mkv" => Self::Mkv,
            "avi" => Self::Avi,"wmv"|"asf"=>Self::Wmv,"ts"|"mts"|"m2ts"=>Self::Ts,"ogv"=>Self::Ogv,
            "mp3" => Self::Mp3, "wav"|"wave" => Self::Wav, "m4a"|"m4b" => Self::M4a,
            "ogg" | "oga" => Self::Ogg, "opus" => Self::Opus, "flac" => Self::Flac,"aac" => Self::Aac,
            "mka"=>Self::Mka,"wma"=>Self::Wma,"aif"|"aiff"|"aifc"=>Self::Aiff,"ac3"=>Self::Ac3,
            "eac3"=>Self::Eac3,"amr"=>Self::Amr,"ape"=>Self::Ape,"wv"=>Self::Wv,_ => return None,
        })
    }
    pub(crate) fn ext(self) -> &'static str { match self {
        Self::Jpeg=>"jpg",Self::Png=>"png",Self::Webp=>"webp",Self::Gif=>"gif",
        Self::Mp4=>"mp4",Self::Mov=>"mov",Self::Webm=>"webm",Self::Mkv=>"mkv",Self::Avi=>"avi",
        Self::Wmv=>"wmv",Self::Ts=>"ts",Self::Ogv=>"ogv",
        Self::Mp3=>"mp3",Self::Wav=>"wav",Self::M4a=>"m4a",Self::Ogg=>"ogg",Self::Opus=>"opus",
        Self::Flac=>"flac",Self::Aac=>"aac",Self::Mka=>"mka",Self::Wma=>"wma",Self::Aiff=>"aiff",
        Self::Ac3=>"ac3",Self::Eac3=>"eac3",Self::Amr=>"amr",Self::Ape=>"ape",Self::Wv=>"wv",
    }}
    pub(crate) fn kind(self) -> Kind { match self {
        Self::Jpeg|Self::Png|Self::Webp => Kind::Photo,
        Self::Gif => Kind::Animation,
        Self::Mp4|Self::Mov|Self::Webm|Self::Mkv|Self::Avi|Self::Wmv|Self::Ts|Self::Ogv => Kind::Video,
        _ => Kind::Audio,
    }}
    pub(crate) fn name(self) -> &'static str { match self.kind() {
        Kind::Photo=>"Изображение", Kind::Animation=>"GIF-анимация",
        Kind::Video=>"Видео", _=>"Аудио",
    }}
    pub(crate) fn limit(self) -> u64 { if self==Self::Webp{return WEBP_MAX_FILE as u64} match self.kind() {
        Kind::Photo => crate::reader_media_data::MAX_PHOTO_BYTES as u64,
        Kind::Animation => 16 * 1024 * 1024,
        Kind::Audio => 128 * 1024 * 1024,
        _ => 512 * 1024 * 1024,
    }}
    pub(crate) fn mime(self) -> &'static str { match self {
        Self::Jpeg=>"image/jpeg",Self::Png=>"image/png",Self::Webp=>"image/webp",Self::Gif=>"image/gif",
        Self::Mp4=>"video/mp4",Self::Mov=>"video/quicktime",Self::Webm=>"video/webm",Self::Mkv=>"video/x-matroska",
        Self::Avi=>"video/x-msvideo",Self::Wmv=>"video/x-ms-wmv",Self::Ts=>"video/mp2t",Self::Ogv=>"video/ogg",
        Self::Mp3=>"audio/mpeg",Self::Wav=>"audio/wav",Self::M4a=>"audio/mp4",Self::Ogg|Self::Opus=>"audio/ogg",
        Self::Flac=>"audio/flac",Self::Aac=>"audio/aac",Self::Mka=>"audio/x-matroska",Self::Wma=>"audio/x-ms-wma",
        Self::Aiff=>"audio/aiff",Self::Ac3=>"audio/ac3",Self::Eac3=>"audio/eac3",Self::Amr=>"audio/amr",
        Self::Ape=>"audio/x-ape",Self::Wv=>"audio/wavpack",
    }}
    fn normalized_mime(v:&str)->String{v.split(';').next().unwrap_or_default().trim().to_ascii_lowercase()}
    pub(crate) fn from_mime(v:&str)->Option<Self>{Some(match Self::normalized_mime(v).as_str(){
        "image/jpeg"=>Self::Jpeg,"image/png"=>Self::Png,"image/webp"=>Self::Webp,"image/gif"=>Self::Gif,
        "video/mp4"|"video/x-m4v"=>Self::Mp4,"video/quicktime"=>Self::Mov,"video/webm"=>Self::Webm,
        "video/x-matroska"|"video/matroska"=>Self::Mkv,"video/x-msvideo"|"video/avi"=>Self::Avi,
        "video/x-ms-wmv"|"video/x-ms-asf"=>Self::Wmv,"video/mp2t"=>Self::Ts,"video/ogg"=>Self::Ogv,
        "audio/mpeg"=>Self::Mp3,"audio/wav"|"audio/x-wav"|"audio/vnd.wave"|"audio/wave"=>Self::Wav,
        "audio/mp4"|"audio/x-m4a"=>Self::M4a,"audio/ogg"=>Self::Ogg,"audio/opus"=>Self::Opus,
        "audio/flac"|"audio/x-flac"=>Self::Flac,"audio/aac"|"audio/aacp"=>Self::Aac,
        "audio/x-matroska"|"audio/matroska"|"audio/webm"=>Self::Mka,"audio/x-ms-wma"=>Self::Wma,
        "audio/aiff"|"audio/x-aiff"=>Self::Aiff,"audio/ac3"=>Self::Ac3,"audio/eac3"=>Self::Eac3,
        "audio/amr"|"audio/amr-wb"=>Self::Amr,"audio/x-ape"=>Self::Ape,"audio/wavpack"|"audio/x-wavpack"=>Self::Wv,
        // application/octet-stream and application/ogg are ambiguous without
        // a known suffix; don't invent a media type for an unknown URL.
        _=>return None,
    })}
    fn family(self)->u32{match self{
        Self::Mp4|Self::Mov|Self::M4a=>100,
        Self::Webm|Self::Mkv|Self::Mka=>101,
        Self::Wmv|Self::Wma=>102,
        Self::Ogg|Self::Ogv|Self::Opus=>103,
        _=>self as u32,
    }}
    pub(crate) fn accepts_mime(self, v: &str) -> bool {
        let v = Self::normalized_mime(v);
        if v == self.mime() || v == "application/octet-stream" || Self::from_mime(&v).is_some_and(|actual|actual.family()==self.family()&&actual.kind()==self.kind()) { return true; }
        matches!((self, v.as_str()),(Self::Ogg|Self::Opus|Self::Ogv,"application/ogg"))
    }
    fn magic_min(self)->usize{match self{Self::Ts=>400,Self::Webp=>24,_=>16}}
    pub(crate) fn accepts_magic(self, b: &[u8]) -> bool {
        // Accept a known self-contained file container, never a playlist,
        // HTML response, SVG, shell link, or remote URI masquerading as media.
        match self {
            Self::Jpeg => b.starts_with(&[0xff,0xd8,0xff]),
            Self::Png => b.starts_with(b"\x89PNG\r\n\x1a\n") && b.get(12..16)==Some(b"IHDR"),
            Self::Webp => b.starts_with(b"RIFF") && b.get(8..12)==Some(b"WEBP"),
            Self::Gif => b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a"),
            Self::Mp4|Self::M4a|Self::Mov => b.get(4..8).is_some_and(|v|matches!(v,b"ftyp"|b"moov"|b"mdat"|b"wide"|b"free")),
            Self::Webm|Self::Mkv|Self::Mka => b.starts_with(&[0x1a,0x45,0xdf,0xa3]),
            Self::Avi=>b.starts_with(b"RIFF")&&b.get(8..12)==Some(b"AVI "),
            Self::Wmv|Self::Wma=>b.starts_with(&[0x30,0x26,0xb2,0x75,0x8e,0x66,0xcf,0x11]),
            Self::Ts=>(b.first()==Some(&0x47)&&b.get(188)==Some(&0x47)&&b.get(376)==Some(&0x47))||(b.get(4)==Some(&0x47)&&b.get(196)==Some(&0x47)&&b.get(388)==Some(&0x47)),
            Self::Mp3 => b.starts_with(b"ID3") || b.first()==Some(&0xff) && b.get(1).is_some_and(|x| (x&0xe0)==0xe0 && (x&0x06)!=0),
            Self::Wav => matches!(b.get(..4),Some(b"RIFF"|b"RF64")) && b.get(8..12)==Some(b"WAVE"),
            Self::Ogg|Self::Opus|Self::Ogv => b.starts_with(b"OggS"),
            Self::Flac => b.starts_with(b"fLaC"),
            Self::Aac => b.first()==Some(&0xff) && b.get(1).is_some_and(|x| x&0xf6==0xf0),
            Self::Aiff=>b.starts_with(b"FORM")&&matches!(b.get(8..12),Some(b"AIFF"|b"AIFC")),
            Self::Ac3|Self::Eac3=>b.starts_with(&[0x0b,0x77]),
            Self::Amr=>b.starts_with(b"#!AMR"),Self::Ape=>b.starts_with(b"MAC "),Self::Wv=>b.starts_with(b"wvpk"),
        }
    }
}

/// Canonical origin and request target, kept separate for WinHttpConnect and
/// WinHttpOpenRequest. Query is passed only to this exact TLS-validated origin.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Source { pub host: String, pub request: String, pub format: Option<Format> }
impl std::fmt::Debug for Source {
    fn fmt(&self, f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {
        f.debug_struct("DirectSource").field("format", &self.format).finish_non_exhaustive()
    }
}
impl Source {
    pub(crate) fn parse(url:&str)->Option<Self> {
        // Only a literal, standard HTTPS URL. No schemes that Windows Shell
        // interprets, internal IP-address literals, local aliases or ports.
        if url.len()>8192 || !url.is_ascii() || url.bytes().any(|b| !(0x21..=0x7e).contains(&b))
            || url.contains(['\\','#','"','<','>','`','{','}']) { return None }
        let rest=url.strip_prefix("https://")?;
        let (authority,tail)=rest.split_once('/')?;
        let host=authority.strip_suffix(":443").unwrap_or(authority).to_ascii_lowercase();
        if host.len()>253 || !host.contains('.') || host.ends_with('.') || host.starts_with('.') || host.contains(['@',':','%']) {return None}
        let labels:Vec<_>=host.split('.').collect();
        if labels.iter().any(|l| l.is_empty() || l.len()>63 || l.starts_with('-') || l.ends_with('-') || !l.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'-')) {return None}
        let tld=*labels.last()?;
        if !(tld.bytes().all(|c|c.is_ascii_alphabetic())||tld.starts_with("xn--")) || matches!(tld,"localhost"|"local"|"internal"|"lan"|"home"|"onion"|"invalid"|"test"|"example") {return None}
        if tail.starts_with('/') || tail.is_empty(){return None}
        // WinHTTP must not normalize malformed escapes or reinterpret them as
        // a different authority. A percent escape in a path/query is allowed.
        for (i,c) in tail.bytes().enumerate(){if c==b'%' {
            let pair=tail.get(i+1..i+3)?;let value=u8::from_str_radix(pair,16).ok()?;
            if value<0x20||value==0x7f||value==b'\\'{return None}
        }}
        let path=tail.split('?').next()?;
        let basename=path.rsplit('/').next()?;
        let suffix=basename.rsplit_once('.').map(|(_,ext)|ext.to_ascii_lowercase());
        if suffix.as_deref().is_some_and(|ext|matches!(ext,"m3u8"|"m3u"|"mpd"|"pls"|"sdp"|"ffconcat"|"html"|"htm"|"mhtml"|"js"|"svg"|"xml"|"url"|"exe"|"zip"|"pdf")){return None}
        // Without a known suffix, the explicitly requested URL may still be a
        // direct tokenized CDN endpoint. Resolve only by actual response MIME
        // after consent; HTML, generic downloads and manifests remain external.
        let format=suffix.as_deref().and_then(Format::from_suffix);
        Some(Self {host,request:format!("/{tail}"),format})
    }
    pub(crate) fn url(&self)->String{ format!("https://{}{}",self.host,self.request) }
}

/// Choose a native codec family from a known suffix or actual media MIME;
/// never infer a format from an HTML or generic octet-stream response to an
/// extensionless URL.
pub(crate) fn resolve_format(hint:Option<Format>,mime:&str)->Result<Format,&'static str>{
    let actual=Format::from_mime(mime);
    // The same container can carry only audio (e.g. audio/webm from a CDN
    // URL ending in .webm). Actual MIME determines the track type when the
    // container family agrees; a mismatched family is never silently accepted.
    let format=match (hint,actual){
        (Some(h),Some(a)) if h.family()==a.family()&&h.kind()!=a.kind()=>Some(a),
        (Some(h),_)=>Some(h),(None,a)=>a,
    }.ok_or("Источник не вернул прямой поддерживаемый медиафайл. Открой исходный веб-объект по явной ссылке.")?;
    if format.accepts_mime(mime){Ok(format)}else{Err("Источник вернул не тот медиаформат: страница или другой тип файла.")}
}

/// Header validation is independent of the network transport and exercised on
/// non-Windows too. Redirect/partial/error responses cannot reach a decoder.
pub(crate) fn validate_headers(format:Format,status:u32,mime:&str,content_length:Option<u64>,encoding:Option<&str>)->Result<(), &'static str> {
    if status != 200 {return Err("Источник не вернул полный файл (переходы по ссылкам не выполняются).")}
    if !format.accepts_mime(mime) {return Err("Источник вернул не тот медиаформат: страница или другой тип файла.")}
    if encoding.is_some_and(|s|!s.trim().eq_ignore_ascii_case("identity")){return Err("Источник вернул неподдерживаемое кодирование данных.")}
    if content_length.is_some_and(|n|n==0||n>format.limit()) {return Err("Размер внешнего медиа превышает допустимый предел или файл пуст.")}
    Ok(())
}

/// State of a streamed response. Presentation updates only for bytes that
/// passed length and (once enough bytes arrived) container signature checks.
/// The final complete-file gate also catches truncated Content-Length bodies.
pub(crate) struct BodyGuard{format:Format,declared:Option<u64>,bytes:u64,head:Vec<u8>,magic_checked:bool}
impl BodyGuard{
    fn check_magic(&self)->Result<(),&'static str>{
        if !self.format.accepts_magic(&self.head){return Err("Содержимое ответа не соответствует заявленному медиаформату.")}
        Ok(())
    }
    pub(crate) fn new(format:Format,declared:Option<u64>)->Self{Self{format,declared,bytes:0,head:Vec::with_capacity(512),magic_checked:false}}
    pub(crate) fn push(&mut self,chunk:&[u8])->Result<u64,&'static str>{
        let n=self.bytes.checked_add(chunk.len()as u64).ok_or("Медиа слишком большое.")?;
        if n>self.format.limit()||self.declared.is_some_and(|t|n>t){return Err("Источник превысил объявленный или допустимый размер файла.")}
        if !self.magic_checked{
            self.head.extend_from_slice(&chunk[..chunk.len().min(512-self.head.len())]);
            if self.head.len()>=self.format.magic_min(){
                self.check_magic()?;
                self.magic_checked=true;
            }
        }
        self.bytes=n;Ok(n)
    }
    pub(crate) fn finish(self)->Result<u64,&'static str>{
        if self.bytes==0||self.declared.is_some_and(|t|t!=self.bytes){return Err("Источник не вернул полный корректный медиафайл.")}
        if !self.magic_checked{self.check_magic()?;}
        Ok(self.bytes)
    }
}

#[cfg(test)] mod tests {
    use super::*;
    #[test] fn exact_destination_and_direct_container() {
        let s=Source::parse("https://MEDIA.Example.org:443/clips/demo.MP4?download=1&token=example").unwrap();
        assert_eq!(s.host,"media.example.org");assert_eq!(s.request,"/clips/demo.MP4?download=1&token=example");assert_eq!(s.format,Some(Format::Mp4));
        assert!(!format!("{s:?}").contains("token"));
        for uri in ["http://media.example.org/a.mp4","https://127.0.0.1/a.mp4","https://localhost/a.mp4","https://a.local/a.mp4","https://a.example:8080/a.mp4","https://good.example@bad.example/a.mp4","https://test.example\\@bad.example/a.mp4","https://a.example/a.m3u8","https://a.example/a.mp4#fragment","https://a.example//bad.mp4","https://a.example/a%z1.mp4","https://a.example/a%0d.mp4","https://a.example/a.svg","https://127.0.0.0x1/a.mp4"]{assert!(Source::parse(uri).is_none(),"{uri}");}
    }
    #[test] fn extensionless_response_requires_actual_supported_media_mime(){
        let source=Source::parse("https://cdn.example.org/download/opaque?token=example").unwrap();assert!(source.format.is_none());
        assert_eq!(resolve_format(source.format,"video/webm; charset=binary"),Ok(Format::Webm));
        assert!(resolve_format(source.format,"text/html").is_err());assert!(resolve_format(source.format,"application/octet-stream").is_err());
        assert!(resolve_format(source.format,"application/vnd.apple.mpegurl").is_err());
        assert!(resolve_format(Some(Format::Mp4),"video/webm").is_err());
        assert_eq!(resolve_format(Some(Format::Avi),"application/octet-stream"),Ok(Format::Avi));
        assert_eq!(resolve_format(None,"audio/x-ms-wma"),Ok(Format::Wma));
        assert_eq!(resolve_format(Some(Format::Webm),"audio/webm"),Ok(Format::Mka));
        assert_eq!(resolve_format(Some(Format::Mp4),"audio/mp4"),Ok(Format::M4a));
        assert!(Source::parse("https://cdn.example.org/player.html").is_none());
    }
    #[test] fn split_chunks_length_overflow_and_invalid_body(){
        let fixture=b"\x00\x00\x00\x18ftypisom000000000000";
        let mut guard=BodyGuard::new(Format::Mp4,Some(fixture.len()as u64));
        for chunk in fixture.chunks(3){guard.push(chunk).unwrap();}
        assert_eq!(guard.finish().unwrap(),fixture.len()as u64);
        let mut truncated=BodyGuard::new(Format::Mp4,Some(99));truncated.push(fixture).unwrap();assert!(truncated.finish().is_err());
        let mut overflow=BodyGuard::new(Format::Mp4,Some(10));assert!(overflow.push(fixture).is_err());
        let mut invalid=BodyGuard::new(Format::Mp4,None);assert!(invalid.push(b"<!doctype html>website").is_err());
        let mut empty=BodyGuard::new(Format::Mp4,None);empty.push(b"abc").unwrap();assert!(empty.finish().is_err());
        let mut animated_webp=b"RIFF\x00\x00\x00\x00WEBPVP8X\x0a\x00\x00\x00\x02\x00\x00\x00".to_vec();
        animated_webp.resize(30,0);assert!(animated_webp_prefix(&animated_webp));let mut still=BodyGuard::new(Format::Webp,None);assert!(still.push(&animated_webp).is_ok());
        let mut ts=vec![0;564];for i in [0,188,376]{ts[i]=0x47;}
        let mut guard=BodyGuard::new(Format::Ts,Some(ts.len()as u64));for chunk in ts.chunks(13){guard.push(chunk).unwrap();}assert_eq!(guard.finish().unwrap(),564);
    }
    #[test] fn verify_header_and_signature_before_playback() {
        assert!(validate_headers(Format::Mp4,200,"video/mp4; charset=binary",Some(20),None).is_ok());
        assert!(validate_headers(Format::Mp4,200,"text/html",Some(20),None).is_err());
        assert!(validate_headers(Format::Mp4,302,"video/mp4",None,None).is_err());
        assert!(validate_headers(Format::Mp4,206,"video/mp4",Some(20),None).is_err());
        assert!(validate_headers(Format::Png,200,"image/png",Some(Format::Png.limit()+1),None).is_err());
        assert!(validate_headers(Format::Png,200,"image/png",None,Some("gzip")).is_err());
        assert!(Format::Mp4.accepts_magic(b"\x00\x00\x00\x18ftypisom"));
        assert!(!Format::Mp4.accepts_magic(b"<html>video</html>"));
        assert!(Format::Webp.accepts_magic(b"RIFF\x00\x00\x00\x00WEBP"));
        assert!(!Format::Webp.accepts_magic(b"RIFF\x00\x00\x00\x00WAVE"));
        assert!(Format::Opus.accepts_magic(b"OggS"));assert!(!Format::Aac.accepts_magic(b"ID3x"));
        assert!(Format::Aac.accepts_magic(&[0xff,0xf1,0x10]));
    }
}

/// The VP8X animation flag is part of the authenticated direct file itself,
/// not a hint from a web page. The full decoder verifies actual frame data.
pub(crate) fn animated_webp_prefix(head:&[u8])->bool{
    head.starts_with(b"RIFF")&&head.get(8..12)==Some(b"WEBP")&&head.get(12..16)==Some(b"VP8X")&&head.get(20).is_some_and(|v|v&2!=0)
}
/// Validate the complete RIFF top-level structure and reconcile animation
/// chunks with the VP8X flag. A malformed file cannot silently become a
/// still-image view merely by omitting or corrupting its animation flag.
pub(crate) fn webp_animation(bytes:&[u8])->Option<bool>{
    if !(20..=WEBP_MAX_FILE).contains(&bytes.len())||!bytes.starts_with(b"RIFF")||bytes.get(8..12)!=Some(b"WEBP"){return None}
    let declared=u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?)as usize;
    if declared.checked_add(8)?!=bytes.len(){return None}
    let mut at=12usize;let mut flagged=false;let mut vp8x=false;let mut anim=false;let mut frames=0usize;let mut chunks=0usize;
    while at<bytes.len(){
        chunks+=1;if chunks>10000{return None}
        let kind=bytes.get(at..at.checked_add(4)?)?;let len=u32::from_le_bytes(bytes.get(at+4..at+8)?.try_into().ok()?)as usize;
        let start=at.checked_add(8)?;let end=start.checked_add(len)?;let payload=bytes.get(start..end)?;
        match kind{
            b"VP8X"=>{if vp8x||len!=10{return None}vp8x=true;flagged=payload[0]&2!=0;}
            b"ANIM"=>{if anim||len!=6{return None}anim=true;}
            b"ANMF"=>{if len<16{return None}frames+=1;if frames>WEBP_MAX_FRAMES{return None}}
            _=>{}
        }
        at=end.checked_add(len&1)?;if at>bytes.len(){return None}
    }
    if flagged!=(anim&&frames>0)||(!flagged&&(anim||frames>0)){return None}
    Some(flagged)
}
pub(crate) const WEBP_MAX_FILE:usize=16*1024*1024;
pub(crate) const WEBP_MAX_PIXELS:usize=24_000_000;
pub(crate) const WEBP_MAX_FRAMES:usize=600;
pub(crate) const WEBP_MAX_EDGE:usize=2048;
/// Pure animation schedule shared by the Windows player and portable tests.
/// WebP timestamps are cumulative frame-end times. Only zero-duration frames
/// get a 1ms minimum; every positive authored duration stays unchanged.
#[derive(Clone,Debug)]
pub(crate) struct AnimationPlan{ends:Vec<u64>,total:u64,loops:u32}
impl AnimationPlan{
    pub(crate) fn new(timestamps:&[u32],loops:u32)->Option<Self>{
        if timestamps.is_empty()||timestamps.len()>WEBP_MAX_FRAMES{return None}
        let mut previous=0u32;let mut total=0u64;let mut ends=Vec::with_capacity(timestamps.len());
        for &end in timestamps{if end>86_400_000{return None}let d=end.checked_sub(previous)?;previous=end;total+=u64::from(d.max(1));ends.push(total);}
        Some(Self{ends,total,loops})
    }
    /// Loop count 0 means forever. A finite file stops on its final frame.
    /// Late timer delivery advances by elapsed time without slowing its loop.
    pub(crate) fn frame(&self,elapsed:u64)->(usize,bool){
        if self.loops!=0&&elapsed>=self.total.saturating_mul(u64::from(self.loops)){return (self.ends.len()-1,true)}
        let within=elapsed%self.total;
        (self.ends.partition_point(|&end|end<=within).min(self.ends.len()-1),false)
    }
}
#[cfg(test)]mod animation_tests{
    use super::*;
    #[test]fn actual_webp_riff_flag_consistency(){
        let actual=include_bytes!("../../vendor/libwebp-anim/synthetic-timing.webp");assert_eq!(webp_animation(actual),Some(true));
        let still=include_bytes!("../../vendor/libwebp-anim/synthetic-still.webp");assert_eq!(webp_animation(still),Some(false));
        let mut malformed=actual.to_vec();malformed[20]&=!2;assert!(webp_animation(&malformed).is_none());
        assert!(webp_animation(&actual[..actual.len()-1]).is_none());
    }
    #[test]fn actual_timestamps_loops_and_late_clock(){
        let plan=AnimationPlan::new(&[30,150,220],2).unwrap();
        for (elapsed,expected) in [(0,(0,false)),(29,(0,false)),(30,(1,false)),(149,(1,false)),(150,(2,false)),(219,(2,false)),(220,(0,false)),(430,(2,false)),(440,(2,true)),(999,(2,true))]{assert_eq!(plan.frame(elapsed),expected)}
        let endless=AnimationPlan::new(&[30,150,220],0).unwrap();assert_eq!(endless.frame(440),(0,false));assert!(AnimationPlan::new(&[10,9],1).is_none());
        let zero=AnimationPlan::new(&[0,0,15],1).unwrap();assert_eq!(zero.frame(0),(0,false));assert_eq!(zero.frame(1),(1,false));assert_eq!(zero.frame(2),(2,false));assert_eq!(zero.frame(17),(2,true));
    }
}


// Globally routable unicast only, excluding special-purpose allocations.
pub(crate) fn public_endpoint(ip:std::net::IpAddr)->bool{
    match ip{
        std::net::IpAddr::V4(ip)=>{
            let [a,b,c,_]=ip.octets();
            !matches!(a,0|10|127|224..=255)
                && !(a==100&&(64..=127).contains(&b))
                && !(a==169&&b==254)
                && !(a==172&&(16..=31).contains(&b))
                && !(a==192&&(b==168||b==0||b==88&&c==99))
                && !(a==198&&(b==18||b==19||b==51&&c==100))
                && !(a==203&&b==0&&c==113)
        }
        std::net::IpAddr::V6(ip)=>{
            let s=ip.segments();
            (s[0]&0xe000)==0x2000 && !(s[0]==0x2001&&(s[1]<0x200||s[1]==0xdb8)) && s[0]!=0x2002 && (s[0]&0xfff0)!=0x3ff0
        }
    }
}
pub(crate) fn pinned_endpoint<I:IntoIterator<Item=std::net::SocketAddr>>(addresses:I)->Option<std::net::IpAddr>{
    let mut first=None;for address in addresses{if !public_endpoint(address.ip()){return None}if first.is_none(){first=Some(address.ip());}}first
}
#[cfg(test)]
mod endpoint_tests{
    use super::*;
    #[test]fn dns_answers_must_all_be_public(){
        for raw in ["127.0.0.1","10.1.2.3","169.254.169.254","192.168.1.1","172.16.1.1","100.64.0.1","::1","::ffff:8.8.8.8","fc00::1","fe80::1","64:ff9b::7f00:1","2002:7f00:1::","2001:db8::1"]{assert!(!public_endpoint(raw.parse().unwrap()),"{raw}");}
        assert!(public_endpoint("8.8.8.8".parse().unwrap()));assert!(public_endpoint("2606:4700:4700::1111".parse().unwrap()));
        assert!(pinned_endpoint(["8.8.8.8:443","127.0.0.1:443"].map(|s|s.parse().unwrap())).is_none());
        assert_eq!(pinned_endpoint(["8.8.8.8:443"].map(|s|s.parse().unwrap())),Some("8.8.8.8".parse().unwrap()));
    }
}
