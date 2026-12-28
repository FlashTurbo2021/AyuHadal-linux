//! Group small records at stable key boundaries. A front eviction or a new
//! chat therefore does not shift every subsequent page. Large pictures are
//! stored once as binary pages, separate from captions and recency data.
use super::{ArchiveSnapshot, Record};
use crate::profiles::aux_pages::{Digest, Kind, Pages};
use serde_json::json;
use std::collections::{hash_map::DefaultHasher, HashMap};
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::sync::{Arc, Weak};

const LARGE: usize = 48 * 1024;
const TARGET: usize = 96 * 1024;

struct Group {
    records: Vec<Weak<Record>>,
    kind: Kind,
    hash: Digest,
    images: Vec<Digest>,
}

#[derive(Default)]
pub(crate) struct PageCache(HashMap<usize, Group>);

impl PageCache {
    fn append<'a>(
        &self,
        next: &mut Self,
        pages: &mut Pages<'_>,
        kind: Kind,
        records: impl Iterator<Item = &'a Arc<Record>>,
    ) -> Result<(), String> {
        let mut iter = records.peekable();
        let mut group = Vec::new();
        while let Some(first) = iter.next() {
            group.clear();
            group.push(first);
            let mut size = first.page_weight();
            while size < TARGET && group.len() < 128 {
                let last = group.last().unwrap();
                if last.page_weight() >= LARGE {
                    break;
                }
                let mut h = DefaultHasher::new();
                last.key.hash(&mut h);
                if h.finish() & 31 == 0 {
                    break;
                }
                let Some(row) = iter.next_if(|r| r.page_weight() < LARGE) else {
                    break;
                };
                group.push(row);
                size += row.page_weight();
            }
            // Weak references prevent address reuse without retaining any
            // message data. The digest is accepted only for an exact match.
            let key = Arc::as_ptr(first) as usize;
            let old = self.0.get(&key).filter(|g| {
                g.kind == kind
                    && g.records.len() == group.len()
                    && g.records
                        .iter()
                        .zip(&group)
                        .all(|(a, b)| a.as_ptr() == Arc::as_ptr(b))
            });
            let hash = pages.push(kind, old.map(|g| g.hash), |out| {
                out.push(b'[');
                for (i, row) in group.iter().enumerate() {
                    if i != 0 {
                        out.push(b',')
                    }
                    if kind == Kind::Candidates {
                        write!(
                            out,
                            "{{\"chat\":{},\"id\":{},\"data\":",
                            row.key.0, row.key.1
                        )?;
                    }
                    row.write_page_json(out)?;
                    if kind == Kind::Candidates {
                        out.push(b'}')
                    }
                }
                out.push(b']');
                Ok(())
            })?;
            let mut images = Vec::new();
            for bytes in group.iter().flat_map(|row| row.page_images()).flatten() {
                let hint = old.and_then(|g| g.images.get(images.len())).copied();
                images.push(pages.push(Kind::Image, hint, |out| {
                    out.extend_from_slice(bytes);
                    Ok(())
                })?);
            }
            next.0.insert(
                key,
                Group {
                    records: group.iter().map(|r| Arc::downgrade(r)).collect(),
                    kind,
                    hash,
                    images,
                },
            );
        }
        Ok(())
    }
}

impl ArchiveSnapshot {
    pub(crate) fn write_pages(
        &self,
        pages: &mut Pages<'_>,
        cache: &mut PageCache,
    ) -> Result<(), String> {
        let mut prefs = self.scope.packet();
        prefs["deleted"] = json!(self.deleted);
        prefs["edited"] = json!(self.edited);
        pages.json(Kind::Preferences, &prefs)?;
        let mut next = PageCache::default();
        cache.append(&mut next, pages, Kind::Rows, self.rows.iter())?;
        cache.append(
            &mut next,
            pages,
            Kind::Candidates,
            self.candidates.iter().map(|(_, _, r)| r),
        )?;
        pages.push(Kind::Order, None, |out| {
            out.push(b'[');
            for (i, (_, n, _)) in self.candidates.iter().enumerate() {
                if i != 0 {
                    out.push(b',')
                }
                write!(out, "{n}")?;
            }
            out.push(b']');
            Ok(())
        })?;
        *cache = next;
        Ok(())
    }
}
