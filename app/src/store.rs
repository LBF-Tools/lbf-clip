// SPDX-License-Identifier: MIT
//! Clipboard history model and its compact on-disk format.
//!
//! File: `%LOCALAPPDATA%\LBF\clip\history.lbfclip` — magic `LBFC`, version, then
//! records (kind, pinned, id, time, payload). Images are stored as deflated CF_DIB.
//! Written atomically (temp file + rename).
//!
//! Version 2 is version 1 with everything after the version number encrypted with the Windows account (`lbf_win::protect`).
//! Portable copies stay with version 1, because only the same account on the same PC can read version 2.

use lbf_win::protect::{self, OpenError};
use std::borrow::Cow;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 4] = b"LBFC";
const VERSION: u32 = 1;
const VERSION_SEALED: u32 = 2;
const PURPOSE: &str = "LBF Clip history";
/// Images bigger than this (raw DIB) are not kept.
pub const MAX_IMAGE_BYTES: usize = 64 << 20;
/// Longer texts are not kept: the whole history is in memory and written after each copy.
pub const MAX_TEXT_BYTES: usize = 16 << 20;
/// Only the start of a very long text is searched, or each key typed would take a noticeable time.
const SEARCHED_BYTES: usize = 200_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    Text(String),
    Files(Vec<String>),
    /// `CF_DIB` (BITMAPINFOHEADER + pixels), kept deflated: a screenshot of a 4K screen takes 33 MB otherwise.
    Image {
        width: u32,
        height: u32,
        raw_len: u32,
        packed: Vec<u8>,
    },
}

/// Where the pixels of a CF_DIB are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DibLayout {
    pub width: i32,
    pub height: i32,
    /// Start and end of the pixels.
    pub start: usize,
    pub end: usize,
}

/// Reads a CF_DIB header. None when the picture is damaged or shorter than its header says: Windows would read memory
/// that is not ours when drawing it.
pub fn dib_layout(dib: &[u8]) -> Option<DibLayout> {
    let u32_at = |o: usize| dib.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let header = u32_at(0)? as usize;
    let (width, height) = (u32_at(4)? as i32, (u32_at(8)? as i32).checked_abs()?);
    let bits = u16::from_le_bytes([*dib.get(14)?, *dib.get(15)?]) as usize;
    let (compression, image_size, used) = (u32_at(16)?, u32_at(20)? as usize, u32_at(32)? as usize);
    if header < 40 || width <= 0 || height <= 0 || !matches!(bits, 1 | 4 | 8 | 16 | 24 | 32) || used > 256 {
        return None;
    }
    let masks = match compression {
        3 if header == 40 => 12,
        6 if header == 40 => 16,
        _ => 0,
    };
    let palette = if used > 0 {
        used * 4
    } else if bits <= 8 {
        (1 << bits) * 4
    } else {
        0
    };
    let start = header.checked_add(masks + palette)?;
    let size = match compression {
        0 | 3 | 6 => (width as usize * bits).div_ceil(32).checked_mul(4)?.checked_mul(height as usize)?,
        _ if image_size > 0 => image_size,
        _ => return None,
    };
    let end = start.checked_add(size)?;
    (end <= dib.len()).then_some(DibLayout { width, height, start, end })
}

impl Content {
    /// None for texts that are too long to keep.
    pub fn text(t: String) -> Option<Content> {
        (t.len() <= MAX_TEXT_BYTES).then_some(Content::Text(t))
    }

    /// A picture from the clipboard; None when it is damaged or too large.
    pub fn image_from_dib(dib: &[u8]) -> Option<Content> {
        let l = dib_layout(dib)?;
        if l.end > MAX_IMAGE_BYTES {
            return None;
        }
        // Without what follows the pixels (memory blocks are rounded up), so that the same picture is recognised again.
        let packed = miniz_oxide::deflate::compress_to_vec(&dib[..l.end], 3);
        Some(Content::Image { width: l.width as u32, height: l.height as u32, raw_len: l.end as u32, packed })
    }

