//! Profile-local copy-on-write storage. Publish immutable, DPAPI-bound pages
//! before replacing the one encrypted index. Neither message IDs nor content
//! fingerprints appear in filenames. Only the single profile worker writes.
use super::*;
use std::collections::{HashMap, HashSet};

const MAGIC: &[u8] = b"HADAL-AUX3\r\n";
const ENTRY: usize = 1 + 16 + 32 + 4 + 4;
pub(crate) const IMAGE_THRESHOLD: usize = 16 * 1024;
pub(crate) const IMAGE_FIELDS: [(&str, &str); 4] = [
    ("media", "preview"),
    ("media", "fallback"),
    ("article", "preview"),
    ("article", "fallback"),
];
const MAX_ENTRIES: usize = 8192 + 16384 + 48 + 4 + AUX_MAX_BYTES / IMAGE_THRESHOLD;
const EXTRA: usize = 65536;
const INDEX_LIMIT: usize = MAX_ENTRIES * ENTRY + EXTRA + MAGIC.len();

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum Kind {
    Preferences,
    Rows,
    Candidates,
    Order,
    Files,
    Chat,
    Image,
    ChatHeaders,
}
use Kind::*;
pub(crate) type Digest = [u8; 32];

#[derive(Copy, Clone, PartialEq, Eq)]
struct Page {
    kind: Kind,
    id: u128,
    hash: Digest,
    len: u32,
    disk: u32,
}

impl Page {
    fn encode(&self, out: &mut Vec<u8>) {
        out.push(self.kind as u8);
        out.extend(self.id.to_le_bytes());
        out.extend(self.hash);
        out.extend(self.len.to_le_bytes());
        out.extend(self.disk.to_le_bytes());
    }
    fn decode(b: &[u8]) -> Result<Self> {
        // Called only for a complete fixed-size record inside a protected index.
        let kind = *[
            Preferences,
            Rows,
            Candidates,
            Order,
            Files,
            Chat,
            Image,
            ChatHeaders,
        ]
        .get(b[0] as usize)
        .ok_or(PROFILE_ERROR)?;
        let p = Page {
            kind,
            id: u128::from_le_bytes(b[1..17].try_into().unwrap()),
            hash: b[17..49].try_into().unwrap(),
            len: u32::from_le_bytes(b[49..53].try_into().unwrap()),
            disk: u32::from_le_bytes(b[53..57].try_into().unwrap()),
        };
        if p.len == 0 || p.disk == 0 || p.disk as usize > p.len as usize + EXTRA {
            return Err(PROFILE_ERROR.into());
        }
        Ok(p)
    }
}

fn directory(path: &Path, create: bool) -> Result<PathBuf> {
    let stem = path
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_suffix(".aux-v3.dpapi"))
        .ok_or(UNSAFE_PATH)?;
    folder(path.with_file_name(format!("{stem}.aux-pages")), create)
}
fn file(dir: &Path, id: u128) -> PathBuf {
    dir.join(format!("{id:032x}.page.dpapi"))
}
fn binding(base: &str, id: u128) -> String {
    format!("{base}/pages-v3/{id:032x}")
}

/// None is the valid migration intermediate: the original envelope was renamed
/// but power was lost before the first index replacement.
fn index(loc: &AuxLocation) -> Result<Option<Vec<Page>>> {
    if !loc.paged_exists {
        return Ok(None);
    }
    let mut f = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&loc.paged)
        .map_err(|_| PROFILE_ERROR)?;
    let m = f.metadata().map_err(|_| PROFILE_ERROR)?;
    if !m.is_file() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(PROFILE_ERROR.into());
    }
    let mut magic = [0; MAGIC.len()];
    f.read_exact(&mut magic).map_err(|_| PROFILE_ERROR)?;
    if magic != MAGIC {
        return Ok(None);
    }
    if m.len() > INDEX_LIMIT as u64 {
        return Err(PROFILE_ERROR.into());
    }
    let mut b = Vec::new();
    f.take(INDEX_LIMIT as u64 + 1)
        .read_to_end(&mut b)
        .map_err(|_| PROFILE_ERROR)?;
    if b.len() > INDEX_LIMIT {
        return Err(PROFILE_ERROR.into());
    }
    let plain = dpapi(&b, &format!("{}/index-v3", loc.context), false)?;
    let bytes = plain.bytes();
    if bytes.is_empty() || bytes.len() % ENTRY != 0 || bytes.len() / ENTRY > MAX_ENTRIES {
        return Err(PROFILE_ERROR.into());
    }
    let mut total = 0usize;
    bytes
        .chunks_exact(ENTRY)
        .map(|b| {
            let p = Page::decode(b)?;
            total = total
                .checked_add(p.len as usize)
                .filter(|n| *n <= AUX_MAX_BYTES)
                .ok_or(PROFILE_ERROR)?;
            Ok(p)
        })
        .collect::<Result<Vec<_>>>()
        .map(Some)
}

