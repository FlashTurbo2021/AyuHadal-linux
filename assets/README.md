# Emoji catalog
The built-in picker uses all 3,781 fully-qualified Emoji 16.0
sequences from Unicode's emoji-test.txt (2024-08-14), annotated in Russian
and English with CLDR 46 annotations. The Unicode License is in
../licenses/Unicode-LICENSE.txt.
Sources:
- https://unicode.org/Public/emoji/16.0/emoji-test.txt
- https://github.com/unicode-org/cldr/tree/release-46/common/annotations
The TSV is UTF-8: emoji sequence, tab, English short name / keywords,
Russian keywords, with skin-tone variants sorted after base entries.
emoji-categories.bin contains one byte (0–8) per TSV line, matching the
nine Unicode Emoji 16.0 groups in test-data order (Smileys & Emotion,
People & Body, Animals & Nature, Food & Drink, Travel & Places,
Activities, Objects, Symbols, Flags). It has no additional assets.

# Telegram folder icons

`folder-icons.bin` contains lossless run-length encoded alpha masks from
[Telegram Desktop's folder resources](https://github.com/telegramdesktop/tdesktop/tree/be80088b699f1e9e3f1a1c1f9cc7302d97978441/Telegram/Resources/icons/folders)
at the same revision as the emoji atlas. The artwork is © Telegram Desktop
contributors. See [the upstream licence](../licenses/Telegram-Desktop-LICENSE.txt).
The 30 names and order match [TDLib DialogFilter](https://github.com/tdlib/td/blob/ba53e6aefe05047ca11c476bfad519c5d580e7d5/td/telegram/DialogFilter.cpp).

To regenerate, install Pillow for Python 3 and run
`python tools/make-folder-icons.py path/to/Telegram/Resources/icons/folders`
from the repository root. Rendering uses the embedded masks at the current
window DPI and theme colour. No artwork is downloaded at runtime.


# Telegram Desktop emoji artwork

The atlas is converted from public Telegram Desktop resources at commit
`be80088b699f1e9e3f1a1c1f9cc7302d97978441`, `Telegram/Resources/emoji/emoji_1.webp` through `emoji_8.webp`.
The matching `desktop-app/lib_ui` emoji.txt is from `606f5420a4c305547ad892b9377e0420fc7482c4`.
The upstream repository's GPLv3 license with OpenSSL exception is included; the images
retain their upstream/underlying artwork rights. Do not treat them as original Hadal art.
For any public redistribution, verify the emoji artwork rights separately.

Regenerate with `python tools/make-telegram-emoji-art.py DIRECTORY` using the pinned upstream sprite sheets and emoji.txt. 3,900 unique Unicode sequences, 72px source tiles in 32-column grids. Premultiplied BGRA RLE or palette encoding; no runtime network dependency. Unicode messages remain unchanged.
