use super::*;
use crate::prefs_bundle::{self, Personalization};

#[test]
fn scene_surfaces_preserve_aspect_ratio_and_memory_bounds() {
    for animated in [false, true] {
        assert_eq!(scene_size(-1, 0, animated), (1, 1));
        for (w, h) in [
            (403, 251),
            (1920, 1280),
            (2867, 1589),
            (3840, 2160),
            (2160, 3840),
            (7680, 4320),
        ] {
            assert_eq!(scene_size(w, h, animated), (w, h));
        }
    }
    let mut surface = Bands::default();
    surface.reset(3840, 2160, 2.4, 2, 100, 100);
    let mut seen = 0;
    surface.stream(|top, rows, pixels| {
        assert_eq!(top, seen);
        assert_eq!(pixels.len(), 3840 * rows);
        assert!(pixels.len() < DIRECT_PIXELS);
        seen += rows;
    });
    assert_eq!(seen, 2160);
    assert!(surface.allocated_bytes() <= 4 * 1024 * 1024);
}

#[test]
fn native_strips_preserve_subpixel_edges_and_full_scene_coordinates() {
    let (w, h) = (419, 251);
    let mut direct = vec![0; w * h];
    let mut banded = vec![0; w * h];
    for scene in CATALOG
        .into_iter()
        .filter(|item| !item.tiled && item.id != 0)
    {
        for (time, rows) in [(0., 59), (3.25, 37)] {
            render(&mut direct, w, h, time, scene.id);
            let mut sky = living::Sky::default();
            sky.reset(w, scene.id);
            for (i, pixels) in banded.chunks_mut(w * rows).enumerate() {
                draw_rows(pixels, w, h, time, scene.id, 100, false, i * rows, &mut sky);
            }
            assert!(direct == banded, "strip seam in {} at {time}", scene.name);
        }
    }
}

#[test]
fn compressed_native_rows_match_direct_dib_and_corner_samples() {
    let (w, h) = (2051, 483);
    let mut direct = vec![0; w * h];
    let mut surface = Bands::default();
    for id in [1, 4, 5, 14] {
        render_with(&mut direct, w, h, 4.8, id, 125, 110);
        surface.reset(w, h, 4.8, id, 125, 110);
        for _ in 0..2 {
            let mut visits = 0;
            surface.show(
                |_, _| true,
                |y, rows, pixels| {
                    assert!(
                        pixels == &direct[y * w..(y + rows) * w],
                        "bands changed scene {id}"
                    );
                    visits += 1;
                },
            );
            assert!(visits >= 2);
        }
        for y in (0..h).step_by(7).chain([h - 1]) {
            for x in [0, 1, 255, 256, 257, 511, 1024, w - 2, w - 1] {
                assert_eq!(surface.color(x, y), direct[y * w + x]);
            }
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
fn native_wallpaper_detail_sheet_at_150_and_200_percent() {
    let Some(dir) = std::env::var_os("HADAL_TEST_FRAMES").map(std::path::PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    const CW: usize = 408;
    const CH: usize = 240;
    // Unscaled crops of physical pixels, centred on fine details. Render
    // only the rows containing the crop, or one complete pattern repeat.
    let mut scene = Vec::new();
    for (dpi, width, height, time, scale) in
        [(144, 2867, 1589, 0., 150), (192, 3840, 2160, 2.4, 200)]
    {
        sheet(
            &dir.join(format!("Hadal-Wall-Native-{scale}.bmp")),
            3,
            5,
            CW,
            CH,
            |buf, col, row| {
                let id = (1 + row * 3 + col) as u8;
                let (w, h) = tile_size(id, dpi)
                    .map(|(w, h)| (w as usize, h as usize))
                    .unwrap_or((width, height));
                let (u, v) = match id {
                    1 => (0.31, 0.50),
                    2 => (0.26, 0.42),
                    3 | 10 | 15 => (0.27, 0.36),
                    4 => (0.42, 0.54),
                    5 => (0.81, 0.245),
                    6 => (0.71, 0.75),
                    7 => (0.33, 0.45),
                    8 => (0.25, 0.21),
                    9 => (0.52, 0.56),
                    11 => (0.82, 0.78),
                    12 => (0.35, 0.41),
                    13 => (0.766, 0.37),
                    14 => (0.78, 0.70),
                    _ => (0.5, 0.5),
                };
                let x = (w as f32 * u) as usize - CW / 2;
                let y = (h as f32 * v) as usize - CH / 2;
                let (top, rows) = if tiled(id) { (0, h) } else { (y, CH) };
                scene.resize(w * rows, 0);
                draw_rows(
                    &mut scene,
                    w,
                    h,
                    time,
                    id,
                    100,
                    false,
                    top,
                    &mut Default::default(),
                );
                for (j, scan) in buf.chunks_exact_mut(CW).enumerate() {
                    let i = (y - top + j) * w + x;
                    scan.copy_from_slice(&scene[i..i + CW]);
                }
            },
        );
    }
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
