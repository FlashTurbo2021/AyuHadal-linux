//! A TDLib chat has independent positions in the main list, archive and folders.
use crate::{live::number, model::Chat};
use serde_json::{json, Value};

const MAIN: i32 = 0;
const ARCHIVE: i32 = -1;

pub fn list(id: i32) -> Value {
    match id {
        ARCHIVE => json!({"@type":"chatListArchive"}),
        1.. => json!({"@type":"chatListFolder","chat_folder_id":id}),
        _ => json!({"@type":"chatListMain"}),
    }
}

fn folder_id(v: &Value) -> Option<i32> {
    i32::try_from(number(v)).ok().filter(|id| *id > 0)
}

fn list_id(v: &Value) -> Option<i32> {
    match v["@type"].as_str()? {
        "chatListMain" => Some(MAIN),
        "chatListArchive" => Some(ARCHIVE),
        "chatListFolder" => folder_id(&v["chat_folder_id"]),
        _ => None,
    }
}

#[derive(Default)]
pub struct Folders {
    pub active: i32,
    pub editing: bool,
    pub invites: Option<crate::folder_edit::InviteFlow>,
    pub shared_checks: std::collections::HashMap<i32,std::time::Instant>,
    custom: Vec<(i32, String)>,
    main_at: usize,
    pub restore: Option<(i32, usize)>,
    pub restore_first: Option<usize>,
    pub offsets: std::collections::HashMap<i32,usize>,
}

impl Folders {
    pub fn order_request(&self, delta: isize) -> Option<Value> {
        let mut rows=self.choices(); rows.retain(|(id,_)|*id>=0);
        let old=rows.iter().position(|(id,_)|*id==self.active)?;
        let next=old.checked_add_signed(delta)?; if next>=rows.len(){return None}
        rows.swap(old,next); let main=rows.iter().position(|(id,_)|*id==0)?;
        Some(json!({"@type":"reorderChatFolders","chat_folder_ids":rows.iter().filter_map(|(id,_)|(*id>0).then_some(*id)).collect::<Vec<_>>(),"main_chat_list_position":main}))
    }
    pub fn choices(&self) -> Vec<(i32, String)> {
        let mut rows = self.custom.clone();
        rows.insert(self.main_at, (MAIN, "Все чаты".into()));
        rows.push((ARCHIVE, "Архив".into()));
        rows
    }

    pub fn title(&self) -> &str {
        match self.active {
            ARCHIVE => "Архив",
            id => self
                .custom
                .iter()
                .find(|f| f.0 == id)
                .map_or("Все чаты", |f| f.1.as_str()),
        }
    }

    pub fn update(&mut self, v: &Value) {
        let Some(items) = v["chat_folders"].as_array() else {
            return;
        };
        self.custom.clear();
        for item in items {
            let Some(id) = folder_id(&item["id"]) else {
                continue;
            };
            let title = item["name"]["text"]["text"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Папка");
            self.custom.push((id, title.to_owned()));
        }
        self.main_at =
            (number(&v["main_chat_list_position"]).max(0) as usize).min(self.custom.len());
        self.shared_checks.retain(|id,_|self.custom.iter().any(|(folder,_)|folder==id));
        if self.active > 0 && !self.custom.iter().any(|f| f.0 == self.active) {
            self.active = MAIN;
        }
    }
}

// Main order is already held in Dialog. Only allocate additional space for
// chats that actually belong to an archive or custom folder.
#[derive(Default)]
pub struct Positions {
    other: Vec<(i32, i64)>,
    // TDLib can display a chat in a list that it doesn't belong to (and
    // vice versa). Use membership for editing and positions for sorting.
    membership: Option<Vec<i32>>,
}

impl Positions {
    fn order(&self, id: i32) -> i64 {
        self.other.iter().find(|p| p.0 == id).map_or(0, |p| p.1)
    }

    pub fn set_membership(&mut self, lists: &Value) {
        self.membership = lists
            .as_array()
            .map(|items| items.iter().filter_map(list_id).collect());
    }

    pub fn update_list(&mut self, list: &Value, added: bool) {
        let Some(id) = list_id(list) else { return };
        let lists = self.membership.get_or_insert_with(Vec::new);
        if added {
            if !lists.contains(&id) {
                lists.push(id);
            }
        } else {
            lists.retain(|v| *v != id);
        }
    }

    pub fn replace(&mut self, v: &Value) {
        self.other.clear();
        if let Some(items) = v.as_array() {
            for position in items {
                self.change(position);
            }
        }
    }

