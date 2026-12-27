//! A palette is independent of the Windows light/dark setting. Resolve both
//! schemes on selection, never while drawing individual glyphs or pixels.
use super::{contrast, luminance, ratio};
use crate::spoiler_data::mix;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Scheme {
    pub wall: u32,
    pub rail: u32,
    pub base: u32,
    pub bubble: u32,
    pub field: u32,
    pub hover: u32,
    pub line: u32,
    pub own: u32,
    pub picked: u32,
    pub ink: u32,
    pub secondary: u32,
    pub soft: u32,
    pub accent: u32,
    pub on_accent: u32,
    pub menu: u32,
    pub outline: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Pair {
    pub dark: Scheme,
    pub light: Scheme,
}

// The original neutral Hadal values from build.2, including its subtly
// cooler outgoing messages. Extra roles match the same graphite surfaces.
pub(crate) const HADAL: Pair = Pair {
    dark: Scheme {
        wall: 0x131313, rail: 0x171717, base: 0x1e1e1e, bubble: 0x282828,
        field: 0x292929, hover: 0x323232, line: 0x383838, own: 0x363b40,
        picked: 0x343434, ink: 0xf2f2f2, secondary: 0xc8c8c8, soft: 0xb5b5b5,
        accent: 0xf5f5f5, on_accent: 0x101010, menu: 0x242424, outline: 0x505050,
    },
    light: Scheme {
        wall: 0xeeeeee, rail: 0xe9e9e9, base: 0xfafafa, bubble: 0xffffff,
        field: 0xeaeaea, hover: 0xe5e5e5, line: 0xd7d7d7, own: 0xdfe4e8,
        picked: 0xdedede, ink: 0x161616, secondary: 0x414141, soft: 0x575757,
        accent: 0x1b1b1b, on_accent: 0xffffff, menu: 0xf6f6f6, outline: 0xc7c7c7,
    },
};

// These values also provide the stable drawing keys used by existing views.
pub(crate) const PIXEL: Pair = Pair {
    dark: Scheme {
        wall: 0x101318, rail: 0x14171c, base: 0x191c20, bubble: 0x252a31,
        field: 0x292e35, hover: 0x333a44, line: 0x3a4049, own: 0x213d5b,
        picked: 0x2b405a, ink: 0xe5e8ee, secondary: 0xc3c8d1, soft: 0xaeb8c5,
        accent: 0xa8c8ff, on_accent: 0x062e59, menu: 0x22272e, outline: 0x4a515b,
    },
    light: Scheme {
        wall: 0xeff3f9, rail: 0xe9eff7, base: 0xf9faff, bubble: 0xffffff,
        field: 0xe8edf5, hover: 0xdfe6f0, line: 0xd3dae5, own: 0xd9e9ff,
        picked: 0xcfe3ff, ink: 0x181c22, secondary: 0x3e4856, soft: 0x4f5c6e,
        accent: 0x124f94, on_accent: 0xffffff, menu: 0xf5f8ff, outline: 0xc3ccd9,
    },
};

// IDs are persisted in local preferences and portable settings. Append only.
const PALETTES: [(&str, Pair); 7] = [
    ("Hadal", HADAL),
    ("Pixel", PIXEL),
    ("Прилив", Pair {
        dark: Scheme {
            wall: 0x0b161a, rail: 0x0f1c20, base: 0x142125, bubble: 0x1d2c31,
            field: 0x233136, hover: 0x2c3a40, line: 0x32424a, own: 0x123f4a,
            picked: 0x20404b, accent: 0x89dce6, menu: 0x1a292f, outline: 0x40525b,
            ..PIXEL.dark
        },
        light: Scheme {
            wall: 0xe8f1f3, rail: 0xe0edf1, base: 0xf7fbfc, field: 0xe3edf1,
            hover: 0xdde8ec, line: 0xcfdfe3, own: 0xd1ebee, picked: 0xc4e6ed,
            accent: 0x005965, menu: 0xf0f7f9, outline: 0xbacdd3,
            ..PIXEL.light
        },
    }),
    ("Шалфей", Pair {
        dark: Scheme {
            wall: 0x101611, rail: 0x151b16, base: 0x1b211c, bubble: 0x262d27,
            field: 0x28312b, hover: 0x323b34, line: 0x3b443e, own: 0x263e30,
            picked: 0x2b4034, accent: 0xa4deb4, menu: 0x222b24, outline: 0x49584d,
            ..HADAL.dark
        },
        light: Scheme {
            wall: 0xebf0e9, rail: 0xe3ebe2, base: 0xf8fbf6, field: 0xe5ede3,
            hover: 0xe0e9df, line: 0xd2dcd1, own: 0xdcebdd, picked: 0xcde6d4,
            accent: 0x215d39, menu: 0xf1f6ef, outline: 0xc1cfc2,
            ..HADAL.light
        },
    }),
    ("Ирис", Pair {
        dark: Scheme {
            wall: 0x15121b, rail: 0x191620, base: 0x201c27, bubble: 0x2c2734,
            field: 0x302b39, hover: 0x3b3546, line: 0x433e4b, own: 0x403355,
            picked: 0x403857, accent: 0xd6bcff, menu: 0x292432, outline: 0x554b61,
            ..HADAL.dark
        },
        light: Scheme {
            wall: 0xf1eef6, rail: 0xebe6f3, base: 0xfcfaff, field: 0xeee9f6,
            hover: 0xe8e3f0, line: 0xdcd6e7, own: 0xeae2fa, picked: 0xe4dbfa,
            accent: 0x593a91, menu: 0xf8f5fb, outline: 0xcebedc,
            ..HADAL.light
        },
    }),
    ("Терракота", Pair {
        dark: Scheme {
            wall: 0x1b1411, rail: 0x201916, base: 0x251e1a, bubble: 0x312925,
            field: 0x352c28, hover: 0x403732, line: 0x4b4039, own: 0x503428,
            picked: 0x4f382d, accent: 0xffbc95, menu: 0x2f2622, outline: 0x615248,
            ..HADAL.dark
        },
        light: Scheme {
            wall: 0xf5efe9, rail: 0xf3e9de, base: 0xfffbf6, field: 0xf4eae2,
            hover: 0xefe3db, line: 0xe3d7cb, own: 0xf9e4d7, picked: 0xf6ddce,
            accent: 0x8c3917, menu: 0xfcf6ef, outline: 0xd1c1b6,
            ..HADAL.light
        },
    }),
    ("Роза", Pair {
        dark: Scheme {
            wall: 0x191317, rail: 0x21181d, base: 0x241d22, bubble: 0x30282e,
            field: 0x352b32, hover: 0x40343e, line: 0x473b45, own: 0x4a3041,
            picked: 0x503445, accent: 0xffb3d3, menu: 0x2e242b, outline: 0x594a54,
            ..HADAL.dark
        },
        light: Scheme {
            wall: 0xf6edf1, rail: 0xf3e6ee, base: 0xfff9fc, field: 0xf3e8ee,
            hover: 0xeee2ea, line: 0xe6d4df, own: 0xf9e0ed, picked: 0xf7d9e9,
            accent: 0x8d2957, menu: 0xfcf3f8, outline: 0xd6bdca,
            ..HADAL.light
        },
    }),
];

pub(crate) const MAX_PALETTE: u8 = PALETTES.len() as u8 - 1;
pub(crate) const ACCENTS: [(&str, u32); 6] = [
    ("Лазурь", 0x3485e5), ("Бирюза", 0x009b94), ("Зелёный", 0x4f9146),
    ("Янтарь", 0xe16e18), ("Коралл", 0xe34369), ("Фиолетовый", 0x8560d9),
];

pub(super) fn palette(id: u8) -> &'static (&'static str, Pair) {
    PALETTES.get(usize::from(id)).unwrap_or(&PALETTES[0])
}

