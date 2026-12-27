use super::*;
pub(super) type Rect = [i32; 4];

pub(super) struct Layout {
    pub panel: Rect,
    pub track: Rect,
    pub cancel: Rect,
    pub send: Rect,
    pub close: Rect,
    pub retry: Rect,
    lock: Rect,
    middle: Rect,
}

impl Layout {
    pub(super) fn new(g: Geo, held: bool) -> Self {
        let (left, right) = g.axis();
        let w = (right - left - 16).clamp(0, 568);
        let x = left + (right - left - w) / 2;
        let right = x + w;
        let y = g.h - BOTTOM - g.extra - 48 + 4;
        let row = g.h - BOTTOM + 4;
        let cancel_w = if held {
            108
        } else if w >= 424 {
            110
        } else {
            44
        };
        let cancel = [x + 6, row, cancel_w, 44];
        let send = [right - 150, row, 144, 44];
        let close = [right - 50, y, 44, 44];
        let retry = [close[0] - 134, y, 128, 44];
        let lock = [right - 144, y, 138, 44];
        let middle_x = cancel[0] + cancel[2] + 6;
        let room = send[0] - middle_x - 6;
        let mid_w = room.clamp(0, 160);
        let track_x = x + 108;
        let track_end = if held { lock[0] - 10 } else { right - 74 };
        Self {
            panel: [x, y, w, g.h - y - 4],
            track: [track_x, y, (track_end - track_x).max(0), 44],
            cancel,
            send,
            close,
            retry,
            lock,
            middle: [middle_x + (room - mid_w) / 2, row, mid_w, 44],
        }
    }

    /// Keep a dedicated, inert send slot until a complete recording exists.
    /// No stop, pause, lock or retry click can become a send as state changes.
    pub(super) fn buttons(&self, s: &State) -> [Option<RecordButton>; 4] {
        use RecordAction::*;
        let button = |action, label, rect| Some(RecordButton { action, label, rect });
        let close = button(Close, "Закрыть запись", self.close);
        if self.panel[2] < 328 {
            return [close, None, None, None];
        }
        let cancel = button(Cancel, "Отменить запись", self.cancel);
        match s.stage {
            Stage::Waiting | Stage::Finishing => [close, None, None, None],
            Stage::Error => [button(Retry, "Повторить запись", self.retry), close, None, None],
            Stage::Recording if s.holding() => {
                [cancel, button(Lock, "Закрепить запись", self.lock), None, None]
            }
            Stage::Recording | Stage::Paused => {
                let [x, y, w, h] = self.middle;
                let (pause, stop) = if s.can_pause || s.stage == Stage::Paused {
                    let pause = if s.stage == Stage::Paused {
                        button(Resume, "Продолжить запись", [x, y, 44, h])
                    } else {
                        button(Pause, "Приостановить запись", [x, y, 44, h])
                    };
                    (pause, [x + 50, y, w - 50, h])
                } else {
                    (None, self.middle)
                };
                [cancel, pause, button(Stop, "Завершить запись для просмотра", stop), None]
            }
            Stage::Ready => {
                let play = if s.playing {
                    "Приостановить воспроизведение"
                } else if s.kind == Kind::Voice {
                    "Прослушать запись"
                } else {
                    "Посмотреть запись"
                };
                let seek = (s.status.is_empty() && s.duration.is_finite() && s.duration > 0.0).then_some(RecordButton {
                    action: Seek,
                    label: "Перемотать запись",
                    rect: self.track,
                });
                [
                    button(Cancel, "Удалить запись", self.cancel),
                    button(Preview, play, self.middle),
                    seek,
                    button(Send, "Отправить запись", self.send),
                ]
            }
        }
    }
}