fn publish_index(loc: &AuxLocation, pages: &[Page]) -> Result<()> {
    let mut bytes = Vec::with_capacity(pages.len() * ENTRY);
    for p in pages {
        p.encode(&mut bytes);
    }
    let out = dpapi(&bytes, &format!("{}/index-v3", loc.context), true);
    wipe(&mut bytes);
    let sealed = out?;
    if sealed.bytes().len() + MAGIC.len() > INDEX_LIMIT {
        return Err(IO_ERROR.into());
    }
    let source = if loc.legacy_exists {
        Some(&loc.legacy)
    } else if loc.current_exists {
        Some(&loc.current)
    } else {
        None
    };
    if let Some(old) = source {
        if !publish_move(old, &loc.paged, MOVEFILE_WRITE_THROUGH) {
            return Err(IO_ERROR.into());
        }
    }
    publish_with(&loc.paged, |f| {
        f.write_all(MAGIC)?;
        f.write_all(sealed.bytes())
    })
}

pub(super) fn digest(bytes: &[u8]) -> Result<Digest> {
    let mut out = [0; 32];
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            null(),
            0,
            bytes.as_ptr(),
            bytes.len() as u32,
            out.as_mut_ptr(),
            32,
        )
    };
    if status < 0 {
        return Err(IO_ERROR.into());
    }
    Ok(out)
}

pub(crate) struct Pages<'a> {
    dir: &'a Path,
    base: &'a str,
    known: HashMap<Digest, Page>,
    next: Vec<Page>,
    created: Vec<u128>,
    total: usize,
    buf: Vec<u8>,
}
impl Drop for Pages<'_> {
    fn drop(&mut self) {
        wipe(&mut self.buf);
        for id in self.created.drain(..) {
            let _ = fs::remove_file(file(self.dir, id));
        }
    }
}
impl Pages<'_> {
    pub(crate) fn json(&mut self, kind: Kind, value: &Value) -> Result<()> {
        self.push(kind, None, |buf| {
            serde_json::to_writer(buf, value).map_err(std::io::Error::other)
        })
        .map(|_| ())
    }

    /// The optional hint is only supplied for the same immutable records. A
    /// failed generation or a missing file always falls back to fresh encoding.
    pub(crate) fn push(
        &mut self,
        kind: Kind,
        hint: Option<Digest>,
        encode: impl FnOnce(&mut Vec<u8>) -> std::io::Result<()>,
    ) -> Result<Digest> {
        let mut page = hint.and_then(|key| self.known.get(&key).copied());
        if page.is_none() {
            encode(&mut self.buf).map_err(|_| IO_ERROR)?;
            let n = self.buf.len();
            if n == 0 || n > AUX_MAX_BYTES - self.total {
                return Err(IO_ERROR.into());
            }
            let hash = digest(&self.buf)?;
            page = self.known.get(&hash).copied();
            if page.is_none() {
                let mut bytes = [0; 16];
                random(&mut bytes)?;
                let id = u128::from_le_bytes(bytes);
                let sealed = dpapi(&self.buf, &binding(self.base, id), true)?;
                let disk = sealed.bytes().len();
                if disk > n + EXTRA {
                    return Err(IO_ERROR.into());
                }
                publish(&file(self.dir, id), sealed.bytes())?;
                self.created.push(id);
                let p = Page {
                    kind,
                    id,
                    hash,
                    len: n as u32,
                    disk: disk as u32,
                };
                self.known.insert(hash, p);
                page = Some(p);
            }
            wipe(&mut self.buf);
            self.buf.clear();
        }
        let mut page = page.ok_or(IO_ERROR)?;
        self.total += page.len as usize;
        if self.total > AUX_MAX_BYTES || self.next.len() >= MAX_ENTRIES {
            return Err(IO_ERROR.into());
        }
        page.kind = kind;
        self.next.push(page);
        Ok(page.hash)
    }
}

