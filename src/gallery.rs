//! Two owned popups: a dim backdrop and a clipped opaque native media surface.
//! No screenshots or copies of other windows are needed.
use super::*;
use crate::{dialogs::Message, media::Attachment, player::Player, transfers::Goal};
const READY: u32 = WM_APP + 185;
const SURFACE: u32 = 0x171717;
const FG: u32 = 0xf5f5f5;
const MUTED: u32 = 0xbcbcbc;
const BAR: i32 = 72;
#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(p: *mut std::ffi::c_void, mode: u32) -> i32;
    fn CoUninitialize();
}
#[derive(Default)]
pub struct Gallery {
    dim: Cell<HWND>,
    win: Cell<HWND>,
    video: Cell<HWND>,
    pub file: Cell<i64>,
    identity:RefCell<Option<(i64,i64,String,bool,bool,u64)>>,
    pub audio:RefCell<crate::audio_ui::Inline>,
    pub voice_rate:Cell<crate::audio_speed::Rate>,pub voice_chain:Cell<bool>,
    player: RefCell<Option<Player>>,
    gif:RefCell<Option<crate::gif_player::GifPlayer>>,
    com: Cell<bool>,
    muted: Cell<bool>,
    error: RefCell<String>,
    original:RefCell<Option<String>>,
    fallback:RefCell<Option<crate::tgs::codec::PlaybackJob>>,
    converted:RefCell<Option<std::sync::Arc<crate::paste::Temporary>>>,
    fallback_tried:Cell<bool>,
    started:Cell<Option<std::time::Instant>>,
    bounds: Cell<[i32; 4]>,
}
impl Gallery {
    pub fn owner(&self, parent: HWND) -> HWND {
        if self.win.get().is_null() {
            parent
        } else {
            self.win.get()
        }
    }
    pub unsafe fn repaint(&self) {
        let h = self.win.get();
        if !h.is_null() {
            InvalidateRect(h, null(), 0);
        }
    }
    pub unsafe fn ready(&self) {
        if !self.win.get().is_null() {
            PostMessageW(self.win.get(), READY, 0, 0);
        }
    }
    unsafe fn close_video(&self){
        self.player.take();self.converted.take();self.started.set(None);
        let child=self.video.replace(null_mut());if !child.is_null(){DestroyWindow(child);}
        if self.com.replace(false){CoUninitialize();}
    }
    unsafe fn stop(&self){
        if !self.win.get().is_null(){KillTimer(self.win.get(),crate::timer_ids::GALLERY);}
        self.gif.take();self.fallback.take();self.close_video();
        self.original.take();self.fallback_tried.set(false);
        self.error.borrow_mut().clear();
    }
}
fn fit(g: Geo, media: &Attachment) -> [i32; 4] {
    let (w, h) = if media.width > 0 && media.height > 0 {
        (media.width as f64, media.height as f64)
    } else {
        (16., 9.)
    };
    let scale = (((g.w - 132).max(1) as f64 / w).min((g.h - 2 * BAR).max(1) as f64 / h)).min(
        if media.is_video() {
            f64::INFINITY
        } else {
            96. / g.dpi as f64
        },
    );
    let (w, h) = (
        (w * scale).round().max(1.) as i32,
        (h * scale).round().max(1.) as i32,
    );
    [(g.w - w) / 2, (g.h - h) / 2, w, h]
}
fn gallery_ids(a:&App,m: &Model) -> Vec<i64> {
    m.selected()
        .into_iter()
        .flat_map(|c| c.recent.iter())
        .filter(|r| r.data.attachment.as_deref().is_some_and(Attachment::viewable)&&a.media_visible(&r.data))
        .map(|r| r.data.id)
        .collect()
}
fn timestamp(t: f64) -> String {
    let secs = t as u64;
    format!("{}:{:02}", secs / 60, secs % 60)
}
unsafe fn geometry(h: HWND) -> Geo {
    let r = client(h);
    Geo::from_pixels(r.right, r.bottom, GetDpiForWindow(h).max(96) as i32)
}
impl App {
    pub unsafe fn hide_gallery(&self) {
        let v = &self.gallery;
        let old = v.file.replace(0);v.identity.take();
        if old != 0 {
            self.forget_view(old);
        }
        v.stop();
        let top = v.win.replace(null_mut());
        let back = v.dim.replace(null_mut());
        if !top.is_null() {
            DestroyWindow(top);
        }
        if !back.is_null() {
            DestroyWindow(back);
        }
    }
    unsafe fn create_gallery(&self) -> bool {
        let v = &self.gallery;
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(
            MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST),
            &mut info,
        ) == 0
        {
            return false;
        }
        let r = info.rcMonitor;
        let class = w!("Hadal.Media");
        let inst = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window),
            hInstance: inst,
            lpszClassName: class,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..zeroed()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return false;
        }
        let make = |owner, ex| {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | ex,
                class,
                w!("Hadal"),
                WS_POPUP | WS_CLIPCHILDREN,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                owner,
                null_mut(),
                inst,
                null(),
            )
        };
        let dim = make(self.hwnd, WS_EX_LAYERED | WS_EX_NOACTIVATE);
        if dim.is_null() {
            return false;
        }
        v.dim.set(dim);
        SetWindowLongPtrW(dim, GWLP_USERDATA, self as *const _ as isize);
        SetLayeredWindowAttributes(dim, 0, 230, LWA_ALPHA);
        let h = make(dim, 0);
        if h.is_null() {
            self.hide_gallery();
            return false;
        }
        v.win.set(h);
        SetWindowLongPtrW(h, GWLP_USERDATA, self as *const _ as isize);
        true
    }
    pub unsafe fn show_gallery(&self, msg: &Message, media: &Attachment) -> bool {
        if self.locked.get()||self.model.borrow().stream{return false}
        let v = &self.gallery;
        if v.win.get().is_null() && !self.create_gallery() {
            self.alert("Не удалось открыть просмотр.");
            return false;
        }
        let old = v.file.replace(media.file.id);
        if old != 0 && old != media.file.id {
            self.forget_view(old);
        }
        v.stop();
        let private=self.model.borrow().selected().is_some_and(|c|c.private);v.identity.replace(Some((msg.chat_id,msg.id,media.kind.clone(),msg.protected,private,self.transfer_revision(msg.chat_id,msg.id))));
        self.ui.borrow_mut().zoom = Some(msg.id);
        self.sync_motion();
        self.input_visible();
        let h = v.win.get();
        let g = geometry(h);
        let bounds = fit(g, media);
        v.bounds.set(bounds);
        let [x, y, w, height] = bounds;
        let r = g.rect(x, y, w, height);
        let region = CreateRectRgnIndirect(&r);
        let ids = gallery_ids(self,&self.model.borrow());
        let pos = ids.iter().position(|&id| id == msg.id).unwrap_or_default();
        let add = |x, y, w, h, r| {
            let b = g.rect(x, y, w, h);
            let extra =
                CreateRoundRectRgn(b.left, b.top, b.right + 1, b.bottom + 1, g.s(r), g.s(r));
            CombineRgn(region, region, extra, RGN_OR);
            DeleteObject(extra);
        };
        add(0, g.h - BAR, g.w + 2, BAR + 2, 0);
        add(g.w - 54, 12, 40, 40, 40);
        if pos > 0 {
            add(12, g.h / 2 - 24, 44, 48, 44);
        }
        if pos + 1 < ids.len() {
            add(g.w - 56, g.h / 2 - 24, 44, 48, 44);
        }
        if SetWindowRgn(h, region, 1) == 0 {
            DeleteObject(region);
        }
        if IsWindowVisible(self.hwnd) != 0 {
            ShowWindow(v.dim.get(), SW_SHOWNA);
            ShowWindow(h, SW_SHOW);
            SetFocus(h);
        }
        v.repaint();
        true
    }
    pub(crate) unsafe fn gallery_reconcile(&self){if !self.gallery.win.get().is_null()&&self.gallery_message().is_none(){let file=self.gallery.file.get();self.ui.borrow_mut().zoom=None;self.gallery.stop();ShowWindow(self.gallery.win.get(),SW_HIDE);ShowWindow(self.gallery.dim.get(),SW_HIDE);self.cancel_gallery_view(file);self.hide_gallery();self.refresh_ui();}}
    fn gallery_message(&self) -> Option<Message> {
        let id = self.ui.borrow().zoom?;
        let m = self.model.borrow();
        if self.locked.get()||m.stream{return None}
        let msg = &m.row(id)?.data;
        if !self.media_visible(msg)||msg.attachment.as_ref().is_some_and(|a|self.files.borrow().secret_excluded(a.file.id)){return None;}
        msg.attachment
            .as_ref()
            .filter(|a| a.file.id == self.gallery.file.get() && a.viewable()&&self.gallery.identity.borrow().as_ref().is_some_and(|(chat,id,kind,protected,private,revision)|*chat==msg.chat_id&&*id==msg.id&&kind==&a.kind&&*protected==msg.protected&&*private==m.selected().is_some_and(|c|c.private)&&*revision==self.transfer_revision(msg.chat_id,msg.id)))
            .map(|_| msg.clone())
    }
    fn ordinary_gallery(&self,msg:&Message)->bool{
        if self.gallery.win.get().is_null()||self.ui.borrow().zoom!=Some(msg.id)||self.locked.get()||msg.protected||msg.restricted||!msg.archive_safe{return false}
        let m=self.model.borrow();
        m.current_id()==Some(msg.chat_id)&&!m.stream&&m.selected().is_some_and(|c|!c.private&&c.real.as_ref().is_some_and(|d|d.kind!="secret"))
            &&msg.attachment.as_ref().is_some_and(|a|a.is_video()&&!self.files.borrow().secret_excluded(a.file.id))&&self.media_visible(msg)
    }
    unsafe fn open_gallery_player(&self,path:&str)->Result<(),String>{
        if self.gallery_message().is_none(){return Err("Доступ к медиа изменился.".into())}
        let v=&self.gallery;let expected=v.identity.borrow().clone();let expected_file=v.file.get();v.close_video();
        let h=v.win.get();if h.is_null(){return Err("Окно просмотра закрыто.".into())}
        let [x,y,w,height]=v.bounds.get();let b=geometry(h).rect(x,y,w,height);
        let child=CreateWindowExW(0,w!("Hadal.Media"),null(),WS_CHILD,b.left,b.top,b.right-b.left,b.bottom-b.top,h,null_mut(),GetModuleHandleW(null()),null());
        if child.is_null(){return Err("Не удалось создать окно видео".into())}
        SetWindowLongPtrW(child,GWLP_USERDATA,self as *const _ as isize);v.video.set(child);
        v.com.set(CoInitializeEx(null_mut(),2)>=0);
        match Player::open(child,std::path::Path::new(path)){
            Ok(p)=>{
                if v.video.get()!=child||v.win.get()!=h||v.file.get()!=expected_file||*v.identity.borrow()!=expected||self.gallery_message().is_none(){
                    drop(p);
                    if v.video.get()==child&&v.win.get()==h&&*v.identity.borrow()==expected{v.close_video();}
                    return Err("Доступ к медиа или окно просмотра изменились.".into())
                }
                p.mute(v.muted.get());v.player.replace(Some(p));v.started.set(Some(std::time::Instant::now()));v.error.borrow_mut().clear();ShowWindow(child,SW_SHOWNA);SetTimer(h,crate::timer_ids::GALLERY,200,None);Ok(())}
            Err(e)=>{if v.video.get()==child&&v.win.get()==h&&*v.identity.borrow()==expected{v.close_video();}Err(e)}
        }
    }
    unsafe fn gallery_fallback(&self,ordinary:bool,why:String){
        let v=&self.gallery;
        if !ordinary||v.fallback_tried.replace(true){v.error.replace(why);return}
        let Some(path)=v.original.borrow().clone()else{v.error.replace(why);return};
        v.close_video();
        match crate::tgs::codec::PlaybackJob::start(path,true,ordinary){
            Ok(job)=>{v.fallback.replace(Some(job));v.error.replace("Подготовка нативного воспроизведения…".into());SetTimer(v.win.get(),crate::timer_ids::GALLERY,200,None);},
            Err(e)=>{v.error.replace(e);}
        }
        v.repaint();
    }
    unsafe fn media_ready(&self){
        let v=&self.gallery;v.repaint();
        let Some(msg)=self.gallery_message()else{return};
        let identity=v.identity.borrow().clone();
        let Some(media)=msg.attachment.as_ref().filter(|a|a.is_video())else{return};
        if !v.video.get().is_null()||v.gif.borrow().is_some()||v.original.borrow().is_some(){return}
        let path=self.files.borrow().latest(&media.file).path.clone();if path.is_empty(){return}
        v.original.replace(Some(path.clone()));
        if media.kind=="animation"&&crate::gif_player::is_gif(&path){
            match crate::gif_player::GifPlayer::open(&path,crate::visual_system::motion_enabled(self.preferences.get().effective_motion())){
                Ok(player)=>{let play=player.playing();v.gif.replace(Some(player));if play{SetTimer(v.win.get(),crate::timer_ids::GALLERY,20,None);}v.repaint();},
                Err(e)=>{v.error.replace(e);v.repaint();}
            }return
        }
        if let Err(err)=self.open_gallery_player(&path){
            if *v.identity.borrow()==identity&&self.gallery_message().is_some(){self.gallery_fallback(self.ordinary_gallery(&msg),err);}
        }
    }
    unsafe fn gallery_playback_tick(&self){
        let v=&self.gallery;
        if self.files.borrow().secret_excluded(v.file.get()){self.dismiss();return}
        let Some(msg)=self.gallery_message()else{self.gallery_reconcile();return};let ordinary=self.ordinary_gallery(&msg);
        if !ordinary&&(v.fallback.borrow().is_some()||v.converted.borrow().is_some()){
            v.fallback.take();v.close_video();v.error.replace("Доступ к медиа изменился.".into());KillTimer(v.win.get(),crate::timer_ids::GALLERY);v.repaint();return
        }
        let result=v.fallback.borrow().as_ref().and_then(|job|job.poll());
        if let Some(result)=result{
            v.fallback.take();
            match result{
                Ok(file)=>{let path=file.0.to_str().unwrap_or_default().to_owned();
                    let identity=v.identity.borrow().clone();
                    match self.open_gallery_player(&path){Ok(())=>{v.converted.replace(Some(file));},Err(e)=>{if *v.identity.borrow()==identity{v.error.replace(e);}}}
                },Err(e)=>{v.error.replace(e);}
            }
            v.repaint();
        }
        let failed=v.player.borrow().as_ref().is_some_and(|p|{
            let (now,len)=p.time();
            if p.playing()||now>0.&&len>0.{v.started.set(None);false}
            else{v.started.get().is_some_and(|t|t.elapsed()>std::time::Duration::from_secs(8))}
        });
        if failed{v.close_video();self.gallery_fallback(ordinary,"Windows не поддерживает видеокодек.".into());v.repaint();}
        if v.player.borrow().is_none()&&v.fallback.borrow().is_none(){KillTimer(v.win.get(),crate::timer_ids::GALLERY);}
    }
    unsafe fn move_gallery(&self, delta: isize) {
        if self.gallery_message().is_none(){self.gallery_reconcile();return}
        let ids = gallery_ids(self,&self.model.borrow());
        let Some(at) = ids.iter().position(|&id| Some(id) == self.ui.borrow().zoom) else {
            return;
        };
        let Some(id) = at.checked_add_signed(delta).and_then(|i| ids.get(i)) else {
            return;
        };
        let next = self.model.borrow().row(*id).map(|r| r.data.clone());
        if let Some(msg) = next {
            self.attachment_action(&msg, Goal::View);
        }
    }
    unsafe fn gallery_save(&self, copy: bool) {
        if let Some(msg) = self.gallery_message() {
            let Some(a) = msg.attachment.as_ref() else {
                return;
            };
            if self.transfer_state(&a.file).0 && !(copy && a.is_video()) {
                self.attachment_action(&msg, if copy { Goal::Copy } else { Goal::Save });
            }
        }
    }
    pub unsafe fn gallery_key(&self, hwnd: HWND, key: u16) -> bool {
        let v = &self.gallery;
        if v.win.get().is_null()
            || (hwnd != v.win.get() && hwnd != v.video.get() && hwnd != v.dim.get())
        {
            return false;
        }
        if self.busy.get() {
            return true;
        }
        if self.gallery_message().is_none(){self.gallery_reconcile();return true}
        let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
        match key {
            VK_ESCAPE => {
                self.dismiss();
            }
            VK_S if ctrl => self.gallery_save(false),
            VK_C if ctrl => self.gallery_save(true),
            VK_SPACE if v.gif.borrow().is_some()=>{
                let mut gif=v.gif.borrow_mut();
                let p=gif.as_mut().unwrap();p.toggle();
                if p.playing(){SetTimer(v.win.get(),crate::timer_ids::GALLERY,20,None);}else{KillTimer(v.win.get(),crate::timer_ids::GALLERY);}
                drop(gif);v.repaint();
            }
            VK_LEFT | VK_RIGHT if !ctrl => self.move_gallery(if key == VK_LEFT { -1 } else { 1 }),
            _ => {
                if let Some(p) = v.player.borrow().as_ref() {
                    match key {
                        VK_SPACE => {p.toggle();v.started.set(None);},
                        VK_M => {
                            v.muted.set(!v.muted.get());
                            p.mute(v.muted.get());
                        }
                        VK_LEFT | VK_RIGHT => {
                            let (t, len) = p.time();
                            p.seek((t + if key == VK_LEFT { -5. } else { 5. }).clamp(0., len));
                        }
                        _ => {}
                    }
                }
            }
        }
        true
    }
}

