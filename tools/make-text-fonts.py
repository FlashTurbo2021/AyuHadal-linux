"""Rebuild the two small DirectWrite faces from the bundled Google Sans.
Run with Python 3 and fonttools==4.59.2. The normal Rust build uses the TTFs
directly. The original multilingual faces stay embedded in the application.
"""
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont


FONTS = Path(__file__).resolve().parents[1] / "fonts"
# Keep in sync with src/rich_layout/fonts.rs. Common punctuation, combining
# characters and variation selectors use the same glyphs as the full face.
RANGES = (
    (0, 0x052F),
    (0x1C80, 0x27FF),
    (0x2C60, 0x2C7F),
    (0x2DE0, 0x2DFF),
    (0xA640, 0xA69F),
    (0xFE00, 0xFE0F),
)


def generate(face):
    source = FONTS / f"GoogleSans-{face}.ttf"
    output = FONTS / f"GoogleSans-Text-{face}.ttf"
    font = TTFont(source, recalcTimestamp=False)
    cmap = font.getBestCmap()
    selected = {c for c in cmap if any(a <= c <= b for a, b in RANGES)}
    options = subset.Options()
    options.layout_features = ["*"]
    options.name_IDs = ["*"]
    options.name_languages = ["*"]
    options.name_legacy = True
    options.notdef_outline = True
    compiler = subset.Subsetter(options=options)
    compiler.populate(unicodes=selected)
    compiler.subset(font)
    font.save(output)

    original = TTFont(source)
    compact = TTFont(output)
    full_map, short_map = original.getBestCmap(), compact.getBestCmap()
    assert set(short_map) == selected
    assert compact["OS/2"].usWeightClass == original["OS/2"].usWeightClass
    for cp, glyph in short_map.items():
        old = full_map[cp]
        assert original["hmtx"][old] == compact["hmtx"][glyph]
        a, b = original["glyf"], compact["glyf"]
        assert a[old].getCoordinates(a) == b[glyph].getCoordinates(b)
    print(output.name, len(selected), "verified characters", output.stat().st_size, "bytes")


if __name__ == "__main__":
    for name in ("Regular", "SemiBold"):
        generate(name)
