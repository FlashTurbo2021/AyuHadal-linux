//! Strict, portable release metadata and flat stored ZIP validation.
//! No URLs, filenames or paths are accepted from an unsigned manifest.
use serde_json::Value;
use std::collections::BTreeSet;

pub const REPOSITORY: &str = "kpaakeh/Hadal";
pub const ASSET: &str = "Hadal-update-Windows-x64.zip";
pub const MAX_PACKAGE: u64 = 256 * 1024 * 1024;
pub const FILES: [&str; 8] = [
    "Hadal.exe", "tdjson.dll", "rlottie.dll", "WebView2Loader.dll",
    "ffmpeg.exe", "ntgcalls.dll", "hadal_e2e.dll", "hadal_webp.dll",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub [u16; 4]);
fn number(v: &str) -> Option<u16> {
    if v.is_empty() || (v.len() > 1 && v.starts_with('0')) || !v.bytes().all(|b| b.is_ascii_digit()) { return None }
    v.parse().ok()
}
impl Version {
    pub fn parse_tag(tag: &str) -> Option<Self> {
        let (version, build) = tag.strip_prefix('v')?.split_once("-build.")?;
        let mut v = version.split('.');
        let result = Self([number(v.next()?)?, number(v.next()?)?, number(v.next()?)?, number(build)?]);
        (v.next().is_none() && result.0[3] > 0).then_some(result)
    }
    pub fn installed(value: &str) -> Option<Self> {
        Self::parse_tag(&format!("v{}", value.replace(".build.", "-build.")))
    }
    pub fn tag(self) -> String {
        let [a,b,c,d] = self.0;
        format!("v{a}.{b}.{c}-build.{d}")
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release { pub version: Version, pub digest: [u8;32], pub size:u64 }
impl Release {
    pub fn download_url(&self)->String {
        format!("https://github.com/{REPOSITORY}/releases/download/{}/{}",self.version.tag(),ASSET)
    }
}
/// v1 signed manifests already contain exact SHA-256 + size for all eight
/// members. These deterministic asset names add a differential transport
/// without changing the existing signed flat ZIP or legacy installer format.
pub fn member_asset(name:&str)->Option<String>{FILES.contains(&name).then(||format!("Hadal-member-{name}"))}
#[test]fn member_assets_are_fixed_and_no_path_escapes(){for n in FILES{assert_eq!(member_asset(n),Some(format!("Hadal-member-{n}")));}for n in ["../Hadal.exe","hadal.exe","HadalInstaller.exe","Hadal.exe?x","tdjson.dll/","Hadal.exe.sig"]{assert!(member_asset(n).is_none());}}
pub fn parse_digest(value: &str)->Option<[u8;32]>{
    let s=value.strip_prefix("sha256:")?;
    if s.len()!=64 || !s.bytes().all(|b|b.is_ascii_digit() || (b'a'..=b'f').contains(&b)){return None}
    let mut digest=[0;32];
    for (i,pair) in s.as_bytes().chunks_exact(2).enumerate() {
        digest[i] = u8::from_str_radix(std::str::from_utf8(pair).ok()?,16).ok()?;
    }
    Some(digest)
}
pub fn latest(v:&Value,current:Version)->Result<Option<Release>, &'static str> {
    if v.get("draft").and_then(Value::as_bool)!=Some(false) || v.get("prerelease").and_then(Value::as_bool)!=Some(false){return Err("Релиз не является стабильным")}
    let version=Version::parse_tag(v.get("tag_name").and_then(Value::as_str).ok_or("Нет тега релиза")?).ok_or("Неподдерживаемый тег релиза")?;
    if version<=current { return Ok(None); }
    let assets=v.get("assets").and_then(Value::as_array).ok_or("Нет файлов релиза")?;
    let mut matching=assets.iter().filter(|a| a.get("name").and_then(Value::as_str)==Some(ASSET));
    let a=matching.next().ok_or("Нет пакета обновления")?;
    if matching.next().is_some() {return Err("Дублирование пакетов обновления")}
    if a.get("state").and_then(Value::as_str)!=Some("uploaded") {return Err("Пакет ещё не загружен")}
    let size=a.get("size").and_then(Value::as_u64).filter(|s|*s>0 && *s<=MAX_PACKAGE).ok_or("Неверный размер пакета")?;
    let digest=a.get("digest").and_then(Value::as_str).and_then(parse_digest).ok_or("В GitHub отсутствует SHA-256 пакета")?;
    let rel=Release{version,digest,size};
    if a.get("browser_download_url").and_then(Value::as_str)!=Some(rel.download_url().as_str()){return Err("Адрес пакета не соответствует официальному релизу")}
    Ok(Some(rel))
}
/// GitHub release notes are display-only and not trusted release metadata.
pub fn release_notes(v:&Value)->String{
    let Some(body)=v["body"].as_str()else{return String::new()};
    let clean=body.chars().filter(|c|matches!(c,'\n'|'\t')||!c.is_control()&&!matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{200e}'|'\u{200f}')).take(6000).collect::<String>();
    let clean=clean.lines().take(100).map(|row| row.trim_start_matches('#').trim()).collect::<Vec<_>>().join("\n");
    if body.chars().count()>6000{format!("{clean}\n… (сокращено)")}else{clean}
}
/// Only previously released unsigned 0.0.1 builds may be used for ownership
/// recovery, not for updates or new installations. A release carrying either
/// signature asset must be validated by the signed path, even if malformed.
pub fn legacy_unsigned_allowed(version:Version)->bool{
    version.0[..3]==[0,0,1] && (1..=18).contains(&version.0[3])
}
pub fn legacy_unsigned_release(v:&Value,version:Version)->Option<Release>{
    if !legacy_unsigned_allowed(version){return None}
    let rel=latest(v,Version([0,0,0,0])).ok()??;
    if rel.version!=version{return None}
    for asset in v.get("assets")?.as_array()?{
        let name=asset.get("name")?.as_str()?;
        if name.eq_ignore_ascii_case("Hadal-update-Windows-x64.manifest")||
            name.eq_ignore_ascii_case("Hadal-update-Windows-x64.sig"){return None}
    }
    Some(rel)
}
// Redirects only to the exact HTTPS release CDN hostnames GitHub uses; never
// follow redirects for metadata or redirect to another repository.
pub fn cdn(url:&str)->Option<(&str,&str)>{
    if url.len()>16384 || !url.bytes().all(|b|b.is_ascii_alphanumeric()||b"-._~!$&'()*+,;=:@/?%[]".contains(&b)){return None}
    let bytes=url.as_bytes();
    if bytes.iter().enumerate().any(|(i,b)|*b==b'%'&&!bytes.get(i+1..i+3).is_some_and(|p|p.iter().all(u8::is_ascii_hexdigit))){return None}
    let u=url.strip_prefix("https://")?;
    let (host,_path)=u.split_once('/')?;
    if !matches!(host,"release-assets.githubusercontent.com"|"objects.githubusercontent.com"|"github-releases.githubusercontent.com"){return None}
    let path=&u[host.len()..];
    if path.len()<2 || path.starts_with("//"){return None}
    Some((host,path))
}

fn u16le(b:&[u8],p:usize)->Option<u16>{Some(u16::from_le_bytes(b.get(p..p.checked_add(2)?)?.try_into().ok()?))}
fn u32le(b:&[u8],p:usize)->Option<u32>{Some(u32::from_le_bytes(b.get(p..p.checked_add(4)?)?.try_into().ok()?))}
fn n32(b:&[u8],p:usize)->Option<usize>{Some(u32le(b,p)? as usize)}
use std::io::{self, Read, Seek, SeekFrom, Write};
fn crc_table()->[u32;256]{
    let mut table=[0u32;256];
    for i in 0..256{let mut n=i as u32;for _ in 0..8{n=if n&1==1{(n>>1)^0xedb88320}else{n>>1}}table[i]=n;}
    table
}
fn crc_chunk(mut crc:u32, bytes:&[u8], table:&[u32;256])->u32{
    for b in bytes {crc=(crc>>8)^table[((crc^u32::from(*b))&255)as usize];}
    crc
}
#[cfg(test)]
fn crc32(bytes:&[u8])->u32{!crc_chunk(!0,bytes,&crc_table())}
#[derive(Debug)]
pub struct StoredEntry{pub name:&'static str,pub size:u64,body:u64,crc:u32}
fn read_at(r:&mut (impl Read+Seek),offset:u64,buf:&mut [u8])->Option<()>{
    r.seek(SeekFrom::Start(offset)).ok()?;
    r.read_exact(buf).ok()
}
/// Validate the exact flat ZIP_STORED structure before creating any files.
/// Every header read is bounded (fixed stack buffers); every payload extent
/// is disjoint and covers the archive precisely. CRC is checked while copying.
pub fn stored_entries(r:&mut (impl Read+Seek))->Option<Vec<StoredEntry>>{
    let len=r.seek(SeekFrom::End(0)).ok()?;
    if !(22..=MAX_PACKAGE).contains(&len){return None}
    let end=len-22;
    let mut e=[0;22];read_at(r,end,&mut e)?;
    if u32le(&e,0)?!=0x06054b50 || u16le(&e,4)?!=0 || u16le(&e,6)?!=0
        || u16le(&e,8)? as usize!=FILES.len() || u16le(&e,10)? as usize!=FILES.len()
        || u16le(&e,20)?!=0{return None}
    let central=u32le(&e,16)? as u64;
    if central.checked_add(u32le(&e,12)? as u64)?!=end{return None}
    let mut at=central;
    let mut names=BTreeSet::new();
    let mut ranges=Vec::new();
    let mut result=Vec::new();
    for _ in FILES {
        let mut c=[0;46];if at+46>end{return None}read_at(r,at,&mut c)?;
        if u32le(&c,0)?!=0x02014b50{return None}
        let made=u16le(&c,4)?;let flags=u16le(&c,8)?;let method=u16le(&c,10)?;
        let crc=u32le(&c,16)?;let size=u32le(&c,24)? as u64;
        let name_len=u16le(&c,28)? as usize;
        let attr=u32le(&c,38)?;let local=u32le(&c,42)? as u64;
        if flags!=0 || method!=0 || size==0 || size!=u32le(&c,20)? as u64
            || name_len==0 || name_len>64 || u16le(&c,30)?!=0 || u16le(&c,32)?!=0
            || u16le(&c,34)?!=0 || attr&0x10!=0{return None}
        if made>>8==3 && !matches!((attr>>16)&0xf000,0|0x8000){return None}
        let next=at+46+name_len as u64;
        if next>end{return None}
        let mut name_bytes=[0;64];read_at(r,at+46,&mut name_bytes[..name_len])?;
        let name=*FILES.iter().find(|f|f.as_bytes()==&name_bytes[..name_len])?;
        if !names.insert(name){return None}
        let mut l=[0;30];if local+30>central{return None}read_at(r,local,&mut l)?;
        if u32le(&l,0)?!=0x04034b50 || u16le(&l,6)?!=flags || u16le(&l,8)?!=method
            || u32le(&l,14)?!=crc || u32le(&l,18)? as u64!=size || u32le(&l,22)? as u64!=size
            || u16le(&l,26)? as usize!=name_len || u16le(&l,28)?!=0{return None}
        let body=local+30+name_len as u64;
        let finish=body.checked_add(size)?;
        if finish>central{return None}
        read_at(r,local+30,&mut name_bytes[..name_len])?;
        if &name_bytes[..name_len]!=name.as_bytes(){return None}
        // PE signature and architecture are checked without reading the whole
        // image or allocating according to its untrusted e_lfanew.
        let mut dos=[0;64];if size<64{return None}read_at(r,body,&mut dos)?;
        let pe=u32le(&dos,60)? as u64;
        if &dos[..2]!=b"MZ" || !(64..=1024*1024).contains(&pe) || pe+26>size{return None}
        let mut header=[0;26];read_at(r,body+pe,&mut header)?;
        if &header[..4]!=b"PE\0\0" || u16le(&header,4)?!=0x8664 || u16le(&header,24)?!=0x20b
            || !u16le(&header,22).is_some_and(|v|v&2!=0 && (v&0x2000!=0)==name.ends_with(".dll")){return None}
        ranges.push((local,finish));result.push(StoredEntry{name,size,body,crc});at=next;
    }
    if at!=end || names.len()!=FILES.len(){return None}
    ranges.sort_unstable();let mut cursor=0;
    for (start,finish) in ranges {if start!=cursor{return None}cursor=finish;}
    (cursor==central).then_some(result)
}
impl StoredEntry{
    /// Re-read the bounded extent of a previously CRC-validated member to
    /// hash it. The caller must retain the exact same locked archive handle.
    pub fn payload<'a,R:Read+Seek>(&self,r:&'a mut R)->io::Result<io::Take<&'a mut R>>{
        r.seek(SeekFrom::Start(self.body))?;Ok(r.take(self.size))
    }
    /// Copy only into an unpublished staging file. Caller must compare its
    /// signed SHA-256 before publication; failure/cancellation discards stage.
    pub fn copy_to(&self,r:&mut (impl Read+Seek),out:&mut impl Write,mut cancelled:impl FnMut()->bool)->io::Result<()>{
        r.seek(SeekFrom::Start(self.body))?;
        let mut left=self.size;
        let mut buf=[0;65536];let table=crc_table();let mut crc=!0;
        while left>0{
            if cancelled(){return Err(io::Error::new(io::ErrorKind::Interrupted,"cancelled"))}
            let n=left.min(buf.len() as u64) as usize;
            r.read_exact(&mut buf[..n])?;
            crc=crc_chunk(crc,&buf[..n],&table);
            out.write_all(&buf[..n])?;
            left-=n as u64;
        }
        if !crc!=self.crc{return Err(io::Error::new(io::ErrorKind::InvalidData,"ZIP member CRC mismatch"))}
        Ok(())
    }
}
#[cfg(test)]
#[derive(Debug)]
pub struct Entry<'a>{pub name:&'static str,pub bytes:&'a[u8]}
#[cfg(test)]
pub fn entries(bytes:&[u8])->Option<Vec<Entry<'_>>>{
    let mut r=io::Cursor::new(bytes);
    stored_entries(&mut r)?.into_iter().map(|e|{
        e.copy_to(&mut r,&mut io::sink(),||false).ok()?;
        Some(Entry{name:e.name,bytes:bytes.get(e.body as usize..(e.body+e.size) as usize)?})
    }).collect()
}
pub fn pe_x64(b:&[u8], dll:bool)->bool{
    let Some(pe)=n32(b,0x3c)else{return false};
    if b.get(0..2)!=Some(b"MZ") || pe<64 || pe>1024*1024 || b.get(pe..pe.saturating_add(4))!=Some(b"PE\0\0"){return false}
    u16le(b,pe+4)==Some(0x8664) && u16le(b,pe+24)==Some(0x020b)
        && u16le(b,pe+22).is_some_and(|v|v&0x2!=0 && (v&0x2000!=0)==dll)
}

