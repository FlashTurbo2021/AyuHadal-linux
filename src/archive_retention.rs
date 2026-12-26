//! Profile-local opt-in and age limits for the diagnostic journal.
use super::*;

pub(super) const MAX_CHATS: usize = 1024;
const DAY: i64 = 86_400;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Scope {
    // An empty selection never means "all".
    pub(super) selected: Option<BTreeSet<i64>>,
    pub(super) days: u16,
}

impl Scope {
    pub(super) fn load(value: &Value) -> Option<Self> {
        let days = match &value["retention_days"] {
            Value::Null => 0,
            value => u16::try_from(value.as_u64()?).ok().filter(|n| *n <= 365)?,
        };
        let selected = match value["scope"].as_str()? {
            "selected_ordinary" => {
                let rows = value["selected_chats"].as_array()?;
                if rows.len() > MAX_CHATS {
                    return None;
                }
                Some(
                    rows.iter()
                        .filter_map(|v| v.as_i64())
                        .filter(|&id| id != 0 && !crate::secret_data::is_secret(id))
                        .collect(),
                )
            }
            "all_ordinary" if value["selected_chats"].is_null() => None,
            _ => return None,
        };
        Some(Self { selected, days })
    }

    pub(super) fn packet(&self) -> Value {
        let mut v = if let Some(selected) = &self.selected {
            json!({"scope":"selected_ordinary","selected_chats":selected})
        } else {
            json!({"scope":"all_ordinary"})
        };
        if self.days != 0 {
            v["retention_days"] = json!(self.days);
        }
        v
    }

    pub(super) fn includes(&self, chat: i64) -> bool {
        chat != 0
            && !crate::secret_data::is_secret(chat)
            && self.selected.as_ref().is_none_or(|ids| ids.contains(&chat))
    }

    pub(super) fn caption(&self) -> String {
        match &self.selected {
            None => "Все доступные чаты".into(),
            Some(chats) => format!("Выбранные чаты · {}", chats.len()),
        }
    }

    pub(super) fn duration(&self) -> String {
        match self.days {
            0 => "Только лимит объёма".into(),
            1 => "1 день".into(),
            n => format!("{n} дн."),
        }
    }

    pub(super) fn retained(&self, timestamp: i64, now: i64) -> bool {
        self.days == 0
            || timestamp > 0
                && timestamp <= now.saturating_add(DAY)
                && timestamp.saturating_add(i64::from(self.days) * DAY) > now
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_scope_expiry_and_quote_privacy_roundtrip() {
        let now = date_ui::now();
        let data = json!({"scope":"selected_ordinary","selected_chats":[11,22],
            "deleted":true,"edited":true,"retention_days":7,
            "rows":[
                {"chat":11,"id":1,"kind":"delete","observed":now-7*DAY,"previous":"Expired"},
                {"chat":11,"id":2,"kind":"delete","observed":now,"previous":"Visible","reply":{"id":8,"chat":33,"quote":"Disallowed"}},
                {"chat":22,"id":3,"kind":"edit","observed":now,"edit_date":now-9*DAY,"previous":"Also visible","reply":{"id":2,"chat":11,"quote":"Other chat"}},
                {"chat":33,"id":8,"kind":"edit","observed":now,"previous":"Removed"}
            ],
            "candidates":[{"chat":11,"id":5,"order":1,"data":{"captured_at":now,"previous":"Recent"}},
                {"chat":11,"id":6,"order":2,"data":{"captured_at":now-8*DAY,"previous":"Old capture"}},
                {"chat":33,"id":9,"order":3,"data":{"previous":"Out of scope"}}]});
        let mut a = State::load(&data);
        assert!(a.dirty && a.urgent);
        assert_eq!(a.rows.len(), 2);
        assert_eq!(a.observed.len(), 1);
        assert!(a.observed.contains_key(&(11, 5)));
        let v = a.packet();
        assert_eq!(v["rows"][0]["reply"]["quote"], "");
        assert_eq!(v["rows"][1]["reply"]["quote"], "Other chat");
        assert!(!v.to_string().contains("Disallowed"));
        let mut encoded = Vec::new();
        a.snapshot_packet().write_packet(&mut encoded).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&encoded).unwrap(), v);
        let restricted = State::preferences_only(&v);
        assert!(restricted.rows.is_empty() && restricted.observed.is_empty());
        assert_eq!(restricted.scope, a.scope);
        assert!(a.reconcile(Some(11), now));
        assert_eq!(a.rows.len(), 1);
        assert!(a.observed.is_empty());
        assert_eq!(a.packet()["rows"][0]["reply"]["quote"], "");
        assert!(!a.expire(now + 7 * DAY - 1));
        assert!(a.expire(now + 7 * DAY));
        assert!(a.rows.is_empty());
        assert!(!a.expire(now + 8 * DAY));
    }
    #[test]
    fn empty_or_malformed_selection_never_broadens_capture() {
        for chats in [
            Value::Null,
            json!("bad"),
            json!([]),
            json!([0]),
            json!(vec![1; MAX_CHATS + 1]),
        ] {
            let state = State::load(
                &json!({"scope":"selected_ordinary","deleted":true,"selected_chats":chats,
                "rows":[{"chat":10,"kind":"delete","id":9,"previous":"hidden"}]}),
            );
            assert!(state.rows.is_empty());
            assert!(!state.scope.includes(10));
            assert_eq!(state.packet()["scope"], "selected_ordinary");
        }
        let legacy = State::load(&json!({"scope":"all_ordinary","edited":true}));
        assert!(legacy.scope.includes(10) && legacy.edited);
    }
}

