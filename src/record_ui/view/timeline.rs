use super::*;
use windows_sys::Win32::Graphics::Gdi::DT_RIGHT;

fn seconds(time: f64) -> f64 {
    if time.is_finite() {
        time.max(0.)
    } else {
        0.
    }
}

fn stamp(time: f64) -> String {
    let value = seconds(time).min(5999.) as u32;
    format!("{}:{:02}", value / 60, value % 60)
}

fn units(at: f64, total: f64, width: i32) -> i32 {
    let total = seconds(total);
    if total == 0. {
        return 0;
    }
    ((seconds(at) / total).min(1.) * f64::from(width.max(0))).round() as i32
}

/// Max-pool each column so a short sound survives downsampling. During
/// capture leave room on the left until the rolling history has filled.
fn peak(samples: &[u8], column: usize, count: usize, live: bool) -> Option<u8> {
    if samples.is_empty() || column >= count {
        return None;
    }
    if live && samples.len() < count {
        return column.checked_sub(count - samples.len()).map(|i| samples[i].min(31));
    }
    let first = column * samples.len() / count;
    let last = ((column + 1) * samples.len() / count).max(first + 1);
    samples[first..last].iter().copied().max().map(|v| v.min(31))
}

pub(super) unsafe fn paint(s: &State, p: &Pen, t: &Theme, l: &Layout) {
    let [x, y, w, _] = l.panel;
    let [left, _, room, h] = l.track;
    if room < 1 {
        return;
    }
    let ready = s.stage == Stage::Ready;
    if ready && !s.status.is_empty(){
        p.text(x+16,y,w-32,h,s.status,SUB,t.danger,DT_CENTER);
        return;
    }
    let (at, end) = if ready { (s.position, s.duration) } else { (s.elapsed, s.limit) };
    let cy = y + h / 2;
    let ink = if s.cancel_drag && s.holding() { t.danger } else { t.accent };
    let radius = if s.kind == Kind::Video { 8 } else { 15 };
    p.pill(x + 12, cy - 15, 30, 30, radius, t.picked, t.base);
    p.text(x + 12, y, 30, h, s.kind_icon(), TINY_ICON, t.accent, DT_CENTER);
    p.text(x + 46, y, left - x - 50, h, &stamp(at), BOLD, t.ink, DT_CENTER);
    if !s.holding() {
        p.text(x + w - 70, y, 54, h, &stamp(end), SUB, t.secondary, DT_RIGHT);
    }
    let done = units(at, end, room);
    if s.kind == Kind::Voice && (!s.peaks.is_empty() || !ready) {
        let count = (room / 4).clamp(1, 100) as usize;
        for i in 0..count {
            let a = i as i32 * room / count as i32;
            let b = (i + 1) as i32 * room / count as i32;
            let sample = peak(s.peaks, i, count, !ready);
            let height = 2 + 2 * (i32::from(sample.unwrap_or(0)) * 12 / 31);
            let color = if sample.is_none() {
                t.line
            } else if ready && (a + b) / 2 >= done {
                t.soft
            } else if s.stage == Stage::Paused {
                t.secondary
            } else {
                ink
            };
            let width = (b - a - 1).clamp(2, 3);
            p.fill(left + (a + b - width) / 2, cy - height / 2, width, height, color);
        }
    } else {
        p.pill(left, cy - 2, room, 4, 2, t.line, t.base);
        if done > 0 {
            p.pill(left, cy - 2, done, 4, 2, ink, t.line);
        }
    }
    if ready && seconds(end) > 0. {
        let thumb = left + done.clamp(5, room.max(10) - 5);
        p.pill(thumb - 5, cy - 5, 10, 10, 5, ink, t.base);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waveform_preserves_peaks_and_does_not_invent_live_samples() {
        let mut samples = [0u8; 100];
        samples[2] = 10;
        samples[50] = 247;
        samples[99] = 25;
        assert_eq!(peak(&samples, 0, 25, false), Some(10));
        assert_eq!(peak(&samples, 12, 25, false), Some(31));
        assert_eq!(peak(&samples, 24, 25, false), Some(25));
        assert_eq!(peak(&[], 0, 12, true), None);
        assert_eq!(peak(&[16, 28], 9, 12, true), None);
        assert_eq!(peak(&[16, 28], 10, 12, true), Some(16));
        assert_eq!(peak(&[16, 28], 11, 12, true), Some(28));
    }

    #[test]
    fn clocks_and_progress_stay_inside_the_track() {
        assert_eq!(stamp(59.99), "0:59");
        assert_eq!(stamp(61.), "1:01");
        assert_eq!(stamp(f64::NAN), "0:00");
        assert_eq!(units(1., 0., 180), 0);
        assert_eq!(units(3., 6., 180), 90);
        assert_eq!(units(7., 6., 180), 180);
        assert_eq!(units(-1., 6., 180), 0);
    }
}
