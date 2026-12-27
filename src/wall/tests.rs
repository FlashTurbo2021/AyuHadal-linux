use super::*;
use crate::prefs_bundle::{self, Personalization};

#[test]
fn scene_surfaces_preserve_aspect_ratio_and_memory_bounds() {
    assert_eq!(scene_size(3840, 2160, true), (1152, 648));
    assert_eq!(scene_size(3840, 2160, false), (1920, 1080));
    assert_eq!(scene_size(2160, 3840, true), (461, 820));
    assert_eq!(scene_size(2160, 3840, false), (720, 1280));
    for (animated, max_w, max_h) in [(true, 1152, 820), (false, 1920, 1280)] {
        assert_eq!(scene_size(403, 251, animated), (403, 251));
        assert_eq!(scene_size(-1, 0, animated), (1, 1));
        assert_eq!(scene_size(i32::MAX, 1, animated), (max_w, 1));
        assert_eq!(scene_size(1, i32::MAX, animated), (1, max_h));
        for (dw, dh) in [
            (870, 1012),
            (1210, 812),
            (1920, 1280),
            (4112, 1191),
            (841, 2227),
            (i32::MAX, i32::MAX),
        ] {
            let (w, h) = scene_size(dw, dh, animated);
            assert!((1..=max_w).contains(&w) && (1..=max_h).contains(&h));
            let error = i64::from(w) * i64::from(dh) - i64::from(h) * i64::from(dw);
            assert!(error.abs() * 2 <= i64::from(dw.max(dh)));
        }
    }
}

#[test]
fn stable_file_ids_and_limits_match_the_renderer() {
    assert_eq!(DEPTH, prefs_bundle::WALLPAPER_DEPTH);
    assert_eq!(MAX_WALLPAPER, prefs_bundle::MAX_WALLPAPER);
    assert_eq!(
        [0, 1, 2, 3].map(name),
        ["Без обоев", "Волны", "Звёзды", "Глубина"]
    );
    for (index, item) in CATALOG.iter().enumerate() {
        assert_eq!(index, item.id as usize);
        assert!(!CATALOG[..index].iter().any(|w| w.name == item.name));
        assert_eq!(animated(item.id), item.id != 0);
        assert_eq!(tiled(item.id), matches!(item.id, 3 | 10 | 15));
        assert_eq!(light(item.id), matches!(item.id, 14 | 15));
        for dpi in [72, 96, 120, 144, 192, 288] {
            if let Some((w, h)) = tile_size(item.id, dpi) {
                assert!(w <= 1152 && h <= 820 && w * 2 == h * 3);
                assert_eq!(w, 6 * dpi.min(192));
            }
        }
    }
    let style = Personalization::default();
    assert_eq!(
        (style.wallpaper_speed, style.wallpaper_intensity),
        (100, 100)
    );
    for (speed, intensity, valid) in [
        (MIN_SPEED, 0, true),
        (MAX_SPEED, MAX_INTENSITY, true),
        (MIN_SPEED - 1, 100, false),
        (MAX_SPEED + 1, 100, false),
        (100, MAX_INTENSITY + 1, false),
    ] {
        let p = Personalization {
            wallpaper_speed: speed,
            wallpaper_intensity: intensity,
            ..style
        };
        assert_eq!(p.validate().is_ok(), valid);
    }
}

#[test]
fn only_animated_wallpapers_move_and_the_speed_scales_time() {
    let (w, h) = (192, 128);
    let mut a = vec![0; w * h];
    let mut b = a.clone();
    for Wallpaper {
        id, name, animated, ..
    } in CATALOG
    {
        render(&mut a, w, h, 0., id);
        render(&mut b, w, h, 2., id);
        let changed = a.iter().zip(&b).filter(|(x, y)| x != y).count();
        assert!(
            if animated { changed > 20 } else { changed == 0 },
            "{name}: {changed}"
        );
        render_with(&mut a, w, h, 1., id, 200, 100);
        assert!(a == b, "{name} at double speed");
        render_with(&mut a, w, h, 8., id, 0, 100);
        assert!(a == b, "{name} at minimum speed");
        render_with(&mut a, w, h, 2., id, 100, 45);
        assert_eq!(a != b, id != 0, "{name} at reduced intensity");
        render_with(&mut a, w, h, 2., id, 100, 0);
        let base = background(id);
        assert!(a.iter().all(|&p| p == base), "{name} at zero intensity");
    }
}

#[test]
fn stopped_previews_match_the_first_frame_and_move_at_gallery_size() {
    let (w, h) = (290, 172);
    let mut still = vec![0; w * h];
    let mut live = vec![0; w * h];
    for item in CATALOG {
        preview(&mut still, w, h, item.id, 100);
        preview_at(&mut live, w, h, 0., item.id, MAX_SPEED, 100);
        assert!(still == live, "stopped preview {}", item.name);
        preview_at(&mut live, w, h, 1.2, item.id, 200, 100);
        let changed = still.iter().zip(&live).filter(|(a, b)| a != b).count();
        assert!(
            if item.id == 0 {
                changed == 0
            } else {
                changed > 200
            },
            "{}: {changed}",
            item.name
        );
        preview_at(&mut still, w, h, 2.4, item.id, 100, 100);
        assert!(still == live, "preview speed {}", item.name);
    }
}