#[cfg(test)]
mod tests{
    use super::*;
    use serde_json::json;
    #[test] fn next_product_version_with_reset_build_is_newer(){let a=Version::parse_tag("v0.0.1-build.19").unwrap();let b=Version::parse_tag("v0.0.2-build.1").unwrap();assert!(b>a);assert_eq!(Version::installed("0.0.2.build.1"),Some(b));assert!(!legacy_unsigned_allowed(b));}
    #[test] fn versions(){assert!(Version::parse_tag("v0.0.1-build.16")>Version::parse_tag("v0.0.1-build.9"));assert_eq!(Version::installed("0.0.1.build.16"),Version::parse_tag("v0.0.1-build.16"));for s in ["v0.0.1-build.016","v0.0.1-build.0","0.0.1-build.16","v0.0.1-build.65536","v0.0.1-build.16-rc","v0.0.1.1-build.16","v+0.0.1-build.1"]{assert!(Version::parse_tag(s).is_none(),"{s}");}}
    fn release()->Value{json!({"draft":false,"prerelease":false,"tag_name":"v0.0.1-build.17","assets":[{"name":ASSET,"state":"uploaded","size":1000,"digest":format!("sha256:{}","ab".repeat(32)),"browser_download_url":format!("https://github.com/{REPOSITORY}/releases/download/v0.0.1-build.17/{ASSET}")}]})}
    #[test]fn release_guard(){let current=Version([0,0,1,16]);let v=release();assert_eq!(latest(&v,current).unwrap().unwrap().digest,[0xab;32]);assert_eq!(latest(&v,Version([0,0,1,17])).unwrap(),None);for (key,bad) in [("digest",json!(null)),("digest",json!("sha256:ABC")),("browser_download_url",json!("https://evil.invalid/x")),("size",json!(MAX_PACKAGE+1)),("state",json!("new"))]{let mut v=release();v["assets"][0][key]=bad;assert!(latest(&v,current).is_err());}let mut x=release();x["prerelease"]=json!(true);assert!(latest(&x,current).is_err());}
    #[test]fn unsigned_legacy_ownership_only(){
        let v=release();let old=Version([0,0,1,17]);
        assert_eq!(legacy_unsigned_release(&v,old).unwrap().version,old);
        for bad in [Version([0,0,1,19]),Version([0,0,1,20]),Version([0,0,2,1]),Version([0,0,1,0])]{assert!(!legacy_unsigned_allowed(bad));assert!(legacy_unsigned_release(&v,bad).is_none());}
        let mut newer=v.clone();newer["tag_name"]=json!("v0.0.1-build.19");
        newer["assets"][0]["browser_download_url"]=json!(format!("https://github.com/{REPOSITORY}/releases/download/v0.0.1-build.19/{ASSET}"));
        assert!(latest(&newer,Version([0,0,0,0])).unwrap().is_some());
        assert!(legacy_unsigned_release(&newer,Version([0,0,1,19])).is_none());
        for name in ["Hadal-update-Windows-x64.sig","Hadal-update-Windows-x64.manifest","HADAL-UPDATE-WINDOWS-X64.SIG"]{
            let mut signed=v.clone();signed["assets"].as_array_mut().unwrap().push(json!({"name":name}));
            assert!(legacy_unsigned_release(&signed,old).is_none());
        }
        let mut wrong=v.clone();wrong["assets"][0]["browser_download_url"]=json!("https://evil.invalid/x");
        assert!(legacy_unsigned_release(&wrong,old).is_none());
        assert!(legacy_unsigned_release(&v,Version([0,0,1,18])).is_none());
    }
    #[test]fn redirect_guard(){assert!(cdn("https://release-assets.githubusercontent.com/github-production-release-asset/x?sig=abc%2F123").is_some());for bad in ["http://release-assets.githubusercontent.com/a","https://release-assets.githubusercontent.com.evil/a","https://release-assets.githubusercontent.com:443/a","https://evil@release-assets.githubusercontent.com/a","https://github.com/other/evil","https://objects.githubusercontent.com//evil","https://objects.githubusercontent.com/a#x","https://objects.githubusercontent.com/a%","https://objects.githubusercontent.com/a%zz","https://objects.githubusercontent.com/a<evil>"]{assert!(cdn(bad).is_none(),"{bad}");}}
    fn pe(dll:bool)->Vec<u8>{let mut b=vec![0u8;128];b[..2].copy_from_slice(b"MZ");b[60..64].copy_from_slice(&64u32.to_le_bytes());b[64..68].copy_from_slice(b"PE\0\0");b[68..70].copy_from_slice(&0x8664u16.to_le_bytes());b[86..88].copy_from_slice(&(if dll{0x2002u16}else{2u16}).to_le_bytes());b[88..90].copy_from_slice(&0x20bu16.to_le_bytes());b}
    fn put16(b:&mut Vec<u8>,n:u16){b.extend_from_slice(&n.to_le_bytes());}
    fn put32(b:&mut Vec<u8>,n:u32){b.extend_from_slice(&n.to_le_bytes());}
    fn zip(names:[&str;8])->Vec<u8>{let mut b=Vec::new();let mut c=Vec::new();for n in names{let data=pe(n.ends_with(".dll"));let size=data.len()as u32;let crc=crc32(&data);let start=b.len()as u32;
        put32(&mut b,0x04034b50);for x in [20,0,0,0,0]{put16(&mut b,x)}for x in [crc,size,size]{put32(&mut b,x)}put16(&mut b,n.len()as u16);put16(&mut b,0);b.extend_from_slice(n.as_bytes());b.extend_from_slice(&data);
        put32(&mut c,0x02014b50);for x in [0x314,20,0,0,0,0]{put16(&mut c,x)}for x in [crc,size,size]{put32(&mut c,x)}for x in [n.len()as u16,0,0,0,0]{put16(&mut c,x)}put32(&mut c,0x81a40000);put32(&mut c,start);c.extend_from_slice(n.as_bytes());
    }let start=b.len()as u32;let count=c.len()as u32;b.extend(c);put32(&mut b,0x06054b50);for x in [0,0,8,8]{put16(&mut b,x)}put32(&mut b,count);put32(&mut b,start);put16(&mut b,0);b}
    #[test] fn stream_cancels_and_checks_crc(){
        let mut data=zip(FILES);let mut cursor=io::Cursor::new(&data);
        let entries=stored_entries(&mut cursor).unwrap();
        assert_eq!(entries[0].copy_to(&mut cursor,&mut io::sink(),||true).unwrap_err().kind(),io::ErrorKind::Interrupted);
        let mut result=Vec::new();entries[0].copy_to(&mut cursor,&mut result,||false).unwrap();
        assert_eq!(result,pe(false));
        let mut payload=entries[0].payload(&mut cursor).unwrap();let mut reread=Vec::new();payload.read_to_end(&mut reread).unwrap();assert_eq!(payload.limit(),0);assert_eq!(reread,result);
        data[entries[0].body as usize+5]^=1;
        let mut cursor=io::Cursor::new(&data);
        assert!(entries[0].copy_to(&mut cursor,&mut io::sink(),||false).is_err());
    }
    #[test]fn zip_validates_every_member(){let b=zip(FILES);assert_eq!(entries(&b).unwrap().len(),8);let mut bad=b.clone();bad[30+FILES[0].len()+5]^=1;assert!(entries(&bad).is_none());let mut names=FILES;names[0]="../Hadal.exe";assert!(entries(&zip(names)).is_none());let mut names=FILES;names[0]=FILES[1];assert!(entries(&zip(names)).is_none());let mut bad=b.clone();let central=u32le(&b,b.len()-6).unwrap()as usize;bad[central+38..central+42].copy_from_slice(&0xa0000000u32.to_le_bytes());assert!(entries(&bad).is_none());let mut bad=b.clone();bad.push(0);assert!(entries(&bad).is_none());}
}