impl App {
    unsafe fn draw_gallery(&self, p: &Pen) {
        let g = p.g;
        let v = &self.gallery;
        p.fill(0, 0, g.w + 2, g.h + 2, SURFACE);
        let Some(msg) = self.gallery_message() else {
            return;
        };
        let Some(a) = msg.attachment.as_ref() else {
            return;
        };
        let (ready, _) = self.transfer_state(&a.file);
        let [x, y, w, h] = v.bounds.get();
        let bottom = g.h - BAR;
        if RectVisible(p.dc, &g.rect(x, y, w, h)) != 0 && v.player.borrow().is_none() {
            p.fill(x, y, w, h, 0x101010);
            let mut label = String::new();
            if !ready {
                if let Some(t) = a
                    .thumb
                    .as_ref()
                    .filter(|_| self.preferences.get().effective_thumbnails())
                {
                    self.preview(p, t, [x, y, w, h], 0);
                }
                label = self.file_status(&a.file);
            } else if let Some(gif)=v.gif.borrow().as_ref(){
                if !gif.draw(p.dc,g.rect(x,y,w,h)){label="GIF не удалось нарисовать".into();}
            } else if a.is_video() {
                label = v.error.borrow().clone();
                if label.is_empty() {
                    label = "Открываю видео…".into();
                }
            } else if !self.preview(p, &a.file, [x, y, w, h], 0) {
                label = if self.decode_failed(&a.file) {
                    "Формат фото недоступен"
                } else {
                    "Открываю фото…"
                }
                .into();
            }
            if !label.is_empty() {
                let bw = w.min(450);
                let left = (g.w - bw) / 2;
                p.pill(left, g.h / 2 - 21, bw, 42, 12, 0x252525, 0x101010);
                p.text(
                    left + 5,
                    g.h / 2 - 21,
                    bw - 10,
                    42,
                    &label,
                    SUB,
                    FG,
                    DT_CENTER,
                );
            }
        }
        let m = self.model.borrow();
        let ids = gallery_ids(self,&m);
        let pos = ids.iter().position(|&id| id == msg.id).unwrap_or_default();
        let Some(chat) = m.selected() else { return };
        let Some(row) = m.row(msg.id) else { return };
        let title = format!(
            "{}  {} из {}",
            if a.kind=="animation"{"GIF"}else if a.is_video() {
                "Видео"
            } else {
                "Фото"
            },
            pos + 1,
            ids.len()
        );
        p.text(10, g.h / 2 - 24, 48, 48, "\u{e76b}", ICON, FG, DT_CENTER);
        p.text(
            g.w - 58,
            g.h / 2 - 24,
            48,
            48,
            "\u{e76c}",
            ICON,
            FG,
            DT_CENTER,
        );
        p.text(g.w - 54, 12, 40, 40, "\u{e711}", ICON, FG, DT_CENTER);
        p.text(20, bottom + 10, 215, 24, &title, BOLD, FG, 0);
        p.text(
            20,
            bottom + 34,
            215,
            24,
            &format!("{}  ·  {}", chat.name, row.time),
            SUB,
            MUTED,
            0,
        );
        if ready && !msg.protected && !chat.private {
            p.text(g.w - 65, bottom, 58, BAR, "\u{e896}", ICON, FG, DT_CENTER);
        }
        let caption = crate::rich_semantics::masked(&a.caption,&msg.format).replace(['\r', '\n'], " ");
        if let Some(player) = v.player.borrow().as_ref() {
            let (time, len) = player.time();
            let start = 288;
            let width = (g.w - 260 - start).max(1);
            let cy = if caption.is_empty() {
                bottom + 36
            } else {
                bottom + 24
            };
            let glyph = if player.playing() {
                "\u{e769}"
            } else {
                "\u{e768}"
            };
            p.text(235, cy - 20, 48, 40, glyph, ICON, FG, DT_CENTER);
            p.pill(start, cy - 2, width, 4, 2, 0x505050, SURFACE);
            let dx = (width as f64 * (time / len.max(0.001)).min(1.0)) as i32;
            if dx > 0 {
                p.pill(start, cy - 2, dx, 4, 2, FG, SURFACE);
            }
            p.pill(start + dx - 5, cy - 5, 10, 10, 5, FG, SURFACE);
            p.text(
                g.w - 250,
                cy - 15,
                126,
                30,
                &format!("{} / {}", timestamp(time), timestamp(len)),
                SUB,
                MUTED,
                DT_CENTER,
            );
            p.text(
                g.w - 120,
                cy - 20,
                50,
                40,
                if v.muted.get() {
                    "\u{e74f}"
                } else {
                    "\u{e767}"
                },
                ICON,
                FG,
                DT_CENTER,
            );
            p.text(
                245,
                bottom + 41,
                g.w - 385,
                23,
                &caption,
                SUB,
                MUTED,
                DT_CENTER,
            );
        } else if let Some(gif)=v.gif.borrow().as_ref(){
            p.text(235,bottom+12,48,40,if gif.playing(){"\u{e769}"}else{"\u{e768}"},ICON,FG,DT_CENTER);
            p.text(290,bottom+12,g.w-370,40,&caption,SUB,MUTED,DT_LEFT);
        } else if !caption.is_empty() {
            // DrawTextW can read the first WCHAR even with a zero length.
            // Always give it a terminated string, including before video startup.
            let text: Vec<u16> = caption.encode_utf16().take(500).chain([0]).collect();
            SelectObject(p.dc, p.fonts.0[SUB]);
            SetTextColor(p.dc, rgb(FG));
            let mut area = g.rect(245, bottom + 9, g.w - 335, 54);
            DrawTextW(
                p.dc,
                text.as_ptr(),
                -1,
                &mut area,
                DT_NOPREFIX | DT_WORDBREAK | DT_END_ELLIPSIS | DT_CENTER,
            );
        }
    }
    unsafe fn gallery_click(&self, h: HWND, x: i32, y: i32) {
        let v = &self.gallery;
        if self.busy.get() {
            return;
        }
        if self.gallery_message().is_none(){self.gallery_reconcile();return}
        if h == v.dim.get() {
            self.dismiss();
            return;
        }
        if h == v.video.get() {
            self.gallery_key(h, VK_SPACE);
            return;
        }
        let g = geometry(h);
        if y >= g.h - BAR {
            if x > g.w - 70 {
                self.gallery_save(false);
            } else if x >= g.w - 125 {
                self.gallery_key(h, VK_M);
            } else if (235..283).contains(&x) {
                self.gallery_key(h, VK_SPACE);
            } else if (283..g.w - 254).contains(&x) {
                if let Some(p) = v.player.borrow().as_ref() {
                    let ratio = ((x - 288) as f64 / (g.w - 548).max(1) as f64).clamp(0., 1.);
                    p.seek(p.time().1 * ratio);
                }
            }
        } else if (y - g.h / 2).abs() < 27 && (x < 60 || x > g.w - 60) {
            self.move_gallery(if x < 60 { -1 } else { 1 });
        } else if v.gif.borrow().is_some(){
            self.gallery_key(h,VK_SPACE);
        } else {
            self.dismiss();
        }
    }
}
unsafe extern "system" fn window(h: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let raw = GetWindowLongPtrW(h, GWLP_USERDATA) as *const App;
    if raw.is_null() {
        return DefWindowProcW(h, msg, wp, lp);
    }
    let a = &*raw;
    let v = &a.gallery;
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(h, &mut ps);
            if h == v.dim.get() {
                SetDCBrushColor(dc, rgb(0x191919));
                FillRect(dc, &ps.rcPaint, GetStockObject(DC_BRUSH));
            } else if h == v.video.get() {
                if let Some(p) = v.player.borrow().as_ref() {
                    p.update();
                }
            } else if h == v.win.get() {
                let g = geometry(h);
                paint_buffered(dc, ps.rcPaint, |dc| {
                    a.draw_gallery(&Pen {
                        dc,
                        g,
                        fonts: &a.fonts.borrow(),
                        underlay: None,
                    })
                });
            }
            EndPaint(h, &ps);
        }
        WM_ERASEBKGND => return 1,
        WM_LBUTTONDOWN => {
            let g = geometry(h);
            a.gallery_click(
                h,
                g.unit(lp as i16 as i32),
                g.unit((lp >> 16) as i16 as i32),
            );
        }
        WM_MOUSEWHEEL => {
            if !a.busy.get() {
                a.move_gallery(if (wp >> 16) as i16 > 0 { -1 } else { 1 });
            }
        }
        WM_SETCURSOR if lp as u16 == HTCLIENT as u16 => {
            SetCursor(LoadCursorW(null_mut(), IDC_HAND));
            return 1;
        }
        READY if h == v.win.get() => a.media_ready(),
        WM_TIMER if h == v.win.get() && wp == crate::timer_ids::GALLERY => {
            if a.gallery_message().is_none(){a.gallery_reconcile();return 0}
            if let Some(gif)=v.gif.borrow_mut().as_mut(){
                if gif.tick(){InvalidateRect(h,null(),0);}
                if !gif.playing(){KillTimer(h,crate::timer_ids::GALLERY);}
                return 0;
            }
            a.gallery_playback_tick();
            let g = geometry(h);
            InvalidateRect(h, &g.rect(230, g.h - BAR, g.w - 230, BAR), 0);
        }
        WM_CLOSE | WM_DISPLAYCHANGE => {
            if !a.busy.get() {
                a.dismiss();
            }
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(h, GWLP_USERDATA, 0);
            return DefWindowProcW(h, msg, wp, lp);
        }
        _ => return DefWindowProcW(h, msg, wp, lp),
    }
    0
}