impl State {
    // Reconcile on the disk reader before publishing any rows to the GUI.
    // The fence path may keep preferences, never candidates or messages.
    pub(crate) fn preferences_only(value: &Value) -> Self {
        let Some(scope) = Scope::load(value) else {
            // Preserve legacy rows without enabling capture. A malformed explicit
            // selection or lifetime must never reopen the whole archive.
            if value["scope"] == "selected_ordinary"
                || !value["retention_days"].is_null()
                || !value["selected_chats"].is_null()
            {
                return Self {
                    scope: Scope {
                        selected: Some(BTreeSet::new()),
                        days: 0,
                    },
                    ..Self::default()
                };
            }
            return Self::default();
        };
        Self {
            scope,
            deleted: value["deleted"] == true,
            edited: value["edited"] == true,
            ..Self::default()
        }
    }

    pub(super) fn track_expiry(&mut self, time: i64) {
        if self.scope.days > 0 {
            self.next_expiry = self
                .next_expiry
                .min(time.saturating_add(i64::from(self.scope.days) * DAY));
        }
    }

    pub(crate) fn expire(&mut self, now: i64) -> bool {
        if self.scope.days == 0 || self.next_expiry > now {
            return false;
        }
        self.reconcile(None, now)
    }

    pub(super) fn reconcile(&mut self, clear_chat: Option<i64>, now: i64) -> bool {
        let scope = self.scope.clone();
        let excludes = |chat: i64| !scope.includes(chat) || clear_chat == Some(chat);
        let expired = |row: &Record| excludes(row.key.0) || !scope.retained(row.retained_at, now);
        let mut removed = BTreeSet::new();
        // Scrub nested quotes in retained chats as well. Data from a removed
        // source must not survive through a different chat's copy.
        let mut sources = self
            .row_reply
            .keys()
            .chain(self.candidate_reply.keys())
            .filter(|key| excludes(key.0))
            .copied()
            .collect::<BTreeSet<_>>();
        let before = self.rows.len();
        self.rows.retain(|row| {
            if expired(row) {
                removed.insert(row.key);
                false
            } else {
                true
            }
        });
        let rows_changed = self.rows.len() != before;
        if rows_changed {
            self.rebuild_rows();
        }
        let candidates = self
            .observed
            .iter()
            .filter(|(_, (_, row))| expired(row))
            .map(|(key, _)| *key)
            .collect::<Vec<_>>();
        let mut changed = rows_changed || !candidates.is_empty();
        for key in candidates {
            self.forget(key);
            removed.insert(key);
        }
        sources.extend(removed.iter().copied());
        for source in sources {
            changed |= self.scrub_source(source);
        }
        self.edits
            .retain(|key| !excludes(key.0) && !removed.contains(&key));
        self.deferred
            .retain(|(_, v)| !excludes(live::number(&v["chat_id"])));
        if changed {
            // In-flight image jobs also carry a per-row generation check.
            self.capture.take();
            self.capture_backlog.clear();
            self.capture_pending.clear();
            self.dirty = true;
            self.urgent = true;
            self.changed_rows();
        }
        self.next_expiry = i64::MAX;
        if scope.days > 0 {
            if let Some(earliest) = self
                .rows
                .iter()
                .map(|r| r.retained_at)
                .chain(self.observed.values().map(|(_, r)| r.retained_at))
                .min()
            {
                self.track_expiry(earliest);
            }
        }
        changed
    }
}

impl App {
    pub(crate) fn archive_retention_tick(&self) {
        let Ok(mut r) = self.resume.try_borrow_mut() else {
            return;
        };
        if !r.loaded || r.dev_archive.scope.days == 0 {
            return;
        }
        if r.dev_archive.expire(date_ui::now()) {
            r.aux_critical = true;
            drop(r);
            self.files.borrow_mut().pictures.clear_archive();
            unsafe {
                self.redraw();
            }
        }
    }
}
