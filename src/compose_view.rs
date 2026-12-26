//! Composer, contextual actions and selection strip, in logical window units.
use crate::{gdi::*, model::*, view::Theme, App};
use windows_sys::Win32::Graphics::Gdi::{DT_CENTER, DT_LEFT, DT_RIGHT};

const CLOSE: &str = "\u{e711}";
const ATTACH: &str = "\u{e723}";
const FORWARD: &str = "\u{e72a}";

fn caption_input(ui:&crate::interaction::State)->bool {
    !ui.uploads.is_empty() || ui.edit.as_ref().is_some_and(|e|e.caption)
}

/// This runs on the existing coalesced editor resize, never in history layout.
/// The editor snapshot is shared with the link toggle and input processing.
pub(crate) unsafe fn counter_height(a:&App)->i32 {
    if !a.show_editor() { return 0 }
    let caption=caption_input(&a.ui.borrow());
    let Some((count,over))=a.input_counter(caption) else {return 0};
    let g=a.geo.get();
    g.composer().counter_height(g.side,crate::visual_system::text_scale(),caption,over,count.trim_start_matches('-').len())
}

fn limit_label(caption:bool, count:&str, over:bool)->String {
    let input=if caption { "Подпись" } else { "Текст" };
    let action=if over { "Сократить на" } else { "Осталось" };
    format!("{input} · {action} {}",count.trim_start_matches('-'))
}

/// The same label and rectangle are used for paint and accessibility.
pub(crate) unsafe fn counter(a:&App,ui:&crate::interaction::State)->Option<(String,bool,[i32;4])> {
    let g=a.geo.get();
    if g.counter==0 || !a.show_editor() { return None }
    let caption=caption_input(ui);
    let (count,over)=a.input_counter(caption)?;
    let rect=g.composer().counter_rect(g.side,g.counter,crate::visual_system::text_scale(),caption,over);
    Some((limit_label(caption,&count,over),over,rect))
}

unsafe fn draw_counter(p:&Pen,t:&Theme,label:&str,over:bool,[x,y,w,h]:[i32;4]) {
    let ink=if over { t.danger } else { t.secondary };
    if let Some((kind,amount))=label.split_once(" · ").filter(|_|h>24) {
        p.text(x,y,w,24,kind,SMALL,t.secondary,DT_RIGHT);
        p.text(x,y+24,w,24,amount,SMALL,ink,DT_RIGHT);
    } else {
        p.text(x,y,w,h,label,SMALL,ink,DT_RIGHT);
    }
}

fn excerpt(row: Option<&Line>) -> String {
    let Some(row)=row else{return "Сообщение недоступно".into()};
    let msg=&row.data;
    let body=msg.attachment.as_ref().map(|f|f.caption.as_str()).filter(|s|!s.trim().is_empty()).unwrap_or(&msg.text);
    if crate::rich_layout::has_spoiler(&msg.format) {
        return crate::rich::preview_message(msg).trim_start().lines().next().unwrap_or("Сообщение").into();
    }
    crate::rich::preview_excerpt(msg,body).trim_start().lines().next().unwrap_or("Сообщение").into()
}