    /// The CF_DIB of a picture.
    pub fn dib(&self) -> Option<Vec<u8>> {
        match self {
            Content::Image { raw_len, packed, .. } => miniz_oxide::inflate::decompress_to_vec_with_limit(packed, (*raw_len as usize).min(MAX_IMAGE_BYTES)).ok(),
            _ => None,
        }
    }

    /// Text used for searching.
    pub fn search_text(&self) -> Cow<'_, str> {
        match self {
            Content::Text(t) => Cow::Borrowed(&t[..t.floor_char_boundary(SEARCHED_BYTES)]),
            Content::Files(f) => Cow::Owned(f.join(" ")),
            Content::Image { width, height, .. } => Cow::Owned(format!("image {width}x{height}")),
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
    /// The file is not encrypted although it should be: save it soon.
    pub plain: bool,
    /// The file belongs to another account or PC, or is damaged beyond reading. It is kept as `….broken`.
    pub locked: bool,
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

    pub fn trim(&mut self, max_items: usize, max_images: usize) {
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

    /// With `seal`, encrypted with the Windows account.
    pub fn save(&mut self, path: &Path, seal: bool) -> io::Result<()> {
        let mut buf = Vec::new();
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
                Content::Image { width, height, raw_len, packed } => {
                    buf.extend_from_slice(&width.to_le_bytes());
                    buf.extend_from_slice(&height.to_le_bytes());
                    buf.extend_from_slice(&raw_len.to_le_bytes());
                    put_bytes(&mut buf, packed);
                }
            }
        }
        write_file(path, buf, seal)?;
        self.plain = false;
        Ok(())
    }

    /// Reads the history. A missing file is an empty history; a file that cannot be read (in use, no access) is an error, so
    /// that it is not replaced by an empty one. A damaged file gives what can still be read, and is kept as `….broken`.
    /// With `seal`, files of older versions that are not encrypted are reported as `plain`, and the kept copy is encrypted.
    pub fn load(path: &Path, seal: bool) -> io::Result<History> {
        let data = match std::fs::read(path) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(History::default()),
            Err(e) => return Err(e),
        };
        let mut items = Vec::new();
        let broken = broken_copy(path);
        if seal
            && let Ok(b) = std::fs::read(&broken)
            && version(&b) != Some(VERSION_SEALED)
        {
            // A copy from a time when nothing was encrypted.
            let _ = write_file(&broken, b.get(8..).unwrap_or(&b).to_vec(), true);
        }
        let (records, mut damaged) = match version(&data) {
            Some(VERSION) => (Cow::Borrowed(&data[8..]), false),
            Some(VERSION_SEALED) => match protect::open(PURPOSE, &data[8..]) {
                Ok(d) => (Cow::Owned(d), false),
                Err(OpenError::NotOurs) => {
                    std::fs::write(&broken, &data)?;
                    return Ok(History { locked: true, ..Default::default() });
                }
                Err(OpenError::Failed(e)) => return Err(io::Error::other(e.message())),
            },
            _ => (Cow::Borrowed(&data[..0]), true),
        };
        if !damaged {
            let mut r = Reader { d: &records, p: 0 };
            while r.p < records.len() {
                match r.item() {
                    Some(Some(i)) => items.push(i),
                    // This one is unusable, but where the next one starts is known.
                    Some(None) => damaged = true,
                    None => {
                        damaged = true;
                        break;
                    }
                }
            }
        }
        let plain = seal && version(&data) != Some(VERSION_SEALED);
        if damaged {
            let _ = if plain { write_file(&broken, data.get(8..).unwrap_or(&data).to_vec(), true) } else { std::fs::write(&broken, &data) };
        }
        let next_id = items.iter().map(|i| i.id).max().unwrap_or(0);
        Ok(History { items, next_id, plain, locked: false })
    }

    /// Adds the items of `older` below ours (the file could only be read later).
    pub fn append(&mut self, older: History) {
        for mut i in older.items {
            if let Some(same) = self.items.iter_mut().find(|x| x.content == i.content) {
                same.pinned |= i.pinned;
                continue;
            }
            self.next_id += 1;
            i.id = self.next_id;
            self.items.push(i);
        }
    }
}

