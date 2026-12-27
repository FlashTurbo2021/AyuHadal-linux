use super::*;
use std::time::Instant;
use windows_sys::Win32::Graphics::Dwm::*;

pub const WALL_CLOCK: usize = crate::timer_ids::WALL;
const INTERVAL: u32 = 48;

impl App {
    pub unsafe fn titlebar(&self) {
        crate::visual_system::native_theme(self.search);crate::visual_system::native_theme(self.editor);
        let set = |key: i32, value: u32| {
            DwmSetWindowAttribute(self.hwnd, key as u32, (&value as *const u32).cast(), 4);
        };
        set(DWMWA_USE_IMMERSIVE_DARK_MODE, crate::visual_system::wallpaper_allowed() as u32);
        if crate::visual_system::high_contrast(){
            set(DWMWA_CAPTION_COLOR,0xffffffff);
            set(DWMWA_TEXT_COLOR,0xffffffff);
            set(DWMWA_BORDER_COLOR,0xffffffff);
        }else{
            let t = crate::view::theme();
            set(DWMWA_CAPTION_COLOR, rgb(t.base));
            set(DWMWA_TEXT_COLOR, rgb(t.ink));
            set(DWMWA_BORDER_COLOR, rgb(t.line));
        }
    }
    #[cfg(test)]
    pub unsafe fn change_wall(&self) {
        // The animation smoke fixture compares waves, stars and a bare wall.
        // The static setting is covered separately with a stopped clock.
        let kind = self.model.borrow().wallpaper;
        self.set_wall((kind + 1) % 3);
    }
    #[cfg(test)]
    pub unsafe fn set_wall(&self, kind: u8) {
        self.model.borrow_mut().wallpaper = kind;
        self.frame.borrow_mut().release();
        self.sync_motion();
        InvalidateRect(self.hwnd, null(), 0);
    }
    pub unsafe fn sync_motion(&self) {
        self.sync_tgs();if self.locked.get()||IsWindowVisible(self.hwnd)==0||IsIconic(self.hwnd)!=0{if let Ok(mut files)=self.files.try_borrow_mut(){files.release_hidden_pixels();}crate::rich_layout::release_raster_surface();}
        let kind=if self.locked.get(){0}else{self.model.borrow().wallpaper};
        let prefs=self.preferences.get();
        let active = !self.locked.get() && !self.panel.open() && !self.contact_is_open()
            && self.ui.borrow().zoom.is_none()&&!self.picker_open()&&!self.reading_scene_active()
            && self.model.borrow().selected().is_some()
            && appearance::wall_moves(kind,prefs)
            && (self.bench_motion.get()
                || (self.active.get()
                    && IsWindowVisible(self.hwnd) != 0
                    && IsIconic(self.hwnd) == 0));
        let running = self.clock.borrow().last.is_some();
        if active && !running {
            if SetTimer(self.hwnd, WALL_CLOCK, INTERVAL, None) != 0 {
                self.clock.borrow_mut().last = Some(Instant::now());
            }
        } else if !active {
            if running {
                KillTimer(self.hwnd, WALL_CLOCK);
            }
            self.clock.borrow_mut().last = None;
            if self.locked.get()||IsWindowVisible(self.hwnd)==0||IsIconic(self.hwnd)!=0||!appearance::wall_visible(kind,prefs){self.frame.borrow_mut().release();}
        }
    }
    pub unsafe fn step(&self) {
        if self.locked.get()||self.panel.open()||self.contact_is_open()||self.picker_open()||self.reading_scene_active()||self.ui.borrow().zoom.is_some()||IsWindowVisible(self.hwnd)==0||IsIconic(self.hwnd)!=0{self.sync_motion();return;}
        if self.clock.borrow().last.is_none() {
            return;
        }
        self.clock.borrow_mut().advance();
        let area=self.history_region(&self.model.borrow());
        let bench = self.bench_motion.get();
        if !bench && GetUpdateRect(self.hwnd, null_mut(), 0) != 0 {
            return;
        }
        let dc = GetDC(self.hwnd);
        if dc.is_null() {
            return;
        }
        let updated = self.frame.borrow_mut().animate_styled(
            dc,
            area,
            self.geo.get().dpi,
            self.model.borrow().wallpaper,
            self.clock.borrow().time,
            self.preferences.get().personalization(),
        );
        if !updated {
            if bench {
                self.render(dc, area);
            } else {
                InvalidateRect(self.hwnd, &area, 0);
            }
        }
        if bench {
            GdiFlush();
            SetPropW(
                self.hwnd,
                w!("HadalFrameCount"),
                (self.clock.borrow().ticks + 1) as HANDLE,
            );
        }
        ReleaseDC(self.hwnd, dc);
    }
}