#[test]
fn waves_and_stars_use_neutral_hadal_greys_at_every_intensity() {
    let (w, h) = (322, 180);
    let mut pixels = vec![0; w * h];
    for id in [1, 2] {
        for intensity in [0, 45, 100, MAX_INTENSITY] {
            for sample in [false, true] {
                paint(&mut pixels, w, h, 3.8, id, intensity, sample);
                assert!(pixels.contains(&0x131313));
                assert_eq!(pixels.iter().any(|&p| p > 0x131313), intensity > 0);
                assert!(pixels.iter().all(|&p| p == (p & 255) * 0x010101));
            }
        }
    }
}

#[test]
fn redraws_are_bounded_on_tiny_and_extreme_aspect_ratios() {
    let mut pixels = vec![u32::MAX; 4096];
    for id in (0..=MAX_WALLPAPER).chain([u8::MAX]) {
        for (w, h) in [(1, 1), (7, 193), (211, 9), (69, 53)] {
            pixels.fill(u32::MAX);
            render_with(&mut pixels, w, h, f32::NAN, id, u16::MAX, u16::MAX);
            assert!(pixels[..w * h].iter().all(|&p| p <= 0xffffff), "scene {id}");
            preview(&mut pixels, w, h, id, 100);
            assert!(
                pixels[..w * h].iter().all(|&p| p <= 0xffffff),
                "preview {id}"
            );
            assert!(pixels[w * h..].iter().all(|&p| p == u32::MAX));
        }
    }
    pixels.fill(17);
    for (w, h) in [(0, 1), (1, 0), (65, 64), (usize::MAX, usize::MAX)] {
        preview(&mut pixels, w, h, 4, 100);
    }
    assert!(pixels.iter().all(|&p| p == 17));
}

/// Render directly into a top-down Win32 DIB, without opening a window, using
/// a profile, or relying on a particular monitor's display scale.
fn sheet(
    path: &std::path::Path,
    cols: usize,
    rows: usize,
    cw: usize,
    ch: usize,
    mut draw: impl FnMut(&mut [u32], usize, usize),
) {
    const GAP: usize = 10;
    let (w, h) = (cols * (cw + GAP) + GAP, rows * (ch + GAP) + GAP);
    let mut canvas = vec![0x191c20u32; w * h];
    let mut cell = vec![0; cw * ch];
    for row in 0..rows {
        for col in 0..cols {
            draw(&mut cell, col, row);
            let x = GAP + col * (cw + GAP);
            let y = GAP + row * (ch + GAP);
            for (j, scan) in cell.chunks_exact(cw).enumerate() {
                let i = (y + j) * w + x;
                canvas[i..i + cw].copy_from_slice(scan);
            }
        }
    }
    let mut out = vec![0; 54];
    out[..2].copy_from_slice(b"BM");
    for (i, v) in [
        (2, (54 + w * h * 4) as i32),
        (10, 54),
        (14, 40),
        (18, w as i32),
        (22, -(h as i32)),
        (26, 1 | (32 << 16)),
        (34, (w * h * 4) as i32),
    ] {
        out[i..i + 4].copy_from_slice(&v.to_le_bytes());
    }
    out.extend(canvas.into_iter().flat_map(u32::to_le_bytes));
    std::fs::write(path, out).unwrap();
}

#[test]
fn native_wallpaper_catalog_and_motion_strips() {
    let Some(dir) = std::env::var_os("HADAL_TEST_FRAMES").map(std::path::PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    sheet(
        &dir.join("Hadal-Wall-Catalog.bmp"),
        4,
        4,
        352,
        216,
        |buf, col, row| {
            preview(buf, 352, 216, CATALOG[row * 4 + col].id, 100);
        },
    );
    let live: Vec<_> = CATALOG.iter().filter(|w| w.animated).collect();
    sheet(
        &dir.join("Hadal-Wall-Motion.bmp"),
        3,
        live.len(),
        352,
        190,
        |buf, col, row| {
            preview_at(buf, 352, 190, [0., 2.5, 6.][col], live[row].id, 100, 100);
        },
    );
    let patterns: Vec<_> = CATALOG.iter().filter(|w| w.tiled).collect();
    sheet(
        &dir.join("Hadal-Wall-Repeats.bmp"),
        1,
        patterns.len(),
        1040,
        458,
        |buf, _, row| {
            let id = patterns[row].id;
            let (w, h) = tile_size(id, 96).unwrap();
            let (w, h) = (w as usize, h as usize);
            let mut tile = vec![0; w * h];
            render(&mut tile, w, h, 2.85, id);
            for (j, scan) in buf.chunks_exact_mut(1040).enumerate() {
                let y = j + h / 2;
                let shift = (y / h % 2) * (w / 2);
                for (i, p) in scan.iter_mut().enumerate() {
                    *p = tile[y % h * w + (i + shift) % w];
                }
            }
        },
    );
}