    pub fn change(&mut self, p: &Value) {
        let Some(id) = list_id(&p["list"]).filter(|id| *id != MAIN) else {
            return;
        };
        let order = number(&p["order"]);
        if order <= 0 {
            self.other.retain(|p| p.0 != id);
        } else if let Some(old) = self.other.iter_mut().find(|p| p.0 == id) {
            old.1 = order;
        } else {
            self.other.push((id, order));
        }
    }
}

impl Chat {
    pub fn belongs(&self, id: i32) -> bool {
        if let Some(lists) = &self.positions.membership {
            return lists.contains(&id);
        }
        if id == MAIN {
            self.real.as_ref().is_some_and(|d| d.order > 0)
        } else {
            self.positions.order(id) > 0
        }
    }

    pub fn archived(&self) -> bool {
        self.belongs(ARCHIVE)
    }

    pub fn list_order(&self, id: i32) -> i64 {
        if id == MAIN {
            if self.archived() {
                return 0;
            }
            self.real.as_ref().map_or(0, |d| d.order)
        } else {
            self.positions.order(id)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Model;

    fn position(id: i32, order: i64) -> Value {
        json!({"@type":"chatPosition","list":list(id),"order":order.to_string()})
    }

    #[test]
    fn membership_does_not_invent_or_clear_positions() {
        let mut m = Model::login("Тест", false, 0);
        m.handle(
            &json!({"@type":"chat","id":9,"type":{"@type":"chatTypePrivate","user_id":9},
            "positions":[position(2,5)],"chat_lists":[list(3)]}),
        );
        assert!(m.chats[0].belongs(3));
        assert!(!m.chats[0].belongs(2));
        m.handle(&json!({"@type":"updateChatAddedToList","chat_id":9,"chat_list":list(2)}));
        m.handle(&json!({"@type":"updateChatRemovedFromList","chat_id":9,"chat_list":list(3)}));
        assert!(!m.chats[0].belongs(3));
        assert!(m.chats[0].belongs(2));
        assert_eq!(m.chats[0].list_order(2), 5);
        assert_eq!(m.chats[0].list_order(3), 0);
    }

    #[test]
    fn folder_names_order_and_removed_selection() {
        let mut m = Model::login("Тест", false, 0);
        m.handle(&json!({"@type":"updateChatFolders","main_chat_list_position":1,
            "chat_folders":[{"id":2,"name":{"text":{"text":"Работа"}}},{"id":3,"name":{"text":{"text":"Игры"}}}]}));
        assert_eq!(
            m.folders.choices(),
            vec![
                (2, "Работа".to_owned()),
                (0, "Все чаты".into()),
                (3, "Игры".into()),
                (-1, "Архив".into())
            ]
        );
        m.folders.active = 3;
        m.first = 8;
        assert_eq!(m.folders.title(), "Игры");
        m.handle(&json!({"@type":"updateChatFolders","chat_folders":[]}));
        assert_eq!((m.folders.active, m.first), (0, 0));
    }

    #[test]
    fn independent_positions_preserve_archive_and_folder_order() {
        let mut m = Model::login("Тест", false, 0);
        m.ready = true;
        for (chat, positions) in [
            (10, vec![position(0, 200), position(2, i64::MAX - 1)]),
            (11, vec![position(-1, 500), position(2, i64::MAX)]),
            (12, vec![position(0, 200)]),
        ] {
            m.handle(&json!({"@type":"chat","id":chat,"type":{"@type":"chatTypePrivate","user_id":chat},"positions":positions}));
        }
        m.active = 1;
        m.sort_live();
        assert_eq!(m.order, [2, 0]);
        m.folders.active = 2;
        m.sort_live();
        assert_eq!(m.order, [1, 0]);
        m.handle(&json!({"@type":"updateChatPosition","chat_id":11,"position":position(2,0)}));
        m.sort_live();
        assert_eq!(m.order, [0]);
        m.folders.active = -1;
        m.sort_live();
        assert_eq!(m.order, [1]);
        m.handle(
            &json!({"@type":"updateChatDraftMessage","chat_id":10,"positions":[position(-1,800)]}),
        );
        m.sort_live();
        assert_eq!(m.order, [0, 1]);
        m.handle(
            &json!({"@type":"updateChatLastMessage","chat_id":11,"positions":[position(0,1)]}),
        );
        m.sort_live();
        assert_eq!(m.order, [0]);
        m.folders.active = 0;
        m.sort_live();
        assert_eq!(m.order, [2, 1]);
        m.folders.active = 2;
        m.sort_live();
        assert!(m.order.is_empty());
    }
}
