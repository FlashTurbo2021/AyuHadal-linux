# Hadal Build19: finalization of the remaining audit

Private development candidate. No production signature, GitHub push, release, or installation into the user's existing profile.

## Code changes after the first validated private Build19 candidate

- Navigation/UX: independent reply and attachment context, exact topic search/results and metadata, nonintrusive transfer activity in the header, native accessibility names/actions, QR layout in small windows, bounded restored tab validation, compact/normal density, optional centered reading column, profile popover, scoped remappable quick reply and shortcut help, adaptive native menus and measured confirmations with explicit danger intent, appearance preview samples, explicit optional notification signal.
- Data and security: exact pending MCP account/chat/topic revocation, immutable event relevance before journal clone/write; no snapshots for unrelated messages. Typed strict portable preferences v4 adds density and a separate ordinary-chat reading axis; imports v1–v3 without resetting absent fields or repurposing the existing channel-width setting. Per-view attempt token for secret media ACK/error; gallery/recorder exact context checks before and after native open/close; exact work grant/draft/message revision when passing a user-selected snippet or message link. Mini App navigation restricted to native bridge approval/exact origin; frame navigation and external URI scheme controls; no other WebView use. Scheduled IDs and mutations validated; pagination uses typed identities, exact generation and raw server offsets.
- Resources: single-flight cancellable large-file digest, bounded selective path cache, visible-priority WIC queue and stale result rejection; off-UI thread predecessor retention on spawn failure, session-local cleanup ACKs, explicit end-session checkpoint and retirement, scoped TDLib storage target/cleanup; only safely verified old empty orphan temp directories removed, nonempty files retained as potential unique user content.
- Release infrastructure: streamed stored ZIP extraction and verification with bounded memory and per-member SHA/CRC, journal/receipt recovery, exact native source commit metadata and packaged notices, optional smaller compressed portable distribution. Legacy unsigned ownership fallback is exclusively for already released Build 1–18 with exact official digest, never for Build19+.
- Performance: immutable emoji search and chat index, cached isolated stream-scene layout, scoped short-lived plain text Instant View cache, optional aggregate GDI/input profiling and manually exported opt-in startup timeline. No unsafely asynchronous migration of authoritative profile restore; startup timings establish where the actual cost is.

## Independent live acceptance not replaced by synthetic tests

- Clean Windows x64 without VC++ and clean N/KN without Media Feature Pack: approve/refuse, recover, launch.
- Production signing and update on exact public signed bytes only after owner's release authorization. Test disconnected and proxy-only environments, actual historic migration, interrupted install/update at each durable marker and long authentication.
- Test Telegram account(s) only with explicit authorization: long split/partial failure in forum, exact topic/thread/saved search, protected or disappearing media open and rejection between two test accounts, server revoke simultaneous with chooser/copy/render, actual video and voice playback/recording and replacement, call with absent/busy camera, retry original invite and group >100 members, scheduled cancellation race, real Mini App HTTPS and denied external schemes, second MCP account revocation and route delivery, owner-selected agent text exchange and work-message links.
- Check animated sticker and reaction recovery with real delays, 100 visual frames without flicker, contrast/HC live and relevant DPI, long post with actual emoji/IME/paste, switch/resize/image decode stress, real startup profile and exact Build18/19 comparisons under matched OBS/game load.
- U16 plugins intentionally deferred. Existing UI/runtime should not auto-publish nor create additional live Telegram sessions.

See the raw benchmark/test results for exact prior candidate. Do not mark live scenarios confirmed unless performed.

## Native stream-scene evidence

On the previous GDI measurement path, a single 4800-character row took approximately 0.46–0.48 seconds and 60 rows took 29.17 seconds. The revised isolated DirectWrite scene verified all 240 exact row positions at 359.083 ms, 100 unchanged paint-layout calls without remeasurement, exact resize at 707.561 ms, actual native draw and clean teardown at 814.567 ms. Test result: 1 passed in 0.83 s. The typography uses the same native DirectWrite layout for measurement and drawing; this is not a pixel-equivalence comparison against the old GDI font.
