// SPDX-License-Identifier: MIT
//! Clipboard history model and its compact on-disk format.
//!
//! File: `%LOCALAPPDATA%\LBF\clip\history.lbfclip` — magic `LBFC`, version, then
//! records (kind, pinned, id, time, payload). Images are stored as deflated CF_DIB.
//! Written atomically (temp file + rename).

use std::io::{self, Read, Write};
use std::path::Path;

const MAGIC: &[u8; 4] = b"LBFC";
const VERSION: u32 = 1;
/// Images bigger than this (raw DIB) are not kept.
pub const MAX_IMAGE_BYTES: usize = 64 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    Text(String),
    Files(Vec<String>),
    /// Raw `CF_DIB` bytes (BITMAPINFOHEADER + pixels).
    Image {
        width: u32,
        height: u32,
        dib: Vec<u8>,
    },
}

impl Content {
    /// Width/height from a CF_DIB header.
    pub fn image_from_dib(dib: Vec<u8>) -> Option<Content> {
        if dib.len() < 40 || dib.len() > MAX_IMAGE_BYTES {
            return None;
        }
        let w = i32::from_le_bytes([dib[4], dib[5], dib[6], dib[7]]).unsigned_abs();
        let h = i32::from_le_bytes([dib[8], dib[9], dib[10], dib[11]]).unsigned_abs();
        Some(Content::Image { width: w, height: h, dib })
    }

