# Build 18 — D03 / D06

## Native accessibility and keyboard (D03)

The main owner-drawn window publishes an actual Windows MSAA client-area
`IAccessible` object on `WM_GETOBJECT / OBJID_CLIENT`. OLEACC marshals it; it
supports the IAccessible vtable and the registered Accessibility typelib
through Windows' IDispatch helpers. The client object exposes names, roles,
selection/focus states, child count, screen-pixel rectangles, hit testing,
navigation, selection of keyboard focus and default actions through the same
application handlers that mouse users invoke. Existing edit HWNDs remain
native accessible controls (with Windows' IAccPropServices labels); they are
not emulated or replaced.

Tab / Shift+Tab traverse the visible main-window actions and native input
fields. Arrows move among canvas targets; PageUp/PageDown scroll chat/topic/
search rows or an open panel. Enter opens the action, Space activates a button
or selects a message, and the context-menu key / Shift+F10 opens a focused chat
context menu. Visible focus is drawn as a contrasting double outline, and
MSAA receives focus/structure-change events. The regular owner-drawn popup
also publishes MSAA menu items and uses its existing keyboard/capture loop
for default action and focus. It retains its visual layout. Native selection
formatting menus use the system menu provider.

Accessible names use the UI's data, not placeholders for real names; stream
mode, locked mode, protected media labels, OTP-sensitive excerpts, spoilers
and collapsed quotes are respected. Accessible action lookup revalidates live
child keys before invoking; stale items removed from a list are not operated
on by old coordinates. The provider also delegates existing edit child HWNDs
to their real native accessible objects. No screen reader runtime, network
service or second parallel UI is required.

Scope: main-window sidebar, chats/topics/search, visible history/attachments
and action targets, composer, settings, welcome, contacts/profile/media
panel, emoji grid and regular context popup. Specialized auxiliary viewer
windows, WebView content and custom inline-bot result grid are not claimed
as independently MSAA-audited by this change.

## Formatting (D06)

The native RichEdit context formatting submenu and Ctrl+Shift+M formatting
menu show full applied styles with checked menu items, partial selection styles
with an explicit “(частично)” label, and the “Очистить стиль” action only when
one or more recognized applied styles intersect the range. Checking a fully
applied style again removes it. Format state comes from the authoritative
Telegram UTF-16 entities; plain and language-tagged preformatted blocks are
one style family. Clear style leaves text, preserved semantic entities such as
custom emoji and automatic links, and unrelated portions of continuous
character styles intact. Date-time entities are treated as atomic when touched, rather than
fabricating two independent timestamps. Other style spans, including tagged
preformatted blocks and links, retain their existing metadata outside the
cleared range. Operations expand internal boundaries to Unicode grapheme
boundaries, preserve native selection and scroll position, update the draft
and refuse to rewrite formatting during IME composition. Modal changes
revalidate profile/chat/topic and the live text before applying.

## Verification

* Linux pure test runner:
  `cargo test --manifest-path parser-tests/Cargo.toml --locked rich_semantics::`
  — 11 passed, including all prior UTF-16, spoiler, quote and date tests and
  new union-coverage, mixed, Unicode grapheme, custom emoji, clear and atomic
  timestamp cases.
* Windows cross-target `cargo check --target x86_64-pc-windows-gnu --bin hadal --tests --locked` passed.
* Windows integration test `check::win32_scenario`: the new assertions call
  Windows `AccessibleObjectFromWindow`, enumerate the real client provider,
  check actual chat and settings names, role, position, hit-test and invoke a
  real chat selection. They also assert that pre-lock child names are
  unavailable while locked. Real RichEdit assertions check native popup
  menu checked/mixed text and enabled clear action, selected UTF-16 offsets,
  newline/emoji preservation and composition guard. These assertions are
  integrated into the existing native test; a native Windows runtime is
  required to execute them.
* On Windows manually run Narrator (Win+Ctrl+Enter), use Tab and Shift+Tab from
  the actual search and composer, traverse a chat and a context popup with
  arrows and Enter, try settings and the emoji panel. With Inspect.exe's
  MSAA mode, compare accessible names, roles, focus and screen location
  against visible canvas actions; check the UIA/LegacyIAccessible bridge.
  Lock Hadal and verify old chat/message names are absent. In RichEdit type
  Cyrillic, emoji/ZWJ, CJK with an IME and multiple paragraphs; mix bold,
  spoiler and date selections and use clear style. Verify that the text,
  selected range, scroll, draft and outside character styling are unchanged.
  Manual Narrator/IME/live-session verification has not been performed in
  the Linux cross-compilation environment.