unsafe fn bar(p: &Pen, m: &Model, t: &Theme, ui: &crate::interaction::State, a: &App) {
    let g = p.g;
    let y = g.h - BOTTOM - g.extra - 48;
    if let Some(r)=&ui.recording{r.paint(p,t,y);return;}
    if let Some(id)=ui.reply.filter(|_|!ui.uploads.is_empty()&&ui.edit.is_none()&&ui.forward.is_empty()){
        let (left,right)=g.axis();let [reply,close_reply,files,close_files]=crate::composer_geometry::combined_bar(left,right,y);
        p.fill(g.side,y,g.w-g.side+2,48,t.base);p.fill(g.side,y,g.w-g.side+2,1,t.line);p.fill(close_reply[0]+32,y+8,1,32,t.line);
        let row=m.row(id);let by=if m.stream{"Сообщение".into()}else{row.map(|r|m.author(&r.data)).unwrap_or_else(||"Источник не загружен".into())};p.text(reply[0],y+3,reply[2],21,&format!("Ответ · {by}"),BOLD,t.ink,DT_LEFT);p.text(reply[0],y+24,reply[2],20,&if m.stream{"••••••".into()}else{excerpt(row)},SUB,t.secondary,DT_LEFT);
        p.text(close_reply[0],y,close_reply[2],48,CLOSE,TINY_ICON,t.ink,DT_CENTER);
        p.text(files[0],y+3,files[2],21,&format!("Вложения · {} ▾",ui.uploads.len()),BOLD,t.ink,DT_LEFT);
        p.text(files[0],y+24,files[2],20,if m.stream{"••••••"}else{&ui.uploads.last().unwrap().name},SUB,t.secondary,DT_LEFT);p.text(close_files[0],y,close_files[2],48,CLOSE,TINY_ICON,t.ink,DT_CENTER);return
    }

    let mut toggle = None;
    let title;
    let names;
    let excerpt_text;
    let (icon, heading, detail) = if !ui.forward.is_empty() {
        title = format!("Переслать · {}", ui.forward.len());
        (FORWARD, title.as_str(), "Выбери чат слева")
    } else if let Some(upload) = ui.uploads.last().filter(|_| ui.edit.is_none()) {
        if ui.uploads.iter().any(|f|f.recent_lock.is_some()&&(f.can_photo||crate::media_input::video_demuxer(&f.path).is_some())){toggle=Some("Качество");}
        let kind=upload.actual_kind();
        let icon=if kind==crate::media_input::Kind::Photo{"\u{e91b}"}else{ATTACH};
        if ui.uploads.len() > 1 {
            title = format!(
                "{} · {} ▾",
                if ui.split_files {
                    "Раздельно"
                } else {
                    "Вложения"
                },
                ui.uploads.len()
            );
            names = ui
                .uploads
                .iter()
                .rev()
                .take(6)
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>()
                .join("  ·  ");
            (ATTACH, title.as_str(), names.as_str())
        } else {
            let bytes=upload.recent_lock.as_ref().map_or(0,|g|g.len());
            names=if upload.recent_lock.is_none(){format!("{} · Нужно проверить файл",upload.name)}else if upload.recent_lock.as_ref().is_some_and(|g|g.failed()){format!("{} · Ошибка SHA-256",upload.name)}else if upload.temp.is_none()&&upload.recent_lock.as_ref().and_then(|g|g.digest()).is_none(){format!("{} · Проверка SHA-256…",upload.name)}else{format!("{} · {:.1} МБ{}{}{}",upload.name,bytes as f64/1048576.,if upload.spoiler&&kind.spoiler(){" · спойлер"}else{""},if upload.strip_metadata{" · без EXIF"}else{""},upload.conversion.map(|q|format!(" → MP4 {}p",q.key())).unwrap_or_default())};
            (icon,kind.label(),names.as_str())
        }
    } else if let Some(edit) = &ui.edit {
        let text = if edit.sending {
            "Сохраняю изменения…"
        } else if ui.markdown() {
            "Изменение статьи · Markdown"
        } else if edit.caption {
            "Изменение подписи"
        } else {
            "Изменение сообщения"
        };
        excerpt_text=excerpt(m.row(edit.id));
        ("\u{e70f}", text, excerpt_text.as_str())
    } else if let Some(id) = ui.reply {
        let row = m.row(id);
        let by = row.map(|r| m.author(&r.data));
        let heading = if let Some(name) = by {
            title = if ui.format["reply_quote"].is_object(){format!("Цитата · локально · {name}")}else{format!("Ответ · {name}")};
            &title
        } else {
            if ui.format["reply_quote"].is_object(){"Цитата · локально"}else{"Ответ"}
        };
        excerpt_text=if crate::quote_ui::valid_draft_quote(m,ui,id){
            ui.format["reply_quote"]["quote"]["text"]["text"].as_str().map(|quote|row.map_or_else(||crate::preview_privacy::redact(0,0,quote,quote),|r|crate::rich::preview_excerpt(&r.data,quote))).unwrap_or_else(||excerpt(row))
        }else{"Цитата недоступна".into()};
        ("\u{e97a}", heading, excerpt_text.as_str())
    } else {
        return;
    };
    p.fill(g.side, y, g.w - g.side + 2, 48, t.base);
    p.fill(g.side, y, g.w - g.side + 2, 1, t.line);
    let (left,right)=g.axis();
    let compact=right-left<360;
    let x=left+if compact{12}else{60};
    let width = right - x - if toggle.is_some() { 168 } else { 60 };
    let thumb = ui.edit.is_none()
        && !compact
        && !m.stream
        && ui.uploads.last().is_some_and(|u| {
            u.kind==crate::media_input::Kind::Photo
                && ui.forward.is_empty()
                && u.recent_lock.as_ref().is_some_and(|guard|{
                    a.files.borrow_mut().pictures.paint_locked(a.hwnd,p.dc,&u.path,g.rect(left+12,y+6,36,36),crate::pictures::Shape::Image(g.s(10)),guard)
                })
        });
    if !thumb && !compact {
        p.pill(left+12,y+6,36,36,18,t.picked,t.base);
        p.text(left+12,y+6,36,36,icon,ICON,t.accent,DT_CENTER);
    }
    let heading=if m.stream && ui.reply.is_some() && ui.uploads.is_empty() && ui.edit.is_none() {"Ответ"} else {heading};
    p.text(x,y+2,width,22,heading,BOLD,t.accent,DT_LEFT);
    p.text(x,y+24,width,22,if m.stream{"••••••"}else{detail},SUB,t.secondary,DT_LEFT);
    if let Some(label) = toggle {
        p.pill(right-162,y+8,104,32,16,t.picked,t.base);
        p.text(right-158,y+8,96,32,label,SUB,t.accent,DT_CENTER);
    }
    p.text(right - 58, y, 58, 48, CLOSE, TINY_ICON, t.ink, DT_CENTER);
}

