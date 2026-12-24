# Build 18 — configurable shortcuts and portable interface preferences

## E10: keyboard

Open **Настройки → Данные и чтение → Горячие клавиши** (or the existing
About → Сочетания клавиш entry). The list displays the live assignment for
each command, supports search by Russian command name, registry ID or chord
(e.g. `Ctrl+R`), and lets the user enter a chord, disable an assignment or
restore its default. Conflicts are checked for overlapping contexts; the
user explicitly approves removal of prior conflicting assignments before a
new one is saved. It is also possible to restore all defaults.

The native main-window message loop routes configured chords through one
registry and exact Ctrl/Shift/Alt matching. This includes navigation and
search, palette, contacts/profile, folders/topics, settings, failed draft
recovery, voice recording, calls/location, lock, safe stream scene and reading
tools, composer operations, formatting, snippets and paste-as-code. The
send and newline bindings are separate; Enter/Ctrl+Enter remains the default
send preference, Shift+Enter is independently assignable. When its default
is removed, the previous Shift+Enter application behavior does not continue
through the RichEdit default. Plain unassigned Enter remains native
multiline editing. Native Ctrl+A/C/V/X/Z/Y, native navigation and system
chords such as Alt+F4 and Shift+F10 are reserved; Ctrl+C/V are not mapped to
new application commands. Ctrl+Alt application chords use left Alt; right
Alt/AltGr and IME composition pass to the native control. Repeated keydown
does not repeat mapped send, lock, stream and other discrete operations.
Unmapped Alt system messages, including Alt+F4, follow the original USER32
dispatch/close-to-tray path. Shortcut changes are reflected in hints for
search, failed draft recovery, lock and location stop. A mouse-accessible
restore-failed settings action stays available if that chord is disabled.

The registry is context-aware (main canvas / native search / composer).
Auxiliary native dialogs/viewers keep their own local navigation keys rather
than intercepting their text fields or system close shortcuts. Command
availability remains governed by original account, permissions and editor
handlers. No WebView was added.

## E19: interface-only preferences

Open **Настройки → Данные и чтение → Экспорт интерфейса / Импорт интерфейса**.

The versioned UTF-8 JSON format `hadal-ui-preferences`, version 1, contains
only the explicit allowlist:

- View/window: theme, wallpaper, wide channel mode, minimize and close-to-tray.
- Interface resources: avatars, thumbnails and animation (the independent
  flags underlying resource/low-power display preferences).
- Keyboard: Send mode and numeric shortcut override codes from the known
  command registry.

No profile/session database, account list, DPAPI material, Telegram/MCP tokens
or grants, personal messages/chat IDs, network autoload exceptions, private
notification lists, draft or local file contents enter this format. Import
rejects unknown or missing fields, duplicate JSON names (including escaped
names), invalid versions/types/ranges, conflicting or reserved shortcut
assignments, and files over 16 KiB. File dialogs require one ordinary local
JSON file. Import opens the selected file with a bounded read and rejects
reparse paths. Export writes a new sibling-stage file and publishes without
replacing an existing target, so a wrong filename cannot clobber unrelated
data.

The native import preview shows each changed old/new value and the exact
shortcut differences. Users select whole groups or individual appearance and
resource fields. The send mode and shortcut map are a single validated
keyboard group to prevent a partial map from creating conflicts. The final
confirmation applies only the selected values to the existing local global
settings record with its atomic writer. No session is reconnected or replaced.
Cancel, malformed files or failed persistence leave settings unchanged.

## Verification

Portable commands (Linux test runner):

- `cargo test --manifest-path parser-tests/Cargo.toml --locked --offline hotkey_data::`
  — 3 passed: exact defaults, disjoint contexts, Ctrl+R / Ctrl+Shift+R,
  Shift+Enter, standard clipboard passthrough, conflict resolution, reserved
  chords, validation and map roundtrip.
- `cargo test --manifest-path parser-tests/Cargo.toml --locked --offline prefs_bundle::`
  — 3 passed: strict package allowlist, forbidden private fields, malformed /
  duplicate fields, type/range/key conflicts, maximum size and per-field
  merge preserving unselected values.

Native Windows assertions added to existing `check::win32_scenario` exercise
actual RichEdit text insertion through the same shortcut dispatcher (new
newline chord, disabled old Shift+Enter, standard clipboard passthrough,
disabled old formatting chord and IME composition guard). Added Windows
tests for settings persistence roundtrip, selecting import fields and actual
temporary-file package export/read/no-cross-file-clobber. They are checked
by Windows-target Rust compilation; the native Windows GUI, real IME typing,
file picker and Narrator runtime were not available on this Linux turn.

Manual Windows verification: change a shortcut in the keyboard menu (try a
conflicting chord and accept/decline), change Send and Newline independently,
search both names and chord, restart and verify persistence. Check native
Ctrl+C/V/X/Z, CJK IME and AltGr text entry, then Alt+F4 with close-to-tray
enabled. Export with a new JSON filename, inspect it, import from another
settings state, toggle a single view/resource field, review keyboard changes,
cancel once and confirm once. Try a duplicate/unknown token field and an
existing output filename; neither should modify any existing file or session.