pub(crate) fn write(
    p: &Profile,
    me: i64,
    emit: impl FnOnce(&mut Pages<'_>) -> Result<()>,
) -> Result<()> {
    let loc = aux_location(p, me)?;
    let old = index(&loc)?.unwrap_or_default();
    let dir = directory(&loc.paged, true)?;
    let _locks = crate::update_winfile::lock_dirs(&dir)?;
    let mut disk = HashMap::new();
    for e in fs::read_dir(&dir).map_err(|_| IO_ERROR)? {
        let e = e.map_err(|_| IO_ERROR)?;
        let name = e.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|s| s.strip_suffix(".page.dpapi"))
            .filter(|s| valid_id(s))
        else {
            continue;
        };
        let m = e.metadata().map_err(|_| IO_ERROR)?;
        if !m.is_file() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(UNSAFE_PATH.into());
        }
        disk.insert(u128::from_str_radix(id, 16).map_err(|_| IO_ERROR)?, m.len());
    }
    let known = old
        .iter()
        .filter(|p| disk.get(&p.id) == Some(&(p.disk as u64)))
        .map(|p| (p.hash, *p))
        .collect();
    let mut pages = Pages {
        dir: &dir,
        base: &loc.context,
        known,
        next: Vec::new(),
        created: Vec::new(),
        total: 0,
        buf: Vec::new(),
    };
    emit(&mut pages)?;
    if pages.next.is_empty() {
        return Err(IO_ERROR.into());
    }
    if pages.next != old {
        publish_index(&loc, &pages.next)?;
    }
    // Committed. Keep the new generation even if cleanup has to be retried.
    pages.created.clear();
    let live = pages.next.iter().map(|p| p.id).collect::<HashSet<_>>();
    for id in disk.into_keys().filter(|id| !live.contains(id)) {
        match fs::remove_file(file(&dir, id)) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(_) => return Err(IO_ERROR.into()),
        }
    }
    Ok(())
}

fn read_page(dir: &Path, ctx: &str, page: Page) -> Result<ProtectedBuffer> {
    let bytes = read_small(&file(dir, page.id), page.disk as usize)?;
    if bytes.len() != page.disk as usize {
        return Err(PROFILE_ERROR.into());
    }
    let plain = dpapi(&bytes, &binding(ctx, page.id), false)?;
    if plain.bytes().len() != page.len as usize || digest(plain.bytes())? != page.hash {
        return Err(PROFILE_ERROR.into());
    }
    Ok(plain)
}

