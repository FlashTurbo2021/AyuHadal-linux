"""Pack Telegram Desktop's monochrome icons without a runtime PNG dependency.

Pass a checkout of the pinned Telegram/Resources/icons/folders directory.
The order matches TDLib's DialogFilter::init_icon_names. No downloading,
colour mapping, resizing or changes to the upstream artwork occur here.
"""
import argparse
from itertools import groupby
from pathlib import Path
from struct import pack

from PIL import Image

NAMES = (
    "all unread unmuted bots channels group private custom setup cat crown "
    "favorite flower game home love mask party sport study trade travel work "
    "airplane book light like money note palette"
).split()


def read_mask(path: Path) -> bytes:
    with Image.open(path) as source:
        if source.size != (108, 108):
            raise ValueError(f"{path} expected 108 x 108")
        # Upstream stores coverage against black. Light, Like and Palette
        # use a slightly tinted foreground. Preserve the blue byte (BGRA).
        _, _, blue, alpha = source.convert("RGBA").split()
        if alpha.getextrema() != (255, 255) or blue.getextrema()[0] != 0:
            raise ValueError(f"Expected an opaque mask against black in {path}")
        return blue.tobytes()


def encode(folder: Path) -> bytes:
    table = bytearray()
    data = bytearray()
    for name in NAMES:
        mask = read_mask(folder / f"folders_{name}@3x.png")
        table.extend(pack("<I", len(data)))
        for sample, run in groupby(mask):
            length = sum(1 for _ in run)
            while length > 0:
                chunk = min(length, 255)
                data.extend((chunk, sample))
                length -= chunk
    table.extend(pack("<I", len(data)))
    return bytes(table + data)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    folder = parser.parse_args().folder
    dest = Path(__file__).resolve().parents[1] / "assets" / "folder-icons.bin"
    dest.write_bytes(encode(folder))
    print(f"{len(NAMES)} Telegram masks, {dest.stat().st_size} bytes")
