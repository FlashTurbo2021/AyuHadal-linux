//! One optional start interval for each day, ordered Monday through Sunday.
//! An interval beginning Friday evening continues on Saturday morning even
//! when Saturday is disabled. Local wall clock, never a fixed UTC offset.
use serde_json::{json, Value};

const DAY: u16 = 1440;
const WEEK: u16 = 7 * DAY;
pub const DAYS: [&str; 7] = ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"];

pub fn clock(minute: u16) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}
pub fn parse_clock(value: &str) -> Option<u16> {
    let (h, m) = value.trim().split_once(':')?;
    if h.is_empty()
        || h.len() > 2
        || m.len() != 2
        || !h.bytes().chain(m.bytes()).all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let h = h.parse::<u16>().ok()?;
    let m = m.parse::<u16>().ok()?;
    (h < 24 && m < 60).then_some(h * 60 + m)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Period {
    pub start: u16,
    pub end: u16,
}
impl Period {
    pub fn new(start: u16, end: u16) -> Option<Self> {
        (start < DAY && end < DAY && start != end).then_some(Self { start, end })
    }
    fn read(value: &Value) -> Option<Self> {
        Self::new(
            u16::try_from(value["start"].as_u64()?).ok()?,
            u16::try_from(value["end"].as_u64()?).ok()?,
        )
    }
    fn value(self) -> Value {
        json!({"start":self.start,"end":self.end})
    }
    fn overnight(self) -> bool {
        self.start > self.end
    }
    fn label(self) -> String {
        format!("{}–{}", clock(self.start), clock(self.end))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuietHours {
    days: [Option<Period>; 7],
}
impl QuietHours {
    pub fn weekly(days: [Option<Period>; 7]) -> Option<Self> {
        (days.iter().any(Option::is_some)
            && days
                .iter()
                .flatten()
                .all(|p| Period::new(p.start, p.end).is_some()))
        .then_some(Self { days })
    }
    pub fn days(self) -> [Option<Period>; 7] {
        self.days
    }
    pub fn new(start: u16, end: u16) -> Option<Self> {
        Some(Self {
            days: [Some(Period::new(start, end)?); 7],
        })
    }
    #[cfg(test)]
    pub fn parse(s: &str) -> Option<Self> {
        let (a, b) = s.split_once(['-', '–', '—'])?;
        Self::new(parse_clock(a)?, parse_clock(b)?)
    }
    pub(super) fn read(value: &Value) -> Option<Self> {
        if let Some(raw) = value.get("days") {
            let raw = raw.as_array().filter(|a| a.len() == 7)?;
            let mut days = [None; 7];
            for (day, value) in days.iter_mut().zip(raw) {
                if !value.is_null() {
                    *day = Some(Period::read(value)?);
                }
            }
            Self::weekly(days)
        } else {
            let period = Period::read(value)?;
            Self::new(period.start, period.end)
        }
    }
    pub(super) fn value(self) -> Value {
        // Preserve the original wire format for daily schedules. Earlier
        // readers fail closed on per-day data with no global start/end.
        if self.days.iter().all(|v| *v == self.days[0]) {
            if let Some(day) = self.days[0] {
                return day.value();
            }
        }
        json!({"days":self.days.map(|p|p.map(Period::value))})
    }
    pub fn active(self, week_minute: u16) -> bool {
        if week_minute >= WEEK {
            return true;
        }
        let day = (week_minute / DAY) as usize;
        let minute = week_minute % DAY;
        self.days[day].is_some_and(|p| p.start <= minute && (p.overnight() || minute < p.end))
            || self.days[(day + 6) % 7].is_some_and(|p| p.overnight() && minute < p.end)
    }
    pub fn display(self) -> String {
        let mut groups = Vec::new();
        let mut day = 0;
        while day < 7 {
            let from = day;
            let period = self.days[from];
            day += 1;
            while day < 7 && period == self.days[day] {
                day += 1
            }
            let Some(p) = period else { continue };
            if day - from == 7 {
                return p.label();
            }
            let names = if day - from == 1 {
                DAYS[from].into()
            } else {
                format!("{}–{}", DAYS[from], DAYS[day - 1])
            };
            groups.push(format!("{names} {}", p.label()));
        }
        groups.join(" · ")
    }

    /// Nearest active or future interval. Merge overlaps/adjacent intervals
    /// so the end of the preview is when banners can actually resume.
    fn nearest(self, week_minute: u16) -> Option<(i32, i32)> {
        if week_minute >= WEEK {
            return None;
        }
        let today = i32::from(week_minute / DAY);
        let now = i32::from(week_minute);
        let mut next: Option<(i32, i32)> = None;
        for offset in -1..=14 {
            let day = today + offset;
            let Some(p) = self.days[day.rem_euclid(7) as usize] else {
                continue;
            };
            let start = day * i32::from(DAY) + i32::from(p.start);
            let end = (day + i32::from(p.overnight())) * i32::from(DAY) + i32::from(p.end);
            if end <= now {
                continue;
            }
            if let Some((_, last)) = next.as_mut() {
                if start > *last {
                    break;
                }
                *last = (*last).max(end);
            } else {
                next = Some((start, end));
            }
        }
        next
    }
    pub fn preview(self, week_minute: u16) -> String {
        let Some((start, end)) = self.nearest(week_minute) else {
            return "Проверь системное время Windows".into();
        };
        let label = |n: i32| {
            let n = n.rem_euclid(i32::from(WEEK)) as u16;
            format!("{} {}", DAYS[(n / DAY) as usize], clock(n % DAY))
        };
        if start <= i32::from(week_minute) {
            format!("Сейчас тихо до {}", label(end))
        } else {
            format!("Ближайший период · {} – {}", label(start), label(end))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notice_data::{week_minute, Prefs};
    #[test]
    fn weekday_and_weekend_intervals_extend_into_the_next_day() {
        let work = Period::new(22 * 60, 7 * 60);
        let weekend = Period::new(23 * 60, 9 * 60);
        let q = QuietHours::weekly([work, work, work, work, work, weekend, weekend]).unwrap();
        assert_eq!(q.display(), "Пн–Пт 22:00–07:00 · Сб–Вс 23:00–09:00");
        assert!(!q.active(week_minute(5, 21, 59)));
        assert!(q.active(week_minute(5, 22, 0)));
        assert!(q.active(week_minute(6, 6, 59)));
        assert!(!q.active(week_minute(6, 7, 0)));
        assert!(!q.active(week_minute(6, 22, 0)));
        assert!(q.active(week_minute(0, 8, 59)));
        assert!(q.active(week_minute(1, 8, 59)));
        assert!(!q.active(week_minute(1, 9, 0)));
        assert_eq!(
            q.preview(week_minute(0, 16, 30)),
            "Ближайший период · Вс 23:00 – Пн 09:00"
        );
        assert_eq!(q.preview(week_minute(1, 7, 30)), "Сейчас тихо до Пн 09:00");
        let p = Prefs {
            quiet: Some(q),
            signal: true,
            ..Default::default()
        };
        assert_eq!(Prefs::parse(&p.value()), p);
        assert!(p.signal_for(99, false, week_minute(6, 8, 0), false));
        assert!(!p.signal_for(99, false, week_minute(0, 8, 0), false));
    }
    #[test]
    fn disabled_days_overlaps_and_legacy_settings_are_preserved() {
        let q = QuietHours::weekly([
            Period::new(1200, 480),
            Period::new(300, 600),
            None,
            None,
            None,
            None,
            None,
        ])
        .unwrap();
        assert!(q.active(week_minute(2, 3, 0)));
        assert!(!q.active(week_minute(3, 3, 0)));
        assert_eq!(q.preview(week_minute(1, 21, 0)), "Сейчас тихо до Вт 10:00");
        assert_eq!(
            q.preview(week_minute(2, 10, 0)),
            "Ближайший период · Пн 20:00 – Вт 10:00"
        );
        let legacy = json!({"start":1320,"end":420});
        assert_eq!(QuietHours::read(&legacy).unwrap().value(), legacy);
        for bad in [
            json!({"days":[null]}),
            json!({"days":[null,null,null,null,null,null,{"start":720,"end":720}]}),
            json!({"days":true,"start":5,"end":12}),
        ] {
            assert!(!Prefs::parse(&json!({"quiet":bad,"enabled":true})).enabled);
        }
    }
}
