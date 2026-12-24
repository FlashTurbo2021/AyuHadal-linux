# Hadal 0.0.1-build19 — native verification

Private candidate, not published, not release-signed.

- Native Windows GNU Rust 1.90.0: locked all-target check passed.
- Final native executable SHA256: 4386AAE502B6D258F18C7752FC4CEEBC7AC45D21113E3C0D74146630613B41C8.
- 425 main general tests + five isolated native scenarios + 29 installer + 10 client-check: **469 passed, 0 failed, 1 intentionally ignored**.
- Native long formatted/bidirectional text and exact cached raster vs native pixel tests both pass, including deterministic graphics and COM teardown.
- Approved MCP fixture tests a real two-document sendMessageAlbum, exact reply route, first caption, input files, distinct tracked sequences, and strict nine-command catalog.
- Native hidden window checks actual emoji picker, send button and text, loaded scrollbar thumb drag, track click, latest jump and deferred page request. The GDI test checks 600 redraws: 54 -> 58 -> 58; initial +4 is precisely 3 retained cached bitmaps and one raster DC. Surface retains two handles throughout; no unaccounted growth.
- Scaled wallpaper reference checks 900×580, 1800×1050 and 2300×1300.

These are isolated synthetic/local tests. They do not prove live Telegram server acceptance, a clean Windows N/KN installation, a real call/conference, or operation through a real authenticated proxy. No account data was used. No public release was made. Foreground benchmark results are tracked separately.