/// Keep the surface's brightness when changing its hue. This avoids
/// washing out small labels and avoids carrying blue into a warm accent.
fn tint(surface: u32, accent: u32, light: bool) -> u32 {
    let gray = |c: u32| (((c >> 16 & 255) * 54 + (c >> 8 & 255) * 183 + (c & 255) * 19) / 256) as i32;
    let value = gray(surface);
    let origin = gray(accent);
    let channel = |shift: u32| {
        let delta = ((accent >> shift & 255) as i32 - origin) / 5;
        ((value + delta).clamp(0, 255) as u32) << shift
    };
    let result = channel(16) | channel(8) | channel(0);
    // Protect the most demanding sender colour and secondary text.
    let fg = if light { 0x4f5c6e } else { 0xff8989 };
    if contrast(fg, result) >= 4.5 { result } else { (value as u32) * 0x010101 }
}

impl Scheme {
    pub(crate) fn surfaces(self) -> [u32; 9] {
        [self.wall, self.rail, self.base, self.bubble, self.field, self.hover, self.picked, self.own, self.menu]
    }

    fn with_accent(mut self, rgb: u32, light: bool) -> Self {
        self.own = tint(self.own, rgb, light);
        self.picked = tint(self.picked, rgb, light);
        let limit = self.surfaces().into_iter().map(luminance)
            .reduce(|a, b| if light { a.min(b) } else { a.max(b) }).unwrap();
        let readable = |color| {
            let ink = luminance(color);
            // The article button is drawn inside both kinds of bubble and
            // over a selected row. Its 36/255 accent wash reduces contrast.
            ratio(ink, limit) >= 4.5 && [self.bubble, self.own, self.picked].into_iter()
                .all(|bg| ratio(ink, luminance(mix(bg, color, 36))) >= 4.5)
        };
        let end = if light { 0 } else { 0xffffff };
        // Use the exact user value whenever possible. Otherwise find the
        // smallest change towards the text side of the current scheme.
        self.accent = if readable(rgb) {
            rgb
        } else {
            let (mut lo, mut hi) = (0, 255);
            while hi - lo > 1 {
                let mid = (lo + hi) / 2;
                if readable(mix(rgb, end, mid)) { hi = mid } else { lo = mid }
            }
            mix(rgb, end, hi)
        };
        self.on_accent = if light { 0xffffff } else { 0x101010 };
        self
    }
}

