//! The viewer owns its fitted frame and at most one source-resolution crop.
//! History thumbnails stay hot. There is only one outstanding request for
//! this surface. During a drag we stretch the fit and refine on release.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PhotoError {
    FileLimit(u64),
    PixelLimit(u32, u32),
    Unsupported,
    Damaged,
    Codec,
    Access,
    Timeout,
    Busy,
}
impl PhotoError {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::FileLimit(_) => "Фото больше 8 МиБ",
            Self::PixelLimit(..) => "Фото превышает лимит разрешения",
            Self::Unsupported => "Этот формат фото не поддерживается",
            Self::Damaged => "Файл повреждён или загружен не полностью",
            Self::Codec => "Декодер этого формата недоступен в Windows",
            Self::Access => "Не удалось прочитать файл",
            Self::Timeout => "Фото не удалось открыть за 2 секунды",
            Self::Busy => "Декодер занят",
        }
    }
    pub(crate) fn detail(self, file_size: i64, dimensions: (i32, i32)) -> String {
        let bytes = match self {
            Self::FileLimit(n) => n,
            _ => file_size.max(0) as u64,
        };
        let (w, h) = match self {
            Self::PixelLimit(w, h) => (w, h),
            _ => (dimensions.0.max(0) as u32, dimensions.1.max(0) as u32),
        };
        let mut parts = Vec::new();
        if w != 0 && h != 0 {
            parts.push(format!("{w} × {h}"));
        }
        if bytes != 0 {
            parts.push(if bytes < 1024 || matches!(self, Self::FileLimit(_)) {
                format!("{bytes} Б")
            } else if bytes < 1_048_576 {
                format!("{} КиБ", bytes.div_ceil(1024))
            } else {
                format!("{:.2} МиБ", bytes as f64 / 1_048_576.)
            });
        }
        match self {
            Self::PixelLimit(..) => parts.push("До 8192 по стороне и 16 Мп".into()),
            Self::Unsupported => parts.push("JPEG, PNG, BMP или WebP".into()),
            _ if parts.is_empty() => parts.push("Размер неизвестен".into()),
            _ => {}
        }
        parts.join("  ·  ")
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Request {
    crop: Option<[u32; 4]>,
    size: (u32, u32),
}
struct Frame {
    pixels: Pixels,
    source: (u32, u32),
    bytes: u64,
    lease: Arc<crate::file_tools::LockedFile>,
}
type ResultFrame = Result<Frame, (PhotoError, u64)>;

fn decode(
    path: &str,
    req: Request,
    lease: Option<Arc<crate::file_tools::LockedFile>>,
) -> ResultFrame {
    // Keep the original local object open. Subsequent crop requests read that
    // exact handle, even if a different object later appears under this name.
    let lease = match lease {
        Some(lease) => lease,
        None => {
            let path = local_name(path).ok_or((PhotoError::Access, 0))?;
            let root = [path.as_bytes()[0] as u16, 58, 92, 0];
            if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 3 | 6) {
                return Err((PhotoError::Access, 0));
            }
            Arc::new(crate::file_tools::LockedFile::open(&path).ok_or((PhotoError::Access, 0))?)
        }
    };
    let len = lease.len();
    if len > MAX_FILE {
        return Err((PhotoError::FileLimit(len), len));
    }
    if len < 16 {
        return Err((PhotoError::Damaged, len));
    }
    let bytes = lease
        .read_bounded(MAX_FILE, &AtomicBool::new(false))
        .map_err(|_| (PhotoError::Access, len))?;
    let mut error = PhotoError::Damaged;
    let mut source = (0, 0);
    let target = Target {
        size: req.size,
        shape: Shape::Image(0),
    };
    let pixels = wic::decode_part(&bytes, Some(target), req.crop, &mut source, &mut error)
        .ok_or((error, bytes.len() as u64))?;
    Ok(Frame {
        pixels,
        source,
        bytes: bytes.len() as u64,
        lease,
    })
}

#[derive(Default)]
pub(crate) struct GalleryImage {
    path: String,
    source: (u32, u32),
    bytes: u64,
    lease: Option<Arc<crate::file_tools::LockedFile>>,
    busy: Option<(Request, Receiver<ResultFrame>)>,
    preview: Option<Bitmap>,
    crop: Option<(Request, Bitmap)>,
    failed_crop: Option<Request>,
    error: Option<PhotoError>,
}

fn limit_size(w: u32, h: u32, limit: u32) -> (u32, u32) {
    let scale = (limit as f64 / (f64::from(w) * f64::from(h)).max(1.))
        .sqrt()
        .min(1.)
        .min(4096. / f64::from(w.max(h).max(1)));
    (
        ((w as f64 * scale) as u32).max(1),
        ((h as f64 * scale) as u32).max(1),
    )
}

