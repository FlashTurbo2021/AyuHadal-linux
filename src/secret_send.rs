//! Secret chat attachments, direct TDLib inputFileLocal, no ordinary draft,
//! uploader recovery, temporary conversions, generated thumbnail or cache.
use super::*;
use crate::media_input::Info;
use std::{io::Read,os::windows::fs::{MetadataExt,OpenOptionsExt},path::Path};
use windows_sys::Win32::{Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ,FILE_ATTRIBUTE_REPARSE_POINT,FILE_ATTRIBUTE_OFFLINE,FILE_ATTRIBUTE_DEVICE},UI::Controls::Dialogs::*};
struct Private(String);
impl Drop for Private{fn drop(&mut self){config::wipe(&mut self.0);}}
struct WideBuffer(Vec<u16>);
impl Drop for WideBuffer{fn drop(&mut self){for x in &mut self.0{unsafe{std::ptr::write_volatile(x,0)}}}}
unsafe fn choose(hwnd:HWND)->Option<Private>{let mut buf=WideBuffer(vec![0u16;32768]);let mut ofn=OPENFILENAMEW{lStructSize:std::mem::size_of::<OPENFILENAMEW>()as u32,hwndOwner:hwnd,lpstrTitle:w!("Секретный чат · выбрать исходный файл"),lpstrFilter:w!("Все файлы (*.*)\0*.*\0"),nFilterIndex:1,lpstrFile:buf.0.as_mut_ptr(),nMaxFile:buf.0.len()as u32,Flags:OFN_EXPLORER|OFN_NOCHANGEDIR|OFN_HIDEREADONLY|OFN_PATHMUSTEXIST|OFN_DONTADDTORECENT|OFN_NODEREFERENCELINKS|OFN_FILEMUSTEXIST,..zeroed()};if GetOpenFileNameW(&mut ofn)==0{return None}let n=buf.0.iter().position(|c|*c==0)?;let mut selected=Private(String::from_utf16(&buf.0[..n]).ok()?);let safe=secret_media::local_safe(&selected.0)?;config::wipe(&mut selected.0);selected.0=safe;Some(selected)}
/// Inspect selected file under handles that reject substitution/reparse points.
/// No metadata or thumbnail copied out of the selected original.
fn inspect(kind:data::SendKind,path:&str)->Result<Info,&'static str>{
    use data::SendKind::*;let p=Path::new(path);let _dirs=crate::tgs_worker::lock_dirs(p.parent().ok_or("Недопустимый путь.")?).ok_or("Недопустимая папка.")?;
    let mut f=std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(p).map_err(|_|"Файл недоступен.")?;let m=f.metadata().map_err(|_|"Файл недоступен.")?;let len=m.len();if !m.is_file()||len==0||m.file_attributes()&(FILE_ATTRIBUTE_REPARSE_POINT|FILE_ATTRIBUTE_OFFLINE|FILE_ATTRIBUTE_DEVICE)!=0{return Err("Нужен обычный локальный файл.")}
    let ext=p.extension().and_then(|e|e.to_str()).unwrap_or_default().to_ascii_lowercase();let mut head=[0u8;32];let n=f.read(&mut head).map_err(|_|"Не удалось прочитать заголовок.")?;let is_webp=head.starts_with(b"RIFF")&&head.get(8..12)==Some(b"WEBP");let is_jpeg=head.starts_with(b"\xff\xd8");let is_gif=matches!(head.get(..6),Some(b"GIF87a"|b"GIF89a"));let _=n;
    for b in &mut head{unsafe{std::ptr::write_volatile(b,0)}}
    let mut info=Info::default();match kind{
        Document=>{},
        Photo=>{if len>10*1024*1024||!is_jpeg{return Err("Для фото Telegram нужен JPEG до 10 МиБ. Другие форматы можно выбрать как файл без преобразования.")}let (w,h)=crate::media::photo_size(path).ok_or("JPEG не удалось прочитать.")?;if w.checked_add(h).is_none_or(|sum|sum>10000)||w.max(h)>w.min(h).saturating_mul(20){return Err("Размер фото не соответствует требованиям Telegram.")}info.width=w;info.height=h;},
        Video|VideoNote=>{info=crate::media_input::probe_mp4(path).filter(|i|i.h264&&i.width>0&&i.height>0&&i.duration>0).ok_or("Нужен настоящий MP4 с видеодорожкой H.264. Выбери совместимый исходник или отправь как файл.")?;if kind==VideoNote&&(info.width!=info.height||info.width>640||info.duration>60){return Err("Видеосообщение должно быть квадратным, не больше 640×640 и 60 секунд, с безопасной круговой областью.")}},
        Animation=>{if is_gif{info=unsafe{crate::gif_player::attachment_info(path)}.ok_or("GIF повреждён или слишком велик для безопасного просмотра.")?;}else{info=crate::media_input::probe_mp4(path).filter(|i|i.h264&&i.width>0&&i.height>0&&i.duration>0).ok_or("Для анимации нужен GIF или MP4/H.264.")?;}},
        Audio=>{info.duration=crate::tgs::codec::secret_audio_duration(path,1024*1024*1024).ok_or("Не удалось подтвердить читаемую локальную аудиодорожку и длительность.")?;},
        Voice=>{if !matches!(ext.as_str(),"ogg"|"opus"){return Err("Для голосового нужен OGG/Opus в одном канале.")}info.duration=data::opus_duration(&mut f,len).ok_or("OGG должен содержать один завершённый монофонический поток Opus.")?;},
        Sticker=>{if !is_webp||len>512*1024{return Err("Локальный стикер должен быть WebP до 512 КиБ.")}let (w,h)=crate::media::photo_size(path).ok_or("WebP не удалось прочитать.")?;if w<=0||h<=0||w>512||h>512{return Err("Размер стикера не должен превышать 512×512.")}info.width=w;info.height=h;}
    }
    Ok(info)
}
pub(super) struct AttachmentPreparation{pub(super) receiver:std::sync::mpsc::Receiver<Result<Prepared,&'static str>>,pub(super) chat:i64,pub(super) gen:u64}
pub(super) struct UploadLease{pub(super) chat:i64,pub(super) mid:Option<i64>,_file:std::fs::File,_dirs:Vec<std::fs::File>}
pub(super) struct Prepared{path:Private,caption:Private,kind:data::SendKind,info:Info,lease:UploadLease}
fn prepare(chat:i64,path:Private,caption:Private,kind:data::SendKind)->Result<Prepared,&'static str>{
    let p=Path::new(&path.0);let dirs=crate::tgs_worker::lock_dirs(p.parent().ok_or("Недопустимый путь.")?).ok_or("Недопустимая папка.")?;
    let file=std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(p).map_err(|_|"Исходник занят или недоступен.")?;
    let m=file.metadata().map_err(|_|"Исходник недоступен.")?;if !m.is_file()||m.file_attributes()&(FILE_ATTRIBUTE_REPARSE_POINT|FILE_ATTRIBUTE_OFFLINE|FILE_ATTRIBUTE_DEVICE)!=0{return Err("Нужен обычный локальный файл.")}
    let info=inspect(kind,&path.0)?;Ok(Prepared{path,caption,kind,info,lease:UploadLease{chat,mid:None,_file:file,_dirs:dirs}})
}
impl App{
    pub(super) unsafe fn secret_attach(&self,hwnd:HWND){
        let Some((chat,gen,permissions,edit))=({let s=self.secret.borrow();s.win.as_ref().filter(|w|w.hwnd==hwnd&&!w.send_pending&&!w.fingerprint).and_then(|w|{let m=s.chats.get(&w.chat)?;(m.state=="ready"&&m.verified&&m.media_permissions!=0).then_some((w.chat,w.generation,m.media_permissions,w.edit))})})else{return};
        let kinds=data::SendKind::ALL.into_iter().filter(|k|permissions&k.flag()!=0).collect::<Vec<_>>();let choices=kinds.iter().enumerate().map(|(i,k)|(i+1,k.label().into())).collect::<Vec<_>>();let n=popup::show(hwnd,&choices,16,112);let Some(kind)=n.checked_sub(1).and_then(|i|kinds.get(i)).copied()else{return};
        let Some(path)=choose(hwnd)else{return};
        let still=||{let s=self.secret.borrow();s.win.as_ref().is_some_and(|w|w.chat==chat&&w.generation==gen&&!w.send_pending&&!w.fingerprint)&&s.chats.get(&chat).is_some_and(|m|m.verified&&m.state=="ready"&&m.media_permissions&kind.flag()!=0)&&self.secret_allowed()};
        if !still(){return}
        let mut caption=Private(get_text(edit));if matches!(kind,data::SendKind::VideoNote|data::SendKind::Sticker)&&!caption.0.trim().is_empty(){config::wipe(&mut caption.0);if let Some(w)=self.secret.borrow_mut().win.as_mut(){w.notice="Кружок и стикер не поддерживают подпись. Сначала отправь или очисти текст.".into();InvalidateRect(w.hwnd,null(),0);}return}
        let (tx,rx)=std::sync::mpsc::sync_channel(1);if std::thread::Builder::new().name("Hadal secret attachment inspection".into()).spawn(move||{let prepared=prepare(chat,path,caption,kind);let _=tx.send(prepared);}).is_err(){return}
        if let Some(w)=self.secret.borrow_mut().win.as_mut().filter(|w|w.generation==gen){w.attachment=Some(AttachmentPreparation{receiver:rx,chat,gen});w.send_pending=true;w.notice="Проверяю исходное вложение…".into();EnableWindow(w.edit,0);InvalidateRect(w.hwnd,null(),0);}
    }
    pub(super) unsafe fn secret_attachment_poll(&self){
        let result={let mut s=self.secret.borrow_mut();let Some(w)=s.win.as_mut()else{return};let Some(a)=w.attachment.as_ref()else{return};let prepared=match a.receiver.try_recv(){Ok(r)=>r,Err(std::sync::mpsc::TryRecvError::Disconnected)=>Err("Не удалось проверить вложение."),Err(std::sync::mpsc::TryRecvError::Empty)=>return};let pair=(a.chat,a.gen);w.attachment=None;(pair,prepared)};
        let ((chat,gen),prepared)=result;let prepared=match prepared{Ok(p)=>p,Err(t)=>{if let Some(w)=self.secret.borrow_mut().win.as_mut().filter(|w|w.generation==gen){w.send_pending=false;w.notice=t.into();InvalidateRect(w.hwnd,null(),0);}return}};
        let still=||{let s=self.secret.borrow();s.uploads.len()<32&&s.win.as_ref().is_some_and(|w|w.chat==chat&&w.generation==gen&&w.send_pending&&w.attachment.is_none()&&!w.fingerprint)&&s.chats.get(&chat).is_some_and(|m|m.verified&&m.state=="ready"&&m.media_permissions&prepared.kind.flag()!=0)&&self.secret_allowed()};
        let ttl=self.secret.borrow().chats.get(&chat).map_or(0,|m|m.ttl);let note=if prepared.kind==data::SendKind::VideoNote{" Файл должен быть заранее подготовлен с круглой маской; Hadal не меняет исходник."}else{""};
        if !still()||!self.approve("Отправить вложение?",&format!("{} в этот секретный чат через зашифрованный TDLib. Таймер чата: {} с. Исходный файл не изменяется и не копируется во временную папку Hadal.{}",prepared.kind.label(),ttl,note),"Отправить")||!still(){if let Some(w)=self.secret.borrow_mut().win.as_mut().filter(|w|w.generation==gen){w.send_pending=false;w.notice="Отправка вложения отменена.".into();InvalidateRect(w.hwnd,null(),0);}return}
        let Some(mut req)=data::media_request(chat,&prepared.path.0,&prepared.caption.0,prepared.kind,prepared.info)else{return};
        // TDLib pending sending_id binds the source lock to an exact local
        // pending message even if its acknowledgement arrives before the
        // sendMessage response. Never release or delete another original.
        let id={let mut s=self.secret.borrow_mut();if s.uploads.len()>=32{return}let id=s.upload_seq.checked_add(1).filter(|n|*n>0).unwrap_or(1);if s.uploads.contains_key(&id){return}s.upload_seq=id;s.uploads.insert(id,prepared.lease);id};req["options"]["sending_id"]=json!(id);
        if self.secret_req(chat,gen,"send_media",req){if let Some(w)=self.secret.borrow_mut().win.as_mut().filter(|w|w.generation==gen){w.send_pending=true;w.notice="Отправляю вложение через Telegram…".into();EnableWindow(w.edit,0);InvalidateRect(w.hwnd,null(),0);}}
        else{let mut s=self.secret.borrow_mut();s.uploads.remove(&id);if let Some(w)=s.win.as_mut().filter(|w|w.generation==gen){w.send_pending=false;w.notice="Запрос отправки не принят.".into();InvalidateRect(w.hwnd,null(),0);}}
    }
    pub(super) fn secret_upload_event(&self,v:&Value){
        let ty=v["@type"].as_str().unwrap_or_default();let action=v["@extra"]["action"].as_str().unwrap_or_default();let sender=data::num(&v["@extra"]["sending_id"])as i32;
        let mut s=self.secret.borrow_mut();if action=="send_media"&&v["@extra"]["op"]=="secret_chat"{if ty=="error"{s.uploads.remove(&sender);return}if ty=="message"{if let Some(u)=s.uploads.get_mut(&sender){if u.chat==data::num(&v["chat_id"])&&v["sending_state"]["@type"]=="messageSendingStatePending"{u.mid=Some(data::num(&v["id"]));return}}s.uploads.remove(&sender);return}}
        if ty=="updateNewMessage"{let m=&v["message"];let sid=data::num(&m["sending_state"]["sending_id"])as i32;if let Some(u)=s.uploads.get_mut(&sid).filter(|u|u.chat==data::num(&m["chat_id"])){u.mid=Some(data::num(&m["id"]));}}
        if matches!(ty,"updateMessageSendSucceeded"|"updateMessageSendFailed"){let chat=data::num(&v["message"]["chat_id"]);let mid=data::num(&v["old_message_id"]);s.uploads.retain(|_,u|u.chat!=chat||u.mid!=Some(mid));}
        if ty=="updateDeleteMessages"&&v["from_cache"]!=true{let chat=data::num(&v["chat_id"]);let ids=v["message_ids"].as_array();s.uploads.retain(|_,u|u.chat!=chat||u.mid.is_none_or(|mid|!ids.is_some_and(|a|a.iter().any(|id|data::num(id)==mid))));}
    }
}
