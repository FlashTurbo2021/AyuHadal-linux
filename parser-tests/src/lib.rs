#![allow(dead_code)]
#[path="../../src/sensitive.rs"]
mod config;
mod paste {
    #[derive(Debug, PartialEq, Eq)]
    pub struct Temporary;
}
#[path="../../src/media.rs"]
mod media;
#[path="../../src/articles/data.rs"]
mod article_data;
#[path="../../src/article_media_data.rs"]
mod article_media_data;
#[cfg(test)]
#[path="../../src/rich_message.rs"]
mod rich_message;
mod live {
    pub fn number(v: &serde_json::Value) -> i64 {
        v.as_i64().or_else(|| v.as_str()?.parse().ok()).unwrap_or_default()
    }
}
#[path="../../src/bot_cache.rs"]
mod bot_cache;
#[path="../../src/social.rs"]
mod social;
#[path="../../src/date_data.rs"]
mod date_data;
#[path="../../src/rich_semantics.rs"]
mod rich_semantics;

#[path="../../src/sticker_data.rs"]
mod stickers;

#[path="../../src/composer_geometry.rs"]
mod composer_geometry;
#[path="../../src/picker_layout.rs"]
mod picker_layout;
#[path="../../src/emoji_art_data.rs"]
mod emoji_art_data;
#[path="../../src/spoiler_data.rs"]
mod spoiler_data;

#[path="../../src/draft_data.rs"]
mod draft_data;
#[path="../../src/resume_data.rs"] mod resume_data;
#[path="../../src/group_data.rs"]
mod group_data;
#[path="../../src/service_messages.rs"]
mod service_messages;

#[path="../../src/history_logic.rs"]
mod history_logic;
#[path="../../src/text_data.rs"]
mod text_data;

#[path="../../src/media_input.rs"]
mod media_input;

#[path="../../src/tgs_data.rs"]
mod tgs_data;

#[path="../../src/fix_data.rs"]
mod fix_data;

#[path="../../src/timer_ids.rs"]
mod timer_ids;

#[path="../../src/account_data.rs"]
mod account_data;

#[path="../../src/archive_data.rs"]
mod archive_data;
#[path="../../src/notice_data.rs"]
mod notice_data;
#[path="../../src/preview_privacy.rs"]
mod preview_privacy;
#[path="../../src/reading_extras_data.rs"]
mod reading_extras_data;
#[path="../../src/chat_tabs_data.rs"]
mod chat_tabs_data;
#[path="../../src/tray_policy.rs"]
mod tray_policy;
#[path="../../src/nav_data.rs"]
mod nav_data;

#[path="../../src/calls_data.rs"]
mod calls_data;
#[path="../../src/conference_crypto.rs"] mod conference_crypto;

#[path="../../src/checklist_data.rs"]
mod checklist_data;

#[path="../../src/poll_voters_data.rs"]
mod poll_voters_data;
#[path="../../src/folder_share_data.rs"]
mod folder_share_data;

#[path="../../src/secret_data.rs"] mod secret_data;

#[path="../../src/profile_data.rs"]
mod profile_data;

#[path="../../src/story_data.rs"]
mod story_data;
#[path="../../src/reader_media_data.rs"]
mod reader_media_data;


#[path="../../src/autoload_data.rs"] mod autoload_data;
#[path="../../src/live_location_data.rs"] mod live_location_data;

#[path="../../src/update_data.rs"] mod update_data;

#[path="../../src/reaction_sync.rs"] mod reaction_sync;

#[path="../../src/file_tools_data.rs"]
mod file_tools_data;

#[path="../../src/mcp_scope.rs"]
mod mcp_scope;
#[path="../../src/code_extras_data.rs"]
mod code_extras_data;

#[path="../../src/transfer_data.rs"]
mod transfer_data;

#[path="../../src/local_extras_data.rs"]
mod local_extras_data;

#[path="../../src/hotkey_data.rs"] mod hotkey_data;
#[path="../../src/prefs_bundle.rs"] mod prefs_bundle;

#[path="../../src/wake_data.rs"]
mod wake_data;

#[path = "../../src/work_events.rs"]
mod work_events;

#[path="../../src/visual_data.rs"]mod visual_data;