pub(crate) fn pair(id: u8, accent: Option<u32>) -> Pair {
    let base = palette(id).1;
    match accent.filter(|rgb| *rgb <= 0xffffff) {
        None => base,
        Some(rgb) => Pair {
            dark: base.dark.with_accent(rgb, false),
            light: base.light.with_accent(rgb, true),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{accent_label, palette_name};

    #[test]
    fn original_hadal_pixel_and_personal_rgb_are_independent() {
        let dark = pair(0, None).dark;
        assert_eq!([dark.base, dark.rail, dark.wall, dark.bubble, dark.own, dark.accent],
            [0x1e1e1e, 0x171717, 0x131313, 0x282828, 0x363b40, 0xf5f5f5]);
        assert_eq!(pair(1, None), PIXEL);
        assert_eq!(pair(255, None), HADAL);
        assert_eq!(pair(1, Some(0x1000000)), PIXEL);
        for id in 0..=MAX_PALETTE {
            let custom = pair(id, Some(0x000000));
            assert_ne!(custom.dark.accent, 0);
            assert_eq!(custom.light.accent, 0);
            assert_eq!(pair(id, Some(0xffffff)).dark.accent, 0xffffff);
            assert_eq!(pair(id, Some(0xffcc88)).dark.accent, 0xffcc88);
            assert_eq!(pair(id, Some(0x2a3055)).light.accent, 0x2a3055);
            assert_eq!(pair(id, None).dark.base, custom.dark.base);
            assert_ne!(pair(id, None).dark, pair(id, None).light);
        }
        assert_eq!(accent_label(Some(0x00ab12)), "#00AB12");
        assert_eq!(accent_label(None), "Из палитры");
    }

    #[test]
    fn contrast_for_every_palette_and_custom_rgb_extremes() {
        let choices = [0, 0x22, 0x60, 0x80, 0xc0, 0xff];
        let mut samples = vec![None];
        samples.extend(ACCENTS.map(|(_, c)| Some(c)));
        for r in choices {
            for g in choices {
                for b in choices {
                    samples.push(Some(r << 16 | g << 8 | b));
                }
            }
        }
        for id in 0..=MAX_PALETTE {
            for &sample in &samples {
                let pair = pair(id, sample);
                for scheme in [pair.dark, pair.light] {
                    let check = |fg, bg| {
                        let ratio = contrast(fg, bg);
                        assert!(ratio >= 4.5, "{} {sample:?} #{fg:06x}/#{bg:06x} {ratio:.2}", palette_name(id));
                    };
                    for surface in scheme.surfaces() {
                        for fg in [scheme.ink, scheme.secondary, scheme.soft, scheme.accent] {
                            check(fg, surface);
                        }
                    }
                    check(scheme.on_accent, scheme.accent);
                    check(scheme.on_accent, scheme.ink);
                    for bg in [scheme.bubble, scheme.own, scheme.picked] {
                        check(scheme.accent, mix(bg, scheme.accent, 36));
                    }
                }
            }
        }
    }
}