impl GalleryImage {
    #[cfg(test)]
    pub(crate) fn has_detail(&self) -> bool {
        self.crop.is_some() && self.busy.is_none()
    }
    pub(crate) fn dimensions(&self) -> Option<(i32, i32)> {
        (self.source.0 != 0 && self.source.1 != 0)
            .then_some((self.source.0 as i32, self.source.1 as i32))
    }
    pub(crate) fn error(&self) -> Option<PhotoError> {
        self.error
    }
    pub(crate) fn bytes(&self) -> i64 {
        self.bytes as i64
    }
    pub(crate) fn loaded(&self) -> bool {
        self.preview.is_some()
    }
    pub(crate) fn matches(&self, path: &str) -> bool {
        !path.is_empty() && self.path == path
    }
    pub(crate) fn open(&mut self, hwnd: HWND, path: &str, viewport: RECT) {
        if path.is_empty() || hwnd.is_null() || self.matches(path) {
            return;
        }
        *self = Self {
            path: path.to_owned(),
            ..Default::default()
        };
        self.load_fit(hwnd, viewport);
    }
    pub(crate) fn open_verified(
        &mut self,
        hwnd: HWND,
        lease: Arc<crate::file_tools::LockedFile>,
        viewport: RECT,
    ) {
        *self = Self {
            lease: Some(lease),
            ..Default::default()
        };
        self.load_fit(hwnd, viewport);
    }
    fn load_fit(&mut self, hwnd: HWND, viewport: RECT) {
        let size = limit_size(
            (viewport.right - viewport.left).max(1) as u32,
            (viewport.bottom - viewport.top).max(1) as u32,
            1_048_576,
        );
        self.start(hwnd, Request { size, crop: None });
    }
    fn start(&mut self, hwnd: HWND, req: Request) {
        if self.busy.is_some() || self.path.is_empty() && self.lease.is_none() || hwnd.is_null() {
            return;
        }
        let (tx, rx) = sync_channel(1);
        let path = self.path.clone();
        let lease = self.lease.clone();
        let window = hwnd as isize;
        if thread::Builder::new()
            .name("Hadal gallery".into())
            .spawn(move || {
                // Use the same two-call limit and deadline as the existing WIC
                // worker. A stale completion owns no references to app state.
                let result = bounded_wic(move || decode(&path, req, lease))
                    .map_err(|e| (e, 0))
                    .and_then(|v| v);
                if tx.send(result).is_ok() {
                    unsafe {
                        PostMessageW(window as HWND, READY, 0, 0);
                    }
                }
            })
            .is_err()
        {
            if req.crop.is_some() {
                self.failed_crop = Some(req)
            } else {
                self.error = Some(PhotoError::Busy)
            }
        } else {
            self.busy = Some((req, rx));
        }
    }
    pub(crate) unsafe fn drain(&mut self) -> bool {
        let Some((req, rx)) = self.busy.as_ref() else {
            return false;
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err((PhotoError::Busy, 0)),
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
        };
        let req = *req;
        self.busy = None;
        match result.and_then(|frame| {
            if req.crop.is_some() && (self.source != frame.source || self.bytes != frame.bytes) {
                return Err((PhotoError::Access, frame.bytes));
            }
            let bitmap = Bitmap::make(frame.pixels).ok_or((PhotoError::Busy, frame.bytes))?;
            self.source = frame.source;
            self.bytes = frame.bytes;
            self.lease = Some(frame.lease);
            Ok(bitmap)
        }) {
            Ok(bitmap) if req.crop.is_some() => {
                self.crop = Some((req, bitmap));
                self.failed_crop = None;
            }
            Ok(bitmap) => self.preview = Some(bitmap),
            Err(_) if req.crop.is_some() => self.failed_crop = Some(req),
            Err((e, bytes)) => {
                self.error = Some(e);
                self.bytes = bytes;
            }
        }
        true
    }
    /// Fit is always available as a fallback. Only decode a sharper crop when
    /// the zoom level actually exceeds the fitted raster's sample density.
    pub(crate) unsafe fn draw(
        &mut self,
        hwnd: HWND,
        dc: HDC,
        whole: RECT,
        viewport: RECT,
        refine: bool,
    ) -> bool {
        let Some(preview) = self.preview.as_ref() else {
            return false;
        };
        let (w, h) = (whole.right - whole.left, whole.bottom - whole.top);
        if w < 1 || h < 1 {
            return false;
        }
        let visible = RECT {
            left: whole.left.max(viewport.left),
            top: whole.top.max(viewport.top),
            right: whole.right.min(viewport.right),
            bottom: whole.bottom.min(viewport.bottom),
        };
        if visible.left >= visible.right || visible.top >= visible.bottom {
            return false;
        }
        let target = |b: &Bitmap| Target {
            size: b.1,
            shape: Shape::Image(0),
        };
        let span = |a: i32, b: i32, origin: i32, size: i32, n: u32| {
            let scale = n as f64 / size as f64;
            let from = (((a - origin) as f64 * scale).floor() as u32).min(n - 1);
            let to = (((b - origin) as f64 * scale).ceil() as u32).clamp(from + 1, n);
            (from, to - from)
        };
        let (sx, sw) = span(visible.left, visible.right, whole.left, w, self.source.0);
        let (sy, sh) = span(visible.top, visible.bottom, whole.top, h, self.source.1);
        let crop = [sx, sy, sw, sh];
        let req = Request {
            crop: Some(crop),
            size: limit_size(sw, sh, 3 * 1024 * 1024),
        };
        let needs_detail = refine
            && (w as u32 > preview.1 .0 + 1 || h as u32 > preview.1 .1 + 1)
            && (self.source.0 > preview.1 .0 + 1 || self.source.1 > preview.1 .1 + 1);
        let saved = SaveDC(dc);
        if saved == 0 {
            return false;
        }
        IntersectClipRect(dc, visible.left, visible.top, visible.right, visible.bottom);
        let detailed = self.crop.as_ref().filter(|(r, _)| *r == req);
        let painted = if let Some((_, bitmap)) = detailed {
            let at = |v: u32, s: u32, n: i32| (v as f64 * n as f64 / s as f64).round() as i32;
            let r = RECT {
                left: whole.left + at(sx, self.source.0, w),
                top: whole.top + at(sy, self.source.1, h),
                right: whole.left + at(sx + sw, self.source.0, w),
                bottom: whole.top + at(sy + sh, self.source.1, h),
            };
            bitmap.paint(dc, r, target(bitmap))
        } else {
            preview.paint(dc, whole, target(preview))
        };
        RestoreDC(dc, saved);
        if needs_detail && detailed.is_none() && self.failed_crop != Some(req) {
            self.start(hwnd, req);
        }
        painted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decoder_distinguishes_format_damage_and_limits() {
        let mut error = PhotoError::Codec;
        assert!(
            wic::decode_part(b"unrecognized format", None, None, &mut (0, 0), &mut error).is_none()
        );
        assert_eq!(error, PhotoError::Unsupported);
        assert!(wic::decode_part(
            b"\x89PNG\r\n\x1a\nbroken",
            None,
            None,
            &mut (0, 0),
            &mut error
        )
        .is_none());
        assert_eq!(error, PhotoError::Damaged);
        let path = std::env::temp_dir().join(format!("gallery-large-{}.bmp", std::process::id()));
        let f = std::fs::File::create_new(&path).unwrap();
        f.set_len(MAX_FILE + 1).unwrap();
        drop(f);
        let request = Request {
            size: (400, 400),
            crop: None,
        };
        let err = decode(path.to_str().unwrap(), request, None).err();
        std::fs::remove_file(path).unwrap();
        assert_eq!(
            err,
            Some((PhotoError::FileLimit(MAX_FILE + 1), MAX_FILE + 1))
        );
        assert_eq!(
            err.unwrap().0.detail(0, (0, 0)),
            format!("{} Б", MAX_FILE + 1)
        );
    }
    #[test]
    fn detail_is_a_true_pixel_crop() {
        let bytes = include_bytes!("../../fixtures/archive-original.png");
        let full = wic::decode(bytes, None).unwrap();
        let mut source = (0, 0);
        let target = Target {
            size: (52, 31),
            shape: Shape::Image(0),
        };
        let crop = wic::decode_part(
            bytes,
            Some(target),
            Some([61, 30, 52, 31]),
            &mut source,
            &mut PhotoError::Codec,
        )
        .unwrap();
        assert_eq!(source, (full.w, full.h));
        assert_eq!((crop.w, crop.h), (52, 31));
        for row in 0..31usize {
            let i = ((30 + row) * full.w as usize + 61) * 4;
            assert_eq!(
                &crop.bgra[row * 208..(row + 1) * 208],
                &full.bgra[i..i + 208]
            );
        }
        assert!(wic::decode_part(
            bytes,
            Some(target),
            Some([383, 14, 52, 31]),
            &mut source,
            &mut PhotoError::Codec
        )
        .is_none());
        for (w, h) in [(8192, 8192), (3840, 2160), (900, 8192), (300, 150)] {
            let (w, h) = limit_size(w, h, 3 * 1024 * 1024);
            assert!(w * h <= 3 * 1024 * 1024 && w.max(h) <= 4096);
        }
    }
}