    /// Text used for searching.
    pub fn search_text(&self) -> String {
        match self {
            Content::Text(t) => t.clone(),
            Content::Files(f) => f.join(" "),
            Content::Image { width, height, .. } => format!("image {width}x{height}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: u64,
    /// Unix seconds of the last copy.
    pub time: u64,
    pub pinned: bool,
    pub content: Content,
}

/// Newest-first history with de-duplication and limits.
#[derive(Debug, Default)]
pub struct History {
    pub items: Vec<Item>,
    next_id: u64,
}

impl History {
    /// Adds `content` at the top. An identical existing entry is moved up instead
    /// (keeping its pin). Returns false if the content was empty.
    pub fn add(&mut self, content: Content, now: u64, max_items: usize, max_images: usize) -> bool {
        if matches!(&content, Content::Text(t) if t.trim().is_empty()) || matches!(&content, Content::Files(f) if f.is_empty()) {
            return false;
        }
        let pinned = match self.items.iter().position(|i| i.content == content) {
            Some(pos) => self.items.remove(pos).pinned,
            None => false,
        };
        self.next_id += 1;
        self.items.insert(0, Item { id: self.next_id, time: now, pinned, content });
        self.trim(max_items, max_images);
        true
    }

    fn trim(&mut self, max_items: usize, max_images: usize) {
        let mut images = 0usize;
        let mut kept = 0usize;
        self.items.retain(|i| {
            if i.pinned {
                return true;
            }
            if matches!(i.content, Content::Image { .. }) {
                images += 1;
                if images > max_images {
                    return false;
                }
            }
            kept += 1;
            kept <= max_items
        });
    }

    /// Moves an item to the top (after it was pasted again).
    pub fn touch(&mut self, id: u64, now: u64) {
        if let Some(pos) = self.items.iter().position(|i| i.id == id) {
            let mut it = self.items.remove(pos);
            it.time = now;
            self.items.insert(0, it);
        }
    }

    pub fn remove(&mut self, id: u64) {
        self.items.retain(|i| i.id != id);
    }

    pub fn toggle_pin(&mut self, id: u64) {
        if let Some(i) = self.items.iter_mut().find(|i| i.id == id) {
            i.pinned = !i.pinned;
        }
    }

    pub fn clear_unpinned(&mut self) {
        self.items.retain(|i| i.pinned);
    }

    pub fn get(&self, id: u64) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    // ---- persistence -------------------------------------------------------

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut buf = Vec::new();
        buf.extend_from_slice(MAGIC);
        buf.extend_from_slice(&VERSION.to_le_bytes());
        for it in &self.items {
            let kind = match it.content {
                Content::Text(_) => 0u8,
                Content::Files(_) => 1,
                Content::Image { .. } => 2,
            };
            buf.push(kind);
            buf.push(it.pinned as u8);
            buf.extend_from_slice(&it.id.to_le_bytes());
            buf.extend_from_slice(&it.time.to_le_bytes());
            match &it.content {
                Content::Text(t) => put_bytes(&mut buf, t.as_bytes()),
                Content::Files(f) => {
                    buf.extend_from_slice(&(f.len() as u32).to_le_bytes());
                    for s in f {
                        put_bytes(&mut buf, s.as_bytes());
                    }
                }
                Content::Image { width, height, dib } => {
                    buf.extend_from_slice(&width.to_le_bytes());
                    buf.extend_from_slice(&height.to_le_bytes());
                    buf.extend_from_slice(&(dib.len() as u32).to_le_bytes());
                    put_bytes(&mut buf, &miniz_oxide::deflate::compress_to_vec(dib, 3));
                }
            }
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        std::fs::File::create(&tmp)?.write_all(&buf)?;
        std::fs::rename(tmp, path)
    }

    pub fn load(path: &Path) -> History {
        let mut data = Vec::new();
        let ok = std::fs::File::open(path).and_then(|mut f| f.read_to_end(&mut data)).is_ok();
        if !ok || data.len() < 8 || &data[..4] != MAGIC {
            return History::default();
        }
        let mut r = Reader { d: &data, p: 8 };
        let mut items = Vec::new();
        while r.p < data.len() {
            match r.item() {
                Some(i) => items.push(i),
                None => break, // truncated tail: keep what we could read
            }
        }
        let next_id = items.iter().map(|i| i.id).max().unwrap_or(0);
        History { items, next_id }
    }
}

fn put_bytes(buf: &mut Vec<u8>, b: &[u8]) {
    buf.extend_from_slice(&(b.len() as u32).to_le_bytes());
    buf.extend_from_slice(b);
}

struct Reader<'a> {
    d: &'a [u8],
    p: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let s = self.d.get(self.p..self.p.checked_add(n)?)?;
        self.p += n;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&mut self) -> Option<u64> {
        self.take(8).map(|b| u64::from_le_bytes(b.try_into().unwrap_or_default()))
    }
    fn bytes(&mut self) -> Option<Vec<u8>> {
        let n = self.u32()? as usize;
        self.take(n).map(<[u8]>::to_vec)
    }
    fn item(&mut self) -> Option<Item> {
        let kind = self.u8()?;
        let pinned = self.u8()? != 0;
        let id = self.u64()?;
        let time = self.u64()?;
        let content = match kind {
            0 => Content::Text(String::from_utf8(self.bytes()?).ok()?),
            1 => {
                let n = self.u32()? as usize;
                let mut v = Vec::with_capacity(n.min(4096));
                for _ in 0..n {
                    v.push(String::from_utf8(self.bytes()?).ok()?);
                }
                Content::Files(v)
            }
            2 => {
                let width = self.u32()?;
                let height = self.u32()?;
                let raw_len = self.u32()? as usize;
                let comp = self.bytes()?;
                let dib = miniz_oxide::inflate::decompress_to_vec_with_limit(&comp, raw_len.min(MAX_IMAGE_BYTES)).ok()?;
                Content::Image { width, height, dib }
            }
            _ => return None,
        };
        Some(Item { id, time, pinned, content })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Content {
        Content::Text(s.into())
    }

    #[test]
    fn dedupe_moves_to_top_and_keeps_pin() {
        let mut h = History::default();
        h.add(text("a"), 1, 100, 10);
        h.add(text("b"), 2, 100, 10);
        let a = h.items[1].id;
        h.toggle_pin(a);
        h.add(text("a"), 3, 100, 10);
        assert_eq!(h.items.len(), 2);
        assert_eq!(h.items[0].content, text("a"));
        assert!(h.items[0].pinned);
        assert!(!h.add(text("   "), 4, 100, 10));
    }

    #[test]
    fn limits_spare_pinned() {
        let mut h = History::default();
        h.add(text("keep"), 0, 3, 10);
        let id = h.items[0].id;
        h.toggle_pin(id);
        for i in 0..10 {
            h.add(text(&i.to_string()), i, 3, 10);
        }
        assert_eq!(h.items.len(), 4);
        assert!(h.items.iter().any(|i| i.content == text("keep")));
    }

    #[test]
    fn roundtrip_all_kinds() {
        let mut h = History::default();
        h.add(text("سلام دنیا"), 1, 100, 10);
        h.add(Content::Files(vec![r"C:\a b\x.txt".into(), r"D:\y".into()]), 2, 100, 10);
        let mut dib = vec![0u8; 40 + 16];
        dib[4] = 2;
        dib[8] = 2;
        h.add(Content::image_from_dib(dib).unwrap(), 3, 100, 10);
        h.toggle_pin(h.items[1].id);
        let path = std::env::temp_dir().join(format!("lbfclip-test-{}.lbfclip", std::process::id()));
        h.save(&path).unwrap();
        let back = History::load(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(back.items, h.items);
    }

    #[test]
    fn corrupt_file_is_tolerated() {
        let path = std::env::temp_dir().join(format!("lbfclip-bad-{}.lbfclip", std::process::id()));
        std::fs::write(&path, b"LBFC\x01\x00\x00\x00\x00\x01\x02").unwrap();
        assert!(History::load(&path).items.is_empty());
        let _ = std::fs::remove_file(&path);
    }
}

#[cfg(test)]
mod seed {
    use super::*;

    /// Writes a sample history for UI checks: `LBF_CLIP_SEED=<path> cargo test seed -- --ignored`.
    #[test]
    #[ignore]
    fn write_sample_history() {
        let path = std::path::PathBuf::from(std::env::var("LBF_CLIP_SEED").expect("LBF_CLIP_SEED"));
        let mut h = History::default();
        // A 160×100 24-bit bottom-up DIB with a gradient.
        let (w, hgt) = (160u32, 100u32);
        let stride = (w * 3).div_ceil(4) * 4;
        let mut dib = Vec::new();
        for v in [40u32, w, hgt, 1 | (24 << 16), 0, stride * hgt, 2835, 2835, 0, 0] {
            dib.extend_from_slice(&v.to_le_bytes());
        }
        for y in 0..hgt {
            for x in 0..w {
                dib.extend_from_slice(&[(x * 255 / w) as u8, (y * 255 / hgt) as u8, 160]);
            }
            dib.resize(40 + ((y + 1) * stride) as usize, 0);
        }
        let now = 1_766_500_000;
        h.add(Content::Files(vec![r"C:\Reports\Q4 summary.pdf".into(), r"C:\Reports\budget.xlsx".into()]), now - 7200, 100, 10);
        h.add(Content::image_from_dib(dib).unwrap(), now - 3600, 100, 10);
        h.add(Content::Text(r#"{"name":"LBF Clip","version":"0.2","features":["snippets","transforms"]}"#.into()), now - 600, 100, 10);
        h.add(Content::Text("جلسهٔ هفتهٔ بعد سه‌شنبه ساعت ۱۰ در دفتر شیراز است.\nلطفاً گزارش را بفرستید.".into()), now - 120, 100, 10);
        h.add(Content::Text("  the quick brown fox\n  jumps over the lazy dog  ".into()), now - 30, 100, 10);
        h.save(&path).unwrap();
    }
}
