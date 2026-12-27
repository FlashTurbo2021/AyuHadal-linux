//! Explicit user-selected local JSON file and three independently reviewable
//! preference groups. The file has no access to profile or session storage.
use super::*;
use crate::{hotkey_data,prefs_bundle::{Bundle,View,Resource,Keyboard,Selection,MAX_BYTES}};
use std::{fs::{self,OpenOptions},io::{Read,Write},os::windows::{ffi::OsStrExt,fs::{MetadataExt,OpenOptionsExt}},path::{Path,Component,Prefix},time::{SystemTime,UNIX_EPOCH}};
use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT,FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ,MoveFileExW,MOVEFILE_WRITE_THROUGH};

fn packet(s:profiles::Settings)->Bundle{
    Bundle{view:View{wallpaper:s.wallpaper,theme:s.theme,wide_channel:s.wide_channel,minimize_to_tray:s.minimize_to_tray,close_to_tray:s.close_to_tray,text_scale:Some(s.text_scale),sidebar_width:Some(s.sidebar_width),compact_density:Some(s.compact_density),center_chats:Some(s.center_chats),personalization:Some(s.personalization())},
        resource:Resource{avatars:s.avatars,thumbnails:s.thumbnails,motion:s.motion,profile:Some(s.resource_profile)},
        keyboard:Keyboard{ctrl_enter:s.ctrl_enter,hotkeys:s.hotkeys}}
}
fn merge(mut s:profiles::Settings,b:Bundle,selection:Selection)->profiles::Settings{
    let merged=packet(s).select(b,selection);
    s.wallpaper=merged.view.wallpaper;s.theme=merged.view.theme;s.wide_channel=merged.view.wide_channel;
    if let Some(style)=merged.view.personalization {s.set_personalization(style);}
    s.minimize_to_tray=merged.view.minimize_to_tray;s.close_to_tray=merged.view.close_to_tray;if let Some(v)=merged.view.text_scale{s.text_scale=v}if let Some(v)=merged.view.sidebar_width{s.sidebar_width=v}if let Some(v)=merged.view.compact_density{s.compact_density=v}if let Some(v)=merged.view.center_chats{s.center_chats=v}
    s.avatars=merged.resource.avatars;s.thumbnails=merged.resource.thumbnails;s.motion=merged.resource.motion;if let Some(v)=merged.resource.profile{s.resource_profile=v}
    s.ctrl_enter=merged.keyboard.ctrl_enter;s.hotkeys=merged.keyboard.hotkeys;s
}
fn local_json(path:&Path)->Result<&Path,String>{
    let mut parts=path.components();
    if !matches!(parts.next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))||!matches!(parts.next(),Some(Component::RootDir))||!parts.all(|p|matches!(p,Component::Normal(_))){return Err("Выбери обычный локальный JSON-файл.".into())}
    if !path.extension().and_then(|s|s.to_str()).is_some_and(|s|s.eq_ignore_ascii_case("json"))||path.file_name().and_then(|s|s.to_str()).is_none_or(|s|s.contains(':')){
        return Err("Нужен обычный файл с расширением .json.".into())
    }
    path.parent().ok_or_else(||"Не найдена папка для JSON.".into())
}
fn read_packet(path:&Path)->Result<Bundle,String>{
    let parent=local_json(path)?;
    let _locks=crate::update_winfile::lock_dirs(parent).map_err(|_|"Папка файла недоступна или содержит ссылку.")?;
    let f=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path).map_err(|_|"Не удалось открыть пакет настроек.")?;
    let m=f.metadata().map_err(|_|"Не удалось проверить пакет настроек.")?;
    if !m.is_file()||m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT!=0||m.len()>MAX_BYTES as u64{return Err("Пакет слишком большой или не является обычным файлом.".into())}
    let mut bytes=Vec::with_capacity(m.len()as usize);f.take((MAX_BYTES+1)as u64).read_to_end(&mut bytes).map_err(|_|"Не удалось прочитать пакет.")?;
    Bundle::parse(&bytes)
}
fn write_packet(path:&Path,b:Bundle)->Result<(),String>{
    let parent=local_json(path)?;
    let _locks=crate::update_winfile::lock_dirs(parent).map_err(|_|"Папка файла недоступна или содержит ссылку.")?;
    // Never replace an existing file, even after a common-dialog overwrite
    // prompt: a portable export must not overwrite profile/session/other data.
    match fs::symlink_metadata(path){Err(e)if e.kind()==std::io::ErrorKind::NotFound=>{},Ok(_)=>return Err("Файл уже существует. Выбери новое имя для пакета.".into()),Err(_)=>return Err("Не удалось проверить путь экспорта.".into())}
    let bytes=b.bytes()?;
    let nonce=SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_|"Неверное системное время.")?.as_nanos();
    let temp=parent.join(format!(".hadal-ui-{}-{nonce}.tmp",std::process::id()));
    let mut f=OpenOptions::new().write(true).create_new(true).share_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&temp).map_err(|_|"Не удалось создать временный файл экспорта.")?;
    let written=f.write_all(&bytes).and_then(|_|f.sync_all());drop(f);
    let wide=|p:&Path|p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let ok=written.is_ok()&&unsafe{MoveFileExW(wide(&temp).as_ptr(),wide(path).as_ptr(),MOVEFILE_WRITE_THROUGH)}!=0;
    if !ok{let _=fs::remove_file(&temp);return Err("Не удалось опубликовать пакет — существующие файлы оставлены без изменений.".into())}
    Ok(())
}
fn bool_label(v:bool)->&'static str{if v{"Да"}else{"Нет"}}
fn changes(current:Bundle,next:Bundle)->[Vec<(usize,String)>;3]{
    let mut view=Vec::new();let mut resource=Vec::new();let mut keyboard=Vec::new();
    macro_rules! diff {($out:ident,$id:literal,$title:literal,$old:expr,$new:expr)=>{if $old!=$new{$out.push(($id,format!("{} → {} · {}",$old,$new,$title)));}}}
    let theme=["По Windows","Тёмная","Светлая"];
    let current_style=current.view.personalization.unwrap_or_default();
    let style=next.view.personalization.unwrap_or(current_style);
    let wallpaper=|id,light:bool|{
        let name=appearance::wallpaper_name(id);
        if id!=0&&!light {format!("{name} (только в тёмной теме)")}else{name.to_owned()}
    };
    diff!(view,0,"Обои",wallpaper(current.view.wallpaper,current_style.wallpaper_light),wallpaper(next.view.wallpaper,style.wallpaper_light));
    diff!(view,9,"Интенсивность обоев",format!("{}%",current_style.wallpaper_intensity),format!("{}%",style.wallpaper_intensity));
    diff!(view,10,"Скорость обоев",format!("{}%",current_style.wallpaper_speed),format!("{}%",style.wallpaper_speed));
    diff!(view,11,"Движение обоев",bool_label(current_style.wallpaper_animated),bool_label(style.wallpaper_animated));
    diff!(view,12,"Палитра",crate::visual_data::palette_name(current_style.palette),crate::visual_data::palette_name(style.palette));
    diff!(view,13,"Цвет акцента",crate::visual_data::accent_label(current_style.accent),crate::visual_data::accent_label(style.accent));
    diff!(view,1,"Тема",theme[current.view.theme as usize],theme[next.view.theme as usize]);
    diff!(view,2,"Ширина канала 850",bool_label(current.view.wide_channel),bool_label(next.view.wide_channel));
    diff!(view,3,"Сворачивать в трей",bool_label(current.view.minimize_to_tray),bool_label(next.view.minimize_to_tray));
    diff!(view,4,"Закрывать в трей",bool_label(current.view.close_to_tray),bool_label(next.view.close_to_tray));
    if let Some(n)=next.view.text_scale{diff!(view,5,"Масштаб текста",current.view.text_scale.unwrap_or(100),n);}
    if let Some(n)=next.view.sidebar_width{diff!(view,6,"Ширина списка (0=авто)",current.view.sidebar_width.unwrap_or(0),n);}
    if let Some(n)=next.view.compact_density{diff!(view,7,"Компактная плотность",bool_label(current.view.compact_density.unwrap_or(false)),bool_label(n));}
    if let Some(n)=next.view.center_chats{diff!(view,8,"Ось обычных чатов",bool_label(current.view.center_chats.unwrap_or(false)),bool_label(n));}
    diff!(resource,0,"Аватарки",bool_label(current.resource.avatars),bool_label(next.resource.avatars));
    diff!(resource,1,"Миниатюры",bool_label(current.resource.thumbnails),bool_label(next.resource.thumbnails));
    diff!(resource,2,"Анимация",bool_label(current.resource.motion),bool_label(next.resource.motion));
    if let Some(n)=next.resource.profile{diff!(resource,3,"Ресурсный профиль",crate::visual_data::profile_label(current.resource.profile.unwrap_or(0)),crate::visual_data::profile_label(n));}
    diff!(keyboard,0,"Режим Ctrl+Enter",bool_label(current.keyboard.ctrl_enter),bool_label(next.keyboard.ctrl_enter));
    for s in hotkey_data::SPECS{
        let a=current.keyboard.hotkeys.chord(s.action,current.keyboard.ctrl_enter);
        let b=next.keyboard.hotkeys.chord(s.action,next.keyboard.ctrl_enter);
        if a!=b||current.keyboard.hotkeys.0[s.action as usize]!=next.keyboard.hotkeys.0[s.action as usize]{
            keyboard.push((s.action as usize+1,format!("{}: {} → {}",s.label,hotkey_data::name(a),hotkey_data::name(b))))
        }
    }
    [view,resource,keyboard]
}
impl App{
    unsafe fn prefs_choose(&self,items:&[(usize,String)])->usize{
        let old=self.busy.replace(true);let g=self.geo.get();let n=popup::show(self.hwnd,items,g.s(g.side+18),g.s(130));self.busy.set(old||self.locked.get());if self.locked.get(){0}else{n}
    }
    pub unsafe fn prefs_export(&self){
        if self.locked.get(){return}
        let old=self.busy.replace(true);let path=file_ui::destination_in(self.hwnd,"Hadal-interface.json",None);self.busy.set(old||self.locked.get());
        if self.locked.get(){return}
        let path=match path{Ok(Some(p))=>p,Ok(None)=>return,Err(e)=>{self.alert(&e);return}};
        match write_packet(Path::new(&path),packet(self.preferences.get())){
            Ok(())=>self.alert("Пакет интерфейса сохранён. Сеансы, учётки, чаты, уведомления, MCP и секреты не экспортированы."),
            Err(e)=>self.alert(&e)
        }
    }
    pub unsafe fn prefs_import(&self){
        if self.locked.get(){return}
        let old=self.busy.replace(true);let path=file_ui::pick(self.hwnd);self.busy.set(old||self.locked.get());
        if self.locked.get(){return}
        let path=match path{Ok(Some(p))if p.len()==1=>p.into_iter().next().unwrap(),Ok(Some(_))=>{self.alert("Выбери только один JSON-файл.");return},Ok(None)=>return,Err(e)=>{self.alert(&e);return}};
        let incoming=match read_packet(Path::new(&path)){Ok(p)=>p,Err(e)=>{self.alert(&e);return}};
        let base=self.preferences.get();let difference=changes(packet(base),incoming);
        let names=["Внешний вид и окно","Ресурсы интерфейса","Клавиатура"];
        let mut selection=Selection::default();
        loop {
            if self.locked.get(){return}
            let mut items=Vec::new();
            for i in 0..3{
                let selected=difference[i].iter().filter(|(field,_)|selection.selected(i,*field)).count();
                items.push((10+i,format!("{} {} · {selected}/{} изменений",selection.group_mark(i),names[i],difference[i].len())));
                items.push((20+i,format!("Предпросмотр: {}",names[i])));
            }
            items.push((1,"Применить выбранные…".into()));
            let n=self.prefs_choose(&items);
            if n==0{return}
            if (10..13).contains(&n){selection.toggle_group(n-10);continue}
            if (20..23).contains(&n){
                let group=n-20;let detail=&difference[group];
                if detail.is_empty(){self.alert("Эта группа совпадает с текущими настройками.");continue}
                if group==2{
                    let text=detail.iter().map(|(_,s)|s.as_str()).collect::<Vec<_>>().join("\n");
                    let old=self.busy.replace(true);modal::rich_preview(self.hwnd,"Предпросмотр клавиатуры",&text,&serde_json::Value::Null,None,None,&||!self.locked.get());self.busy.set(old||self.locked.get());
                    continue
                }
                loop{
                    let mut rows=vec![(1,"Назад к группам".into())];
                    rows.extend(detail.iter().map(|(field,s)|(3000+*field,format!("{} {s}",if selection.selected(group,*field){"✓"}else{"○"}))));
                    let row=self.prefs_choose(&rows);
                    if row<3000{break}
                    let field=row-3000;if detail.iter().any(|(id,_)|*id==field){selection.toggle_field(group,field);}
                }
                continue
            }
            if n!=1{continue}
            if !selection.any(){self.alert("Выбери хотя бы одну настройку.");continue}
            let selected=names.iter().enumerate().filter(|(i,_)|selection.group_mark(*i)!="○").map(|(_,n)|*n).collect::<Vec<_>>().join(", ");
            let total:usize=difference.iter().enumerate().map(|(group,v)|v.iter().filter(|(field,_)|selection.selected(group,*field)).count()).sum();
            if !self.approve("Импорт настроек UI",&format!("Применить: {selected}. Изменений: {total}. Остальные параметры, аккаунты, сеансы, чаты, уведомления, права MCP и секреты не изменятся."),"Применить"){continue}
            if self.locked.get(){return}
            if self.preferences.get()!=base{self.alert("Настройки изменились во время предпросмотра. Начни импорт заново.");return}
            let next=merge(base,incoming,selection);
            match profiles::save_settings(next){Ok(())=>{self.apply_settings(next);self.alert("Выбранные настройки интерфейса применены.")},Err(e)=>self.alert(&e)}
            return
        }
    }
}
#[cfg(test)]mod tests{
    use super::*;
    use crate::prefs_bundle::VIEW_FIELDS;
    #[test]fn actual_packet_file_and_no_clobber(){
        let stamp=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir=std::env::temp_dir().join(format!("hadal-prefs-test-{}-{stamp}",std::process::id()));
        fs::create_dir(&dir).unwrap();struct Cleanup(std::path::PathBuf);impl Drop for Cleanup{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}let _cleanup=Cleanup(dir.clone());
        let p=dir.join("portable.json");let a=packet(profiles::Settings::default());
        write_packet(&p,a).unwrap();assert_eq!(read_packet(&p).unwrap(),a);
        let bytes=fs::read(&p).unwrap();let mut changed=a;changed.resource.motion=!changed.resource.motion;
        assert!(write_packet(&p,changed).is_err());assert_eq!(fs::read(&p).unwrap(),bytes);
        let private=dir.join("session.json");fs::write(&private,b"not a preference packet").unwrap();
        assert!(write_packet(&private,a).is_err());assert_eq!(fs::read(&private).unwrap(),b"not a preference packet");
        assert!(read_packet(&private).is_err());
    }
    #[test]
    fn wallpaper_controls_and_colors_are_independent_import_choices(){
        let old=profiles::Settings{wallpaper:1,accent:Some(0x84b2e0),..Default::default()};
        let new=profiles::Settings{wallpaper:14,wallpaper_speed:125,wallpaper_intensity:75,
            wallpaper_animated:false,palette:1,accent:None,..old};
        let incoming=Bundle::parse(&packet(new).bytes().unwrap()).unwrap();
        let [view,resources,keyboard]=changes(packet(old),incoming);
        assert!(resources.is_empty()&&keyboard.is_empty());
        assert_eq!(view.iter().map(|(id,_)|*id).collect::<Vec<_>>(),[0,9,10,11,12,13]);
        let mut choice=Selection{view:[false;VIEW_FIELDS],resource:[false;4],keyboard:false};
        for id in [9,11,13]{choice.toggle_field(0,id);}
        assert_eq!(merge(old,incoming,choice),profiles::Settings{
            wallpaper_intensity:75,wallpaper_animated:false,accent:None,..old});
        assert_eq!(merge(old,incoming,Selection::default()),new);
    }
    #[test]
    fn depth_import_names_the_change_and_leaves_motion_alone() {
        let current = profiles::Settings::default();
        let mut next = packet(current);
        next.view.wallpaper = wall::DEPTH;
        let incoming = Bundle::parse(&next.bytes().unwrap()).unwrap();
        let [view, resources, keyboard] = changes(packet(current), incoming);
        assert_eq!(view, vec![(0, "Без обоев → Глубина · Обои".to_owned())]);
        assert!(resources.is_empty() && keyboard.is_empty());
        let picked = merge(current, incoming, Selection::default());
        assert_eq!(picked, profiles::Settings { wallpaper: wall::DEPTH, ..current });
    }
    #[test]fn groups_apply_independently(){let a=profiles::Settings::default();let mut b=packet(a);b.view.wallpaper=2;b.resource.motion=false;b.keyboard.ctrl_enter=true;
        assert_eq!(merge(a,b,Selection{view:[false;VIEW_FIELDS],resource:[false;4],keyboard:false}),a);
        let x=merge(a,b,Selection{view:[false;VIEW_FIELDS],resource:[false,false,true,false],keyboard:false});assert!(!x.motion);assert_eq!(x.wallpaper,a.wallpaper);assert_eq!(x.ctrl_enter,a.ctrl_enter);assert_eq!(x.hotkeys,a.hotkeys);
        let x=merge(a,b,Selection{view:[true;VIEW_FIELDS],resource:[false;4],keyboard:true});assert_eq!(x.wallpaper,2);assert!(x.ctrl_enter&&x.motion);
    }
}