/// Keep the link control out of the empty composer. The shortcut is always
/// available; a visible link or an explicitly disabled preview reveals it.
pub unsafe fn link_control_visible(a:&App,ui:&crate::interaction::State)->bool {
    if ui.markdown(){return true}
    if !ui.uploads.is_empty() || ui.edit.as_ref().is_some_and(|e|e.caption) {return false}
    let fmt=if ui.edit.is_some(){&ui.editing}else{&ui.format};
    if crate::articles::preview_options(fmt,false)["is_disabled"]==true {return true}
    if fmt["entities"].as_array().is_some_and(|entities|entities.iter().any(|e| e["type"]["@type"]=="textEntityTypeTextUrl" || e["type"]["@type"]=="textEntityTypeUrl")){return true}
    if windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextLengthW(a.editor)==0{return false}
    crate::editor_snapshot::read(a.editor).link
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Submit {
    Preparing, Verifying, Missing, Saving, Save, Send, Offline, Empty, Denied, TooLong, Expired,
}
impl Submit {
    pub(crate) fn enabled(self) -> bool { matches!(self, Self::Send | Self::Offline | Self::Save) }
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Preparing => "Подготовка вложения. Отправка недоступна",
            Self::Verifying => "Проверка вложения. Отправка недоступна",
            Self::Missing => "Ошибка вложения. Проверь или восстанови файл",
            Self::Saving => "Сохранение изменений. Ожидается ответ Telegram",
            Self::Save => "Сохранить изменения",
            Self::Send => "Отправить сообщение",
            Self::Offline => "Отправить сообщение. Ожидается сеть",
            Self::Empty => "Отправить сообщение. Введи текст или добавь вложение",
            Self::Denied => "Действие недоступно в этом чате",
            Self::TooLong => "Сократи текст перед сохранением правки",
            Self::Expired => "Время отправки прошло. Выбери другое время",
        }
    }

    pub(crate) unsafe fn current(a:&App,m:&Model,ui:&crate::interaction::State) -> Self {
        if ui.edit.as_ref().is_some_and(|e| e.sending) {return Self::Saving}
        let Ok(resume)=a.resume.try_borrow() else {return Self::Preparing};
        if a.attachment_pending() || resume.restoring_files() {return Self::Preparing}
        if resume.missing_count()>0 || ui.uploads.iter().any(|u|u.recent_lock.as_ref().is_none_or(|g|g.failed())) {
            return Self::Missing
        }
        if ui.uploads.iter().any(|u|u.temp.is_none() && u.recent_lock.as_ref().is_some_and(|g|g.digest().is_none())) {
            return Self::Verifying
        }
        if !m.can_write() || ui.uploads.iter().any(|u|!m.can_media(u.actual_kind())) {return Self::Denied}
        if !a.send_mode_valid(){return Self::Expired}
        let input=crate::editor_snapshot::read(a.editor);
        if !caption_input(ui) && input.blank {return Self::Empty}
        if let Some(edit)=&ui.edit {
            let max=if ui.markdown(){crate::rich_message::SOURCE_LIMIT}else if edit.caption{a.text_limits().caption}else{a.text_limits().text};
            return if input.units>max {Self::TooLong}else{Self::Save}
        }
        if !m.demo && ui.uploads.is_empty() && !m.may_send(m.active) {return Self::Denied}
        if !m.connected && !m.demo {Self::Offline} else {Self::Send}
    }
}

