//! A placeholder is not proof that the user has seen the item. Couple
//! direct sends to the exact visible GIF and location in the current view.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct GifStamp {
    generation: u64,
    file: i64,
    thumb: Option<i64>,
    query: Option<i64>,
    rect: [i32; 4],
}

impl GifStamp {
    pub(super) fn new(generation: u64, gif: &Gif, rect: [i32; 4]) -> Self {
        Self {
            generation,
            file: gif.file.id,
            thumb: gif.thumb.as_ref().map(|f| f.id),
            query: gif.inline.as_ref().map(|(id, _)| *id),
            rect,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    Send,
    Load,
    Confirm,
}

impl State {
    fn gif_action(&self, stamp: GifStamp) -> Action {
        if stamp.thumb.is_some() && self.ready_gifs.contains(&stamp) {
            Action::Send
        } else if stamp.thumb.is_some() && self.requested_gif != Some(stamp) {
            Action::Load
        } else {
            Action::Confirm
        }
    }
    pub(super) fn gif_label(&self, gif: &Gif, rect: [i32; 4]) -> String {
        let stamp = GifStamp::new(self.generation, gif, rect);
        let action = match self.gif_action(stamp) {
            Action::Send => "Отправить GIF",
            Action::Load => "Загрузить миниатюру GIF",
            Action::Confirm => "Нет предпросмотра. Подтвердить отправку GIF",
        };
        if gif.duration > 0 {
            format!("{action}, {} секунд", gif.duration)
        } else {
            action.into()
        }
    }
}

impl App {
    pub(super) unsafe fn picker_choose_gif(&self, gif: &Gif, rect: [i32; 4]) {
        if !self.show_editor() {
            return;
        }
        let Some(chat) = self.model.borrow().current_id() else { return };
        let (stamp, action) = {
            let s = self.stickers.borrow();
            if !s.open || s.tab != Tab::Gif || s.search_chat != Some(chat) {
                return;
            }
            let stamp = GifStamp::new(s.generation, gif, rect);
            (stamp, s.gif_action(stamp))
        };
        match action {
            Action::Load => {
                if let Some(thumb) = &gif.thumb {
                    self.stickers.borrow_mut().requested_gif = Some(stamp);
                    self.retry_sticker_preview(thumb);
                    self.picker_dirty(rect);
                }
                return;
            }
            Action::Confirm => {
                let profile = self.profile();
                let topic = self.current_topic_target();
                let reason = if gif.thumb.is_none() {
                    "У этого GIF нет миниатюры."
                } else {
                    "Миниатюра GIF ещё не загружена."
                };
                if !self.approve(
                    "Отправить GIF без предпросмотра?",
                    &format!("{reason}\nОтправить его в текущий чат?"),
                    "Отправить GIF",
                ) {
                    return;
                }
                if self.locked.get()
                    || !self.show_editor()
                    || self.profile() != profile
                    || self.model.borrow().current_id() != Some(chat)
                    || self.current_topic_target() != topic
                {
                    return;
                }
                // A native dialog can pump new results, tab changes and scroll.
                let s = self.stickers.borrow();
                if !s.open || s.tab != Tab::Gif || s.generation != stamp.generation || s.search_chat != Some(chat) {
                    return;
                }
                let panel = Panel::new(self.geo.get(), s.expanded);
                let current = s
                    .gifs
                    .iter()
                    .position(|g| g.file.id == gif.file.id && g.inline == gif.inline && g.remote == gif.remote);
                let Some(i) = current else { return };
                let (sections, _) = s.sections(panel);
                let Some(section) = sections.first() else { return };
                if panel.item_rect(section.band, i, s.scroll) != rect {
                    return;
                }
            }
            Action::Send => {}
        }
        self.send_gif(gif);
    }
}

#[test]
fn gif_send_requires_the_exact_rendered_thumbnail_or_confirmation() {
    let mut s = State::default();
    let mut gif =
        Gif::parse(&json!({"animation":{"id":12},"thumbnail":{"file":{"id":52}}}), Some((81, "row".into()))).unwrap();
    let rect = [10, 20, 100, 96];
    let stamp = GifStamp::new(1, &gif, rect);
    assert_eq!(s.gif_action(stamp), Action::Load);
    s.requested_gif = Some(stamp);
    assert_eq!(s.gif_action(stamp), Action::Confirm);
    s.ready_gifs.push(stamp);
    assert_eq!(s.gif_action(stamp), Action::Send);
    for different in [
        GifStamp { generation: 2, ..stamp },
        GifStamp { rect: [10, 19, 100, 96], ..stamp },
        GifStamp { file: 13, ..stamp },
        GifStamp { thumb: Some(53), ..stamp },
        GifStamp { query: Some(82), ..stamp },
    ] {
        assert_eq!(s.gif_action(different), Action::Load);
    }
    gif.thumb = None;
    assert_eq!(s.gif_action(GifStamp::new(1, &gif, rect)), Action::Confirm);
}