fn version(file: &[u8]) -> Option<u32> {
    let (head, _) = file.split_first_chunk::<8>()?;
    (&head[..4] == MAGIC).then(|| u32::from_le_bytes([head[4], head[5], head[6], head[7]]))
}

/// Writes a history file with these records. It is complete or the old one stays.
fn write_file(path: &Path, records: Vec<u8>, seal: bool) -> io::Result<()> {
    let (version, body) =
        if seal { (VERSION_SEALED, protect::seal(PURPOSE, &records).map_err(|e| io::Error::other(e.message()))?) } else { (VERSION, records) };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let written = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(MAGIC)?;
        f.write_all(&version.to_le_bytes())?;
        f.write_all(&body)?;
        // On the drive before it replaces the old file, so a power cut cannot leave an empty history.
        f.sync_all()
    });
    let done = written.and_then(|()| std::fs::rename(&tmp, path));
    if done.is_err() {
        // It holds what was copied; nobody would look for it there.
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// Where the copy of a damaged history is kept.
pub fn broken_copy(path: &Path) -> PathBuf {
    path.with_extension("lbfclip.broken")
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
    /// None: the file ends too early or makes no sense from here on. Some(None): an item that cannot be used.
    fn item(&mut self) -> Option<Option<Item>> {
        let kind = self.u8()?;
        let pinned = self.u8()? != 0;
        let id = self.u64()?;
        let time = self.u64()?;
        let content = match kind {
            0 => String::from_utf8(self.bytes()?).ok().map(Content::Text),
            1 => {
                let n = self.u32()? as usize;
                let mut v = Vec::with_capacity(n.min(4096));
                for _ in 0..n {
                    v.push(String::from_utf8(self.bytes()?).ok());
                }
                v.into_iter().collect::<Option<Vec<String>>>().filter(|v| !v.is_empty()).map(Content::Files)
            }
            2 => {
                let (width, height, raw_len) = (self.u32()?, self.u32()?, self.u32()?);
                Some(Content::Image { width, height, raw_len, packed: self.bytes()? })
            }
            _ => return None,
        };
        Some(content.map(|content| Item { id, time, pinned, content }))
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
        let dib = picture(2, 2);
        h.add(Content::image_from_dib(&dib).unwrap(), 3, 100, 10);
        h.toggle_pin(h.items[1].id);
        let path = std::env::temp_dir().join(format!("lbfclip-test-{}.lbfclip", std::process::id()));
        h.save(&path, false).unwrap();
        let back = History::load(&path, false).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(back.items, h.items);
        assert_eq!(back.items[0].content.dib().unwrap(), dib);
    }

    /// An empty folder of our own.
    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lbfclip-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A black 32-bit picture.
    fn picture(w: u32, h: u32) -> Vec<u8> {
        let mut d = Vec::new();
        for v in [40, w, h, 1 | (32 << 16), 0, 0, 0, 0, 0, 0] {
            d.extend_from_slice(&u32::to_le_bytes(v));
        }
        d.resize(40 + (w * h * 4) as usize, 0);
        d
    }

    #[test]
    fn a_truncated_file_is_tolerated_and_kept() {
        let d = folder("cut");
        let path = d.join("history.lbfclip");
        std::fs::write(&path, b"LBFC\x01\x00\x00\x00\x00\x01\x02").unwrap();
        assert!(History::load(&path, false).unwrap().items.is_empty());
        assert!(broken_copy(&path).exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn one_damaged_item_does_not_lose_the_others() {
        let d = folder("damaged");
        let path = d.join("history.lbfclip");
        let mut h = History::default();
        for t in ["one", "XYZ", "three"] {
            h.add(text(t), 1, 10, 10);
        }
        h.save(&path, false).unwrap();
        let mut b = std::fs::read(&path).unwrap();
        let at = b.windows(3).position(|w| w == b"XYZ").unwrap();
        b[at] = 0xFF;
        // An empty file list made the popup crash each time.
        b.extend_from_slice(&[1, 0]);
        b.extend_from_slice(&[0; 20]);
        std::fs::write(&path, &b).unwrap();
        let back = History::load(&path, false).unwrap();
        assert_eq!(back.items.iter().map(|i| i.content.clone()).collect::<Vec<_>>(), [text("three"), text("one")]);
        assert_eq!(std::fs::read(broken_copy(&path)).unwrap(), b);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_file_in_use_is_not_an_empty_history() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = folder("inuse");
        let path = d.join("history.lbfclip");
        assert!(History::load(&path, false).unwrap().items.is_empty(), "no file yet");
        let mut h = History::default();
        h.add(text("old"), 1, 10, 10);
        h.add(text("both"), 1, 10, 10);
        h.toggle_pin(2);
        h.save(&path, false).unwrap();
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        assert!(History::load(&path, false).is_err());
        let mut now = History::default();
        now.add(text("both"), 5, 10, 10);
        now.add(text("new"), 6, 10, 10);
        assert!(now.save(&path, false).is_err());
        assert!(!path.with_extension("tmp").exists(), "nothing copied stays behind");
        drop(lock);
        now.append(History::load(&path, false).unwrap());
        assert_eq!(
            now.items.iter().map(|i| (i.content.clone(), i.pinned)).collect::<Vec<_>>(),
            [(text("new"), false), (text("both"), true), (text("old"), false)]
        );
        let mut ids: Vec<u64> = now.items.iter().map(|i| i.id).collect();
        ids.dedup();
        assert_eq!(ids.len(), 3);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn removed_items_are_gone_from_the_file() {
        let d = folder("gone");
        let path = d.join("history.lbfclip");
        let mut h = History::default();
        h.add(text("my secret"), 1, 10, 10);
        h.add(text("keep"), 1, 10, 10);
        h.toggle_pin(2);
        h.save(&path, false).unwrap();
        h.clear_unpinned();
        h.save(&path, false).unwrap();
        let b = std::fs::read(&path).unwrap();
        assert!(!b.windows(9).any(|w| w == b"my secret") && b.windows(4).any(|w| w == b"keep"));
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn an_encrypted_history_is_unreadable_for_others() {
        let d = folder("sealed");
        let path = d.join("history.lbfclip");
        let has = |p: &Path, s: &str| std::fs::read(p).unwrap().windows(s.len()).any(|w| w == s.as_bytes());
        let mut h = History::default();
        h.add(text("my secret"), 1, 10, 10);
        h.add(Content::Files(vec![r"C:\secret plans.txt".into()]), 2, 10, 10);
        h.add(Content::image_from_dib(&picture(4, 4)).unwrap(), 3, 10, 10);
        // From an older version: read, and encrypted when it is saved.
        h.save(&path, false).unwrap();
        assert!(has(&path, "secret"));
        let mut old = History::load(&path, true).unwrap();
        assert!(old.plain && old.items == h.items);
        old.save(&path, true).unwrap();
        assert!(!has(&path, "secret") && !old.plain);
        let back = History::load(&path, true).unwrap();
        assert!(back.items == h.items && !back.plain && !back.locked);
        // A portable copy reads it too (same account), and a damaged or foreign one is kept, not replaced.
        assert_eq!(History::load(&path, false).unwrap().items, h.items);
        assert!(!broken_copy(&path).exists());
        let mut b = std::fs::read(&path).unwrap();
        *b.last_mut().unwrap() ^= 1;
        std::fs::write(&path, &b).unwrap();
        let lost = History::load(&path, true).unwrap();
        assert!(lost.locked && lost.items.is_empty());
        assert_eq!(std::fs::read(broken_copy(&path)).unwrap(), b);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn copies_of_damaged_files_are_encrypted_too() {
        let d = folder("sealedcopy");
        let path = d.join("history.lbfclip");
        let plain = |p: &Path| std::fs::read(p).unwrap().windows(6).any(|w| w == b"secret");
        let mut h = History::default();
        h.add(text("secret one"), 1, 10, 10);
        h.save(&path, false).unwrap();
        let mut b = std::fs::read(&path).unwrap();
        b.extend_from_slice(&[9, 9, 9]);
        std::fs::write(&path, &b).unwrap();
        let back = History::load(&path, true).unwrap();
        assert!(back.items.len() == 1 && back.plain && broken_copy(&path).exists() && !plain(&broken_copy(&path)));
        // One that an older version left behind.
        std::fs::write(broken_copy(&path), &b).unwrap();
        History::load(&path, true).unwrap();
        assert!(!plain(&broken_copy(&path)));
        std::fs::rename(broken_copy(&path), &path).unwrap();
        assert_eq!(History::load(&path, true).unwrap().items, h.items, "it can be used again");
        let _ = std::fs::remove_dir_all(d);
    }

    /// `cargo test --release speed -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn speed() {
        let d = folder("speed");
        let mut h = History::default();
        for i in 0..30u32 {
            let noise: Vec<u8> = (0..3_000_000u32).map(|x| (x.wrapping_mul(2_654_435_761) ^ i) as u8).collect();
            h.items.push(Item { id: i.into(), time: 0, pinned: false, content: Content::Image { width: 1, height: 1, raw_len: 1, packed: noise } });
        }
        for seal in [false, true] {
            let t = std::time::Instant::now();
            h.save(&d.join("x"), seal).unwrap();
            let saved = t.elapsed();
            History::load(&d.join("x"), seal).unwrap();
            println!("90 MB, encrypted {seal}: saved in {saved:?}, loaded in {:?}", t.elapsed() - saved);
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn pictures() {
        let p = picture(3, 2);
        let l = dib_layout(&p).unwrap();
        assert_eq!((l.width, l.height, l.start, l.end), (3, 2, 40, 64));
        // The same picture in a larger block of memory is the same picture.
        let mut longer = p.clone();
        longer.resize(p.len() + 8, 7);
        assert_eq!(Content::image_from_dib(&p), Content::image_from_dib(&longer));
        // Shorter than the header says, or nonsense.
        assert!(Content::image_from_dib(&p[..p.len() - 1]).is_none());
        for (at, v) in [(0, 12u32), (4, 0), (4, u32::MAX), (8, i32::MIN as u32), (8, 0x7FFF_FFFF), (32, u32::MAX)] {
            let mut bad = p.clone();
            bad[at..at + 4].copy_from_slice(&v.to_le_bytes());
            assert!(Content::image_from_dib(&bad).is_none(), "{at} {v}");
        }
        assert!(Content::image_from_dib(&[]).is_none());
        // Top-down pictures have a negative height.
        let mut down = p.clone();
        down[8..12].copy_from_slice(&(-2i32).to_le_bytes());
        assert_eq!(dib_layout(&down).unwrap().height, 2);
    }

    #[test]
    fn very_long_texts() {
        assert!(Content::text("x".repeat(MAX_TEXT_BYTES + 1)).is_none());
        // Cut between letters, not inside one.
        let t = Content::text("س".repeat(SEARCHED_BYTES)).unwrap();
        assert!(t.search_text().chars().all(|c| c == 'س'));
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
        h.add(Content::image_from_dib(&dib).unwrap(), now - 3600, 100, 10);
        h.add(Content::Text(r#"{"name":"LBF Clip","version":"0.2","features":["snippets","transforms"]}"#.into()), now - 600, 100, 10);
        h.add(Content::Text("جلسهٔ هفتهٔ بعد سه‌شنبه ساعت ۱۰ در دفتر شیراز است.\nلطفاً گزارش را بفرستید.".into()), now - 120, 100, 10);
        h.add(Content::Text("  the quick brown fox\n  jumps over the lazy dog  ".into()), now - 30, 100, 10);
        h.save(&path, false).unwrap();
    }
}
