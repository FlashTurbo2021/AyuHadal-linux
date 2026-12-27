use super::*;

#[derive(Clone, Copy)]
pub(super) enum Symbol {
    Tool(Tool),
    Submit(bool),
}

pub(super) fn icon_size(dpi: i32) -> i32 {
    gdi::scale(if visual::text_scale() > 110 { 24 } else { 22 }, dpi).clamp(16, 128)
}

// Rounded strokes in a 24-unit grid avoid OS-dependent symbol fonts. Cache
// coverage at display resolution, so hover/theme changes only recolor it.
pub(super) fn icon_alpha(tool: Symbol, side: i32) -> Vec<u8> {
    let scale = side as f32 / 24.;
    let mut mask = vec![0u8; (side * side) as usize];
    let mut stroke = |weight: f32, points: &[(i8, i8)]| {
        let edge = weight * scale * 0.5 + 0.5;
        for pair in points.windows(2) {
            let at = |(x, y): (i8, i8)| (x as f32 * scale - 0.5, y as f32 * scale - 0.5);
            let (x0, y0) = at(pair[0]);
            let (x1, y1) = at(pair[1]);
            let (dx, dy) = (x1 - x0, y1 - y0);
            let length_sq = (dx * dx + dy * dy).max(f32::EPSILON);
            let range = |a: f32, b: f32| {
                ((a.min(b) - edge).ceil() as i32).max(0)
                    ..=((a.max(b) + edge).floor() as i32).min(side - 1)
            };
            for y in range(y0, y1) {
                for x in range(x0, x1) {
                    let (u, v) = (x as f32 - x0, y as f32 - y0);
                    let t = ((u * dx + v * dy) / length_sq).clamp(0., 1.);
                    let (a, b) = (u - t * dx, v - t * dy);
                    let alpha = ((edge - (a * a + b * b).sqrt()) * 255. + 0.5) as u8;
                    let pixel = &mut mask[(y * side + x) as usize];
                    *pixel = (*pixel).max(alpha);
                }
            }
        }
    };
    let t = match tool {
        Symbol::Submit(editing) => {
            if editing {
                stroke(2.4, &[(4, 12), (10, 18), (20, 6)]);
            } else {
                stroke(2.0, &[(2, 5), (21, 12), (2, 19), (5, 12), (2, 5)]);
                stroke(1.9, &[(5, 12), (13, 12)]);
            }
            return mask;
        }
        Symbol::Tool(t) => t,
    };
    match t {
        Tool::Undo | Tool::Redo => {
            let x = |v: i8| if t == Tool::Redo { 24 - v } else { v };
            stroke(2.0, &[(x(9), 4), (x(4), 9), (x(9), 14)]);
            stroke(
                2.0,
                &[
                    (x(5), 9),
                    (x(14), 9),
                    (x(17), 10),
                    (x(19), 12),
                    (x(20), 15),
                    (x(20), 19),
                ],
            );
        }
        Tool::Picture => {
            stroke(
                1.9,
                &[
                    (5, 4),
                    (19, 4),
                    (21, 6),
                    (21, 18),
                    (19, 20),
                    (5, 20),
                    (3, 18),
                    (3, 6),
                    (5, 4),
                ],
            );
            stroke(1.8, &[(3, 17), (10, 11), (14, 15), (17, 12), (21, 16)]);
            stroke(3.1, &[(16, 8), (16, 8)]);
        }
        Tool::Emoji => {
            stroke(
                1.9,
                &[
                    (12, 3),
                    (15, 3),
                    (18, 5),
                    (20, 7),
                    (21, 10),
                    (21, 14),
                    (20, 17),
                    (18, 19),
                    (15, 21),
                    (9, 21),
                    (6, 19),
                    (4, 17),
                    (3, 14),
                    (3, 10),
                    (4, 7),
                    (6, 5),
                    (9, 3),
                    (12, 3),
                ],
            );
            stroke(2.4, &[(9, 9), (9, 10)]);
            stroke(2.4, &[(15, 9), (15, 10)]);
            stroke(1.8, &[(8, 14), (10, 16), (14, 16), (16, 14)]);
        }
        Tool::Link => {
            stroke(
                2.,
                &[
                    (10, 7),
                    (7, 7),
                    (5, 7),
                    (3, 9),
                    (2, 11),
                    (2, 13),
                    (3, 15),
                    (5, 17),
                    (10, 17),
                ],
            );
            stroke(
                2.,
                &[
                    (14, 7),
                    (19, 7),
                    (21, 9),
                    (22, 11),
                    (22, 13),
                    (21, 15),
                    (19, 17),
                    (14, 17),
                ],
            );
            stroke(2., &[(8, 12), (16, 12)]);
        }
        Tool::ListMenu => {
            for y in [6, 12, 18] {
                stroke(3.25, &[(4, y), (4, y)]);
                stroke(2., &[(9, y), (21, y)]);
            }
        }
        Tool::Table => {
            stroke(
                1.8,
                &[
                    (4, 4),
                    (20, 4),
                    (21, 5),
                    (21, 19),
                    (20, 20),
                    (4, 20),
                    (3, 19),
                    (3, 5),
                    (4, 4),
                ],
            );
            stroke(1.8, &[(3, 9), (21, 9)]);
            stroke(1.8, &[(3, 14), (21, 14)]);
            stroke(1.8, &[(12, 9), (12, 20)]);
        }
        _ => return Vec::new(),
    }
    mask
}

pub(super) unsafe fn draw_icon(
    dc: HDC,
    r: RECT,
    side: i32,
    coverage: &[u8],
    ink: u32,
    background: u32,
) {
    if coverage.len() != (side * side) as usize {
        return;
    }
    let fg = visual::resolve(ink);
    let bg = visual::resolve(background);
    let pixels: Vec<u32> = coverage
        .iter()
        .map(|&a| crate::spoiler_data::mix(bg, fg, a as u32))
        .collect();
    let mut info: BITMAPINFO = zeroed();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: side,
        biHeight: -side,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..zeroed()
    };
    StretchDIBits(
        dc,
        (r.left + r.right - side) / 2,
        (r.top + r.bottom - side) / 2,
        side,
        side,
        0,
        0,
        side,
        side,
        pixels.as_ptr().cast(),
        &info,
        DIB_RGB_COLORS,
        SRCCOPY,
    );
}
