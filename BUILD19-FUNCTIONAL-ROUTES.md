# Functional routes restoration (Build 18 base, unpublished)

Source base: e6c46f92fb3ea06344efa750b0bbd9ecf3f14c2d. This is a work-tree checkpoint, not a release.

- F05/V05: Popup separates ordinary action, message action, reaction and separator. Ordinary action IDs 100–109 remain distinct rows; message actions get their own icon/danger. Tests cover 12 ordinary rows and six typed reactions plus selection/delete.
- V02: exact Telegram custom-emoji ID resolves through getCustomEmojiStickers and bounded explicit media preview, TGS/WebM/WIC, including theme repaint. Unavailable previews display loading/unavailable, cannot activate until actual asset rendered. Emoji text fallback only for ordinary Unicode. Profile/chat/topic changes invalidate open popup.
- F07/F22: one effective TDLib topic before split, all text/file requests use exact route; receipt metadata keeps interface scope and actual destination. Restored reply is checked via getMessage and getMessageProperties with fresh token, exact chat/id/scope and quote fingerprint; stale rights/edits/deletion invalidate. No fallback to another topic. Native fixture verifies exact split route and late failure recovery topic.
- F16: same retry rectangle, using real pinned/tab/filter height, for paint, hit and accessibility; current shortcut label.
- F23: server updateChatIsMarkedAsUnread forwarded without @extra; update is authoritative, mark response requests chat refresh.
- F39: sticker/GIF and inline send remote descriptors persist with exact type, TDLib file ID + stable remote file ID when available, inline numeric bot identity/username/query/result ID. Failed and unknown statuses retained in encrypted ledger; explicit restore may reissue exact direct media (with confirmation) or restore inline query for explicit result selection (old query never replayed and bot ID checked).
- F49: hashtag and local search preserve real messageTopicForum / Thread / SavedMessages routes, exact scoped result membership and same-topic jump.
- F56: participant manager supports verified supergroup member scope, search and exact offset pages with previous offsets, direct positive user ID; basic-group bounded search reports its limit.
- F59: stable poll option IDs, remap at submit to fresh current index, removed/duplicate IDs reject.
- F60: only positive server-scheduled TDLib message ID ((id & 7) == 4), fresh scheduling type, properties and exact ID. Date retains 5 s guard; online/video-processing supported with race warning, never maps to sent ordinary ID. TDLib commit ba53e6aefe05047ca11c476bfad519c5d580e7d5 MessageId.h/MessageManager semantics.
- F61: on relevant updates/periodic refresh ask getForumTopics for authoritative server order, retain loaded range until page refresh, keep first visible topic ID and active topic.
- E01: typed safe palette entries from shortcut registration, current shortcut label, cue > команды, dedicated shortcuts/reading filter/tabs actions; excludes auto-send.
- E09: add/open tab via native sidebar search, sorted loaded chats/known topics with existing-tab badge; explicit Telegram search to reach unloaded chats, result checked against profile and route.
- V04: generation and per-request token, pending/partial/failure state, retry exact failed request, timeout/late reply protection, Up/Down/Enter selection.
- D01: compact split reply/upload area, independent cancel reply/remove file, explicit attachments action, accessible hit cells and selection geometry shared.
- V09/V20: reserve marked-unread badge width even count 0; stable unread dialogue count label.
- V14: pending/failed/confirmed/confirmed read distinction, receipt status tooltip + accessible names; only positive confirmed ordinary IDs get ticks, per-topic read.
- V15: header return/forward state visible, menu normal scoped history trail.

Win32 fixture corrections: exact archive/folder chat IDs (not stale indices); full forum membership/protection metadata; explicit check getMessage on completed normal download with test-owned temporary bytes; waits on original attachment SHA guards; same read-boundary fixture drives real page edge path in message-only HWND; dialogs test expects exact format metadata; bounded real event drains (no fake network data or actual user account).

Portable suite at final checkpoint: 263 passed, 3 ignored doctests. Two Windows GNU target cross-checks succeeded; latest after final local changes passed type checking of these modules but found concurrent prefs_ui.rs test array-size mismatches (7/4 versus old 5/3), reported to root for combined resolution. Native Windows fixture execution still pending. No final runtime or live Telegram acceptance claim. No publication, version change, or live communications.