#[cfg(test)]
impl App {
    // Hidden test windows don't normally get WM_PAINT. Exercise the same
    // renderer before the first frame and again during playback.
    unsafe fn test_gallery_paint(&self) {
        let h = self.gallery.win.get();
        let dc = GetDC(h);
        assert!(!dc.is_null());
        let g = geometry(h);
        assert!(g.w > 0 && g.h > 0);
        paint_buffered(dc, client(h), |dc| {
            self.draw_gallery(&Pen {
                dc,
                g,
                fonts: &self.fonts.borrow(),
                underlay: None,
            })
        });
        ReleaseDC(h, dc);
    }
    pub unsafe fn test_gallery(&self, video: std::path::PathBuf) {
        use serde_json::json;
        use std::time::{Duration, Instant};
        let h = self.gallery.win.get();
        assert_ne!(IsWindow(h), 0);
        self.test_gallery_paint();
        let mut caption = {
            let mut m = self.model.borrow_mut();
            let photo = m.chats[0]
                .recent
                .iter_mut()
                .find(|r| r.data.id == 10)
                .unwrap()
                .data
                .attachment
                .as_mut()
                .unwrap();
            std::mem::take(&mut photo.caption)
        };
        eprintln!("Paint photo with empty caption");
        self.test_gallery_paint();
        {
            let mut m = self.model.borrow_mut();
            let photo = m.chats[0]
                .recent
                .iter_mut()
                .find(|r| r.data.id == 10)
                .unwrap()
                .data
                .attachment
                .as_mut()
                .unwrap();
            std::mem::swap(&mut photo.caption, &mut caption);
        }
        let mut data=dialogs::message(&json!({"id":80,"chat_id":123,"can_be_saved":true,"content":{"@type":"messageVideo","video":{"width":1280,"height":720,"video":{"id":987,"local":{"is_downloading_completed":true,"path":video}}}}})).unwrap();
        data.chat_id = 0;
        self.model.borrow_mut().chats[0].recent.push(Line {
            data,
            time: "18:08".into(),
            body: "Видео".into(),
        });
        self.gallery_key(h, VK_RIGHT);
        assert_eq!(self.ui.borrow().zoom, Some(80));
        eprintln!("Paint video with empty caption before startup");
        self.test_gallery_paint();
        let start = Instant::now();
        loop {
            let mut msg: MSG = zeroed();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if self
                .gallery
                .player
                .borrow()
                .as_ref()
                .is_some_and(|p| p.time().1 > 0. && p.playing())
            {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "Failed video playback: {}",
                self.gallery.error.borrow()
            );
            std::thread::sleep(Duration::from_millis(15));
        }
        self.test_gallery_paint();
        let child = self.gallery.video.get();
        assert_ne!(IsWindow(child), 0);
        self.gallery_key(h, VK_SPACE);
        self.gallery_key(h, VK_LEFT);
        assert_eq!(self.ui.borrow().zoom, Some(10));
        assert_eq!(IsWindow(child), 0);
        assert!(self.gallery.player.borrow().is_none());
        self.gallery_key(h, VK_ESCAPE);
        assert_eq!(IsWindow(h), 0);
        assert!(self.show_editor());
        self.model.borrow_mut().chats[0].recent.pop();
        let data = self.model.borrow().row(10).unwrap().data.clone();
        self.attachment_action(&data, Goal::View);
        eprintln!("Gallery photo -> MP4 playback -> photo -> Esc verified.");
    }
}