pub(super) fn read(loc: &AuxLocation) -> Result<Value> {
    let Some(pages) = index(loc)? else {
        return aux_stream::read_file(&loc.paged, &loc.context);
    };
    let dir = directory(&loc.paged, false)?;
    let _locks = crate::update_winfile::lock_dirs(&dir)?;
    let (mut prefs, mut files, mut order, mut headers) = (None, None, None, None);
    let (mut rows, mut candidates, mut chats) = (Vec::new(), Vec::new(), Vec::new());
    let mut counts = HashMap::<u128, usize>::new();
    for p in pages.iter().filter(|p| p.kind == Image) {
        *counts.entry(p.id).or_default() += 1;
    }
    let mut shared = HashMap::<u128, String>::new();
    let mut pages = pages.into_iter();
    while let Some(page) = pages.next() {
        let plain = read_page(&dir, &loc.context, page)?;
        let mut value: Value = serde_json::from_slice(plain.bytes()).map_err(|_| PROFILE_ERROR)?;
        match page.kind {
            Preferences if prefs.is_none() && value.is_object() => prefs = Some(value),
            Files if files.is_none() && value.is_object() => files = Some(value),
            Order if order.is_none() && value.is_array() => order = Some(value),
            ChatHeaders if headers.is_none() && value.is_array() => headers = Some(value),
            Rows | Candidates => {
                let items = value.as_array_mut().ok_or(PROFILE_ERROR)?;
                for item in items.iter_mut() {
                    let row = if page.kind == Rows {
                        item
                    } else {
                        item.get_mut("data").ok_or(PROFILE_ERROR)?
                    };
                    if row.is_object() {
                        continue;
                    }
                    let wrapper = row
                        .as_array_mut()
                        .filter(|v| v.len() == 2)
                        .ok_or(PROFILE_ERROR)?;
                    let mask = wrapper[0]
                        .as_u64()
                        .filter(|n| (1..=15).contains(n))
                        .ok_or(PROFILE_ERROR)?;
                    let mut face = wrapper[1].take();
                    for (i, (field, name)) in IMAGE_FIELDS.into_iter().enumerate() {
                        if mask & (1 << i) == 0 {
                            continue;
                        }
                        let img = pages
                            .next()
                            .filter(|p| {
                                p.kind == Image
                                    && (IMAGE_THRESHOLD..=crate::archive_data::MAX_IMAGE_BYTES)
                                        .contains(&(p.len as usize))
                            })
                            .ok_or(PROFILE_ERROR)?;
                        let left = counts.get_mut(&img.id).ok_or(PROFILE_ERROR)?;
                        *left -= 1;
                        let data = if let Some(text) = shared.get(&img.id) {
                            if *left == 0 {
                                shared.remove(&img.id).ok_or(PROFILE_ERROR)?
                            } else {
                                text.clone()
                            }
                        } else {
                            let bytes = read_page(&dir, &loc.context, img)?;
                            let text = crate::calls_data::b64_encode(bytes.bytes());
                            if *left > 0 {
                                shared.insert(img.id, text.clone());
                            }
                            text
                        };
                        let obj = face
                            .get_mut(field)
                            .and_then(Value::as_object_mut)
                            .ok_or(PROFILE_ERROR)?;
                        obj.insert(name.into(), Value::String(data));
                    }
                    *row = face;
                }
                if page.kind == Rows {
                    rows.append(items)
                } else {
                    candidates.append(items)
                }
            }
            Chat if value.is_array() => chats.push(value),
            _ => return Err(PROFILE_ERROR.into()),
        }
    }
    let mut prefs = prefs.ok_or(PROFILE_ERROR)?;
    let mut files = files.ok_or(PROFILE_ERROR)?;
    let order = order.ok_or(PROFILE_ERROR)?;
    let order = order.as_array().ok_or(PROFILE_ERROR)?;
    if order.len() != candidates.len() {
        return Err(PROFILE_ERROR.into());
    }
    for (candidate, n) in candidates.iter_mut().zip(order) {
        if !candidate.is_object() || !n.is_u64() {
            return Err(PROFILE_ERROR.into());
        }
        candidate["order"] = n.clone();
    }
    prefs["rows"] = Value::Array(rows);
    prefs["candidates"] = Value::Array(candidates);
    let mut headers = headers.ok_or(PROFILE_ERROR)?;
    let (sync, metadata) = headers
        .as_array_mut()
        .and_then(|v| v.split_first_mut())
        .ok_or(PROFILE_ERROR)?;
    if metadata.len() != chats.len() {
        return Err(PROFILE_ERROR.into());
    }
    for (chat, header) in chats.iter_mut().zip(metadata) {
        let slot = header
            .get_mut(4)
            .filter(|v| v.is_null())
            .ok_or(PROFILE_ERROR)?;
        *slot = chat.take();
        *chat = header.take();
    }
    files["cache"] = Value::Array(chats);
    files["last_sync"] = sync.take();
    let mut out = json!({});
    out["dev_archive"] = prefs;
    out["file_tools"] = files;
    Ok(out)
}