pub unsafe fn draw(p: &Pen, m: &Model, t: &Theme, a: &App) {
    let p = &Pen {
        underlay: None,
        ..*p
    };
    let g = p.g;
    let bands=a.composer_bands(m);let y=bands.body_top;
    let s = g.side;
    let ui = a.ui.borrow();
    if ui.bar() {
        bar(p, m, t, &ui, a);
    }
    if let Some(label)=a.sender_label(m) {
        let sy=bands.sender_top;
        p.fill(s,sy,g.w-s+2,26,t.base);
        let (left,right)=g.axis();
        p.fill(left+12,sy,(right-left-24).max(1),1,t.line);
        p.text(left+16,sy,(right-left-32).max(1),26,&label,SUB,t.secondary,DT_LEFT);
    }
    if ui.recording.is_some() { return }
    let can_write=m.can_write();
    if !can_write || !ui.selected.is_empty() {
        p.fill(s,y,g.w-s+2,BOTTOM+g.extra+2,t.base);
        p.fill(s,y,g.w-s+2,1,t.line);
    }
    if !ui.selected.is_empty() {
        let label = format!("Выбрано {}", ui.selected.len());
        let (left,right)=g.axis();let cells=crate::composer_geometry::selection_cells(right,y);let start=cells[0][0];
        p.text(
            left + 24,
            y,
            (start - left - 32).max(1),
            BOTTOM,
            &label,
            NAME,
            t.ink,
            DT_LEFT,
        );
        for (i, glyph) in ["\u{e8c8}", FORWARD, "\u{e74d}", CLOSE].iter().enumerate() {
            let x = cells[i][0];
            let color = if i == 2 { t.danger } else { t.ink };
            p.pill(x + 4, y + 6, 40, 40, 20, t.field, t.base);
            p.text(x, y, 48, BOTTOM, glyph, ICON, color, DT_CENTER);
        }
        return;
    }
    if !can_write {
        p.text(
            s + 20,
            y,
            g.w - s - 40,
            BOTTOM,
            m.reason(),
            SUB,
            t.soft,
            DT_CENTER,
        );
        return;
    }
    // Keep the RichEdit on a single solid surface. Send is a separate
    // circular action aligned with the last input line at every height.
    let (left,right)=g.axis();
    let hint=counter(a,&ui);
    let start=left+8;
    p.fill(s,bands.body_top,g.w-s+2,BOTTOM+g.extra+2,t.wall);
    p.pill(start,bands.body_top+4,(right-start-52).max(1),BOTTOM+g.extra-8,22,t.base,t.wall);
    if let Some((label,over,rect))=hint { draw_counter(p,t,&label,over,rect); }
    let controls=g.composer();
    let [x,y,w,h]=controls.attach;
    p.text(x,y,w,h,ATTACH,ICON,t.secondary,DT_CENTER);
    if ui.markdown(){
        let [x,y,w,h]=controls.preview;
        p.text(x,y,w,h,"MD",BOLD,t.accent,DT_CENTER);
    }else if link_control_visible(a,&ui) {
        let fmt = if ui.edit.is_some() { &ui.editing } else { &ui.format };
        let enabled = crate::articles::preview_options(fmt, false)["is_disabled"] != true;
        let color = if enabled { t.accent } else { t.soft };
        // A compact link toggle, not permanent explanatory text above the field.
        let [x,y,w,h]=controls.preview;
        p.text(x,y,w,h,"\u{e71b}",TINY_ICON,color,DT_CENTER);
        if !enabled {
            p.fill(x+10, y + 29, 16, 1, color);
        }
    } else if a.inline_input_ready(){
        let [x,y,w,h]=controls.preview;
        p.text(x,y,w,h,"@",BOLD,t.accent,DT_CENTER);
    } else if a.reply_keyboard_available(){
        let [x,y,w,h]=controls.preview;
        p.text(x,y,w,h,"",ICON,t.secondary,DT_CENTER);
    }
    let [x,y,w,h]=controls.emoji;
    if a.picker_open(){p.pill(x+4,y+6,w-8,h-12,16,t.picked,t.base);}
    p.text(x,y,w,h,"\u{e899}",ICON,
        if a.picker_open() { t.accent } else { t.secondary }, DT_CENTER);
    let status=Submit::current(a,m,&ui);
    let primary=status.enabled();
    let invalid=matches!(status,Submit::Missing|Submit::TooLong|Submit::Denied|Submit::Expired);
    let glyph=match status {
        Submit::Preparing|Submit::Saving|Submit::Verifying=>"\u{e823}",
        Submit::Save=>"\u{e73e}",
        _ if invalid=>"\u{e783}",
        _=>"\u{e724}",
    };
    let [x,y,w,h]=controls.send;
    p.pill(x+2,y+2,w-4,h-4,20,if primary {t.accent} else {t.field},t.wall);
    let ink=if invalid{t.danger}else if primary{t.on_accent}else{t.secondary};
    p.text(x,y,w,h,glyph,ICON,ink,DT_CENTER);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limit_hint_names_the_input_and_explains_the_sign() {
        assert_eq!(limit_label(false,"8",false),"Текст · Осталось 8");
        assert_eq!(limit_label(true,"0",false),"Подпись · Осталось 0");
        assert_eq!(limit_label(false,"-8",true),"Текст · Сократить на 8");
        assert_eq!(limit_label(true,"-65535",true),"Подпись · Сократить на 65535");
    }
}
