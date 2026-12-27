//! Win32 timer IDs. IDs must be unique on any one HWND; keeping them globally
//! distinct also makes it impossible to accidentally shadow a dispatch branch.
pub const HEARTBEAT:usize=1;
pub const WALL:usize=2;
pub const MENU:usize=71;
pub const SPOILER:usize=74;
pub const DRAFT:usize=76;
pub const CONTACT:usize=95;
pub const CHECKPOINT:usize=902;
pub const TRANSFER_PROGRESS:usize=903;
pub const NOTICE:usize=906;
pub const PICKER_SEARCH:usize=907;
pub const AUDIO:usize=908;
pub const RECORD:usize=909;
pub const RECORD_DEVICES:usize=940;
pub const RETRY:usize=910;
pub const MINI_APP:usize=911;
pub const MINI_APP_WINDOW:usize=912;
pub const GALLERY:usize=913;
pub const INLINE_GRID_WINDOW:usize=914;
pub const CALLS:usize=915;
pub const CODEC_PROGRESS:usize=916;
pub const CODEC_PREVIEW:usize=917;
pub const SPEECH:usize=918;
pub const LIVE_LOCATION:usize=919;
pub const AUTOLOAD_NETWORK:usize=920;
pub const VIEWERS:usize=921;
pub const PINNED:usize=922;
pub const SECRET_CHAT:usize=923;
pub const ARCHIVE_DIALOG:usize=924;
pub const UPDATE:usize=925;
pub const TRAY:usize=926;
pub const LOCAL_STATS:usize=927;
pub const LOCAL_RECENT:usize=928;
pub const READING_EXTRAS:usize=929;
pub const HISTORY_LAYOUT:usize=931;
pub const ATTACH_PREP:usize=932;
pub const TRANSLATION:usize=933;
pub const CALL_HISTORY:usize=934;
pub const CHAT_STATS:usize=935;
pub const BACKGROUND_NOTICE:usize=936;
pub const SESSION_RESTORE:usize=937;
pub const SAVE_ACK:usize=938;
pub const AUX_FLUSH:usize=939;
pub const READER_MEDIA_WINDOW:usize=981;
pub const CHECKLIST_WINDOW:usize=982;
pub const POLL_VOTERS_WINDOW:usize=983;
pub const ARTICLE:usize=974;
pub const TGS:usize=975;
pub const QUICK_SAVE:usize=984;
pub const RECOVER_FILES:usize=976;
pub const SCHEDULED:usize=977;
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn ids_unique(){let ids=[HEARTBEAT,WALL,MENU,SPOILER,DRAFT,CONTACT,CHECKPOINT,TRANSFER_PROGRESS,NOTICE,PICKER_SEARCH,AUDIO,RECORD,RECORD_DEVICES,RETRY,MINI_APP,MINI_APP_WINDOW,GALLERY,INLINE_GRID_WINDOW,CALLS,CODEC_PROGRESS,CODEC_PREVIEW,SPEECH,LIVE_LOCATION,AUTOLOAD_NETWORK,VIEWERS,PINNED,SECRET_CHAT,ARCHIVE_DIALOG,UPDATE,TRAY,LOCAL_STATS,LOCAL_RECENT,HISTORY_LAYOUT,ATTACH_PREP,TRANSLATION,CALL_HISTORY,CHAT_STATS,BACKGROUND_NOTICE,SESSION_RESTORE,SAVE_ACK,AUX_FLUSH,READER_MEDIA_WINDOW,CHECKLIST_WINDOW,POLL_VOTERS_WINDOW,ARTICLE,TGS,RECOVER_FILES,SCHEDULED,QUICK_SAVE];assert_eq!(ids.len(),ids.into_iter().collect::<std::collections::BTreeSet<_>>().len());}
}