/// Replace helpers keep the main EXE present until the final atomic move.
pub fn install_order()->impl Iterator<Item=&'static str>{
    FILES.into_iter().skip(1).chain(std::iter::once(FILES[0]))
}
pub fn restore_group<E>(mut restore:impl FnMut(&'static str)->Result<(),E>)->bool {
    // All backups must be retained for retries; try every member rather than
    // leaving a mixed version because one file is temporarily in use.
    let mut okay=true;
    for name in install_order(){if restore(name).is_err(){okay=false;}}
    okay
}
pub fn replace_group<E>(mut apply:impl FnMut(&'static str)->Result<(),E>,restore:impl FnMut(&'static str)->Result<(),E>)->Result<(),(E,bool)> {
    for name in install_order(){if let Err(err)=apply(name){return Err((err,restore_group(restore)));}}
    Ok(())
}
#[cfg(test)]mod transaction_tests{
    use super::*;
    use std::{cell::RefCell,collections::BTreeMap};
    #[test]fn rollback_on_every_replacement_failure(){
        for n in 0..FILES.len(){
            let versions=RefCell::new(FILES.into_iter().map(|name|(name,15)).collect::<BTreeMap<_,_>>());
            let mut index=0;
            let result=replace_group(|name|{if index==n{return Err(())}index+=1;versions.borrow_mut().insert(name,16);Ok(())},|name|{versions.borrow_mut().insert(name,15);Ok(())});
            assert_eq!(result,Err(((),true)));assert!(versions.into_inner().values().all(|n|*n==15));
        }
    }
    #[test]fn rollback_failure_is_explicit_and_remaining_files_attempted(){let mut attempts=vec![];assert_eq!(replace_group(|_|Err(()),|name|{attempts.push(name);if name==FILES[2]{Err(())}else{Ok(())}}),Err(((),false)));assert_eq!(attempts.len(),FILES.len());assert_eq!(attempts.last().copied(),Some("Hadal.exe"));}
}
#[cfg(test)]mod package_smoke{
    #[test]fn real_release_asset_if_provided(){
        if let Some(path)=std::env::var_os("HADAL_UPDATE_BUNDLE"){
            let mut f=std::fs::File::open(path).expect("release update ZIP readable");
            let entries=super::stored_entries(&mut f).expect("real release update ZIP valid");
            assert_eq!(entries.len(),super::FILES.len());
            for e in entries{e.copy_to(&mut f,&mut std::io::sink(),||false).unwrap();}
        }
    }
}

#[test]fn release_notes_are_bounded_plain_text(){let v=serde_json::json!({"body":"## Новая версия\n<script>alert(1)</script>\u{202e}"});let text=release_notes(&v);assert!(text.starts_with("Новая версия"));assert!(!text.contains('\u{202e}'));assert!(text.contains("<script>"));let v=serde_json::json!({"body":"x".repeat(9000)});assert!(release_notes(&v).chars().count()<6100);}
