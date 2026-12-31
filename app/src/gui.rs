// SPDX-License-Identifier: MIT
//! Tray icon + history popup: snippets first, then the history; "Paste as…" transforms; a preview of the selection;
//! several marked items joined or pasted one by one.

use crate::queue::{self, Queue};
use crate::settings::Settings;
use crate::snippets::{self, Snippet};
use crate::store::{Content, History};
use crate::transform::{self, Transform};
use crate::{TOOL, WINDOW_CLASS};
use lbf_core::{AppPaths, CommonSettings, ThemePref, settings as cfg};
use lbf_i18n::{Arg, num, tr, tr_args};
use lbf_ui::dialogs::{self, Icon};
use lbf_ui::hotkey::{self, Hotkey};
use lbf_ui::layout::Rect;
use lbf_ui::listview::Align;
use lbf_ui::theme::TextColor;
use lbf_ui::tray::{self, TrayIcon};
use lbf_ui::window::{self, WindowSpec};
use lbf_ui::{Ctl, EditOpts, Flow, Handler, ListView, NMHDR, Win};
use lbf_win::clipboard::{self, CF_DIB, CF_HDROP, CF_UNICODETEXT, Opened};
use lbf_win::registry::{HKEY_CURRENT_USER, RegKey};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, LVN_ITEMCHANGED, LVN_KEYDOWN, NM_CUSTOMDRAW, NM_DBLCLK, NM_RCLICK, NM_RETURN, NMLVKEYDOWN};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsWindow, SetForegroundWindow, WM_CLIPBOARDUPDATE};

const ID_SEARCH: u16 = 100;
const ID_LIST: u16 = 101;
const ID_HINT: u16 = 102;
const ID_PREVIEW: u16 = 103;
const MENU_SNIPPETS: u16 = 905;
const MENU_TF_BASE: u16 = 1000;

/// A row of the popup: a snippet or a history item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Snippet(usize),
    Item(u64),
}

const MSG_TRAY: u32 = lbf_ui::WM_TOOL + 1;
const MSG_NAV: u32 = lbf_ui::WM_TOOL + 2;
const MSG_INIT: u32 = lbf_ui::WM_TOOL + 3;
const MSG_OCR: u32 = lbf_ui::WM_TOOL + 4;
const MENU_OCR: u16 = 999;
const HOTKEY_ID: i32 = 1;
/// Ctrl+V, taken only while marked items wait to be pasted one by one.
const HOTKEY_NEXT: i32 = 2;
const TIMER_SAVE: usize = 1;
const TIMER_PASTE: usize = 2;
const TIMER_NEXT: usize = 3;
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "LBF Clip";

const MENU_SHOW: u16 = 900;
const MENU_PAUSE: u16 = 901;
const MENU_CLEAR: u16 = 902;
const MENU_AUTOSTART: u16 = 903;
const MENU_STOP_QUEUE: u16 = 904;
const MENU_LANG_SYS: u16 = 910;
const MENU_LANG_EN: u16 = 911;
const MENU_LANG_FA: u16 = 912;
const MENU_THEME_SYS: u16 = 920;
const MENU_THEME_LIGHT: u16 = 921;
const MENU_THEME_DARK: u16 = 922;
const MENU_ABOUT: u16 = 930;
const MENU_EXIT: u16 = 999;

struct Ui {
    search: Ctl,
    list: ListView,
    preview: Ctl,
    hint: Ctl,
}

struct App {
    paths: AppPaths,
    common: CommonSettings,
    settings: Settings,
    history: History,
    ui: Option<Ui>,
    tray: Option<TrayIcon>,
    taskbar_created: u32,
    hotkey: Option<Hotkey>,
    /// The rows shown, in list order.
    shown: Vec<Row>,
    snippets: Vec<Snippet>,
    /// Rows marked with Insert, in the order they were marked.
    marks: Vec<Row>,
    queue: Queue,
    /// `LBF_CLIP_DRY=1`: nothing is put on the clipboard, no key is taken or sent; stderr says what would be (tests).
    dry: bool,
    paused: bool,
    /// Clipboard sequence number produced by our own writes (not recorded again).
    own_seq: u32,
    /// Window that was active when the popup opened (paste target).
    target: isize,
    exiting: bool,
    show_on_start: bool,
}

pub fn run(paths: AppPaths, common: CommonSettings, background: bool) {
    let settings: Settings = cfg::load(&paths.config_dir.join("settings.toml"));
    let history = History::load(&paths.data_dir.join("history.lbfclip"));
    let app = App {
        paths,
        common,
        settings,
        history,
        ui: None,
        tray: None,
        taskbar_created: tray::taskbar_created_message(),
        hotkey: None,
        shown: vec![],
        snippets: vec![],
        marks: vec![],
        queue: Queue::default(),
        dry: std::env::var("LBF_CLIP_DRY").is_ok_and(|v| v == "1"),
        // LBF_CLIP_PAUSED=1 starts paused (tests: nothing you copy meanwhile is recorded).
        paused: std::env::var("LBF_CLIP_PAUSED").is_ok_and(|v| v == "1"),
        own_seq: 0,
        target: 0,
        exiting: false,
        show_on_start: !background,
    };
    let spec = WindowSpec {
        class: WINDOW_CLASS.into(),
        title: tr("app-title"),
        width: 460,
        height: 520,
        min_width: 300,
        min_height: 240,
        accept_files: false,
        main: true,
        popup: true,
    };
    if window::create(spec, Box::new(app)).is_ok() {
        lbf_ui::run();
    }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn ago(t: u64) -> String {
    let s = now().saturating_sub(t);
    match s {
        0..=59 => tr("time-now"),
        60..=3599 => tr_args("time-min", &[("n", Arg::Str(num(s / 60)))]),
        3600..=86399 => tr_args("time-hour", &[("n", Arg::Str(num(s / 3600)))]),
        _ => tr_args("time-day", &[("n", Arg::Str(num(s / 86400)))]),
    }
}

fn preview(c: &Content) -> String {
    match c {
        Content::Text(t) => {
            let one: String = t.split_whitespace().collect::<Vec<_>>().join(" ");
            if one.chars().count() > 160 { one.chars().take(160).chain("…".chars()).collect() } else { one }
        }
        Content::Files(f) => {
            let first = f[0].rsplit('\\').next().unwrap_or(&f[0]).to_string();
            tr_args("files", &[("first", Arg::from(first)), ("more", Arg::Str(num(f.len().saturating_sub(1)))), ("count", Arg::from(f.len()))])
        }
        Content::Image { width, height, .. } => tr_args("image", &[("w", Arg::Str(num(width))), ("h", Arg::Str(num(height)))]),
    }
}

/// Whether the first strong letter is right-to-left (Persian, Arabic, Hebrew).
fn starts_rtl(s: &str) -> bool {
    s.chars().find(|c| c.is_alphabetic()).is_some_and(|c| matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF))
}

/// Now in the UI's calendar: (year, month, day, hour, minute).
fn local_parts() -> (i64, u32, u32, u32, u32) {
    // SAFETY: plain query.
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let (y, m, d) = (t.wYear as i64, t.wMonth as u32, t.wDay as u32);
    if lbf_i18n::lang() == "fa" {
        use lbf_calendar::{Date, gregorian_to_jdn, jdn_to_jalali};
        let j = jdn_to_jalali(gregorian_to_jdn(Date::new(y, m, d)));
        return (j.year, j.month, j.day, t.wHour as u32, t.wMinute as u32);
    }
    (y, m, d, t.wHour as u32, t.wMinute as u32)
}

/// Draws a CF_DIB (header, optional masks/palette, pixels) fitted into `r`, never enlarged.
fn draw_dib(dc: windows::Win32::Graphics::Gdi::HDC, dib: &[u8], r: windows::Win32::Foundation::RECT) {
    use windows::Win32::Graphics::Gdi::*;
    if dib.len() < 40 {
        return;
    }
    let u32_at = |o: usize| u32::from_le_bytes([dib[o], dib[o + 1], dib[o + 2], dib[o + 3]]);
    let header = u32_at(0) as usize;
    let (w, h) = (u32_at(4) as i32, (u32_at(8) as i32).abs());
    let bits = u16::from_le_bytes([dib[14], dib[15]]) as usize;
    let compression = u32_at(16);
    let used = u32_at(32) as usize;
    let masks = if compression == 3 && header == 40 { 12 } else { 0 };
    let palette = if used > 0 {
        used * 4
    } else if bits <= 8 {
        (1 << bits) * 4
    } else {
        0
    };
    let off = header + masks + palette;
    if off >= dib.len() || w <= 0 || h <= 0 {
        return;
    }
    let (aw, ah) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    let s = (aw / w as f32).min(ah / h as f32).min(1.0);
    let (dw, dh) = ((w as f32 * s) as i32, (h as f32 * s) as i32);
    let (x, y) = (r.left + (r.right - r.left - dw) / 2, r.top + (r.bottom - r.top - dh) / 2);
    // SAFETY: the header and pixel pointers lie inside `dib`, which outlives the call.
    unsafe {
        // Drawn on the side first: `StretchDIBits` shows a mirror image in windows of right-to-left languages.
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, dw.max(1), dh.max(1));
        ReleaseDC(None, screen);
        let old = SelectObject(mem, HGDIOBJ(bmp.0));
        SetStretchBltMode(mem, HALFTONE);
        StretchDIBits(mem, 0, 0, dw, dh, 0, 0, w, h, Some(dib[off..].as_ptr() as *const _), dib.as_ptr() as *const BITMAPINFO, DIB_RGB_COLORS, SRCCOPY);
        lbf_ui::picture::keep(dc);
        let _ = BitBlt(dc, x, y, dw, dh, Some(mem), 0, 0, SRCCOPY);
        SelectObject(mem, old);
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(mem);
    }
}

impl App {
    fn ui(&self) -> &Ui {
        self.ui.as_ref().expect("created")
    }

    fn hotkey_label(&self) -> Option<String> {
        self.hotkey.map(|h| h.label())
    }

    fn tray_tip(&self) -> String {
        if self.queue.is_active() {
            return tr_args("tray-tip-queue", &[("n", Arg::Str(num(self.queue.left())))]);
        }
        match self.hotkey_label() {
            Some(h) => tr_args("tray-tip", &[("hotkey", Arg::from(h))]),
            None => tr("tray-tip-nohotkey"),
        }
    }

    fn add_tray(&mut self, w: Win) {
        let icon = window::app_icon(true, w.dpi());
        self.tray = Some(TrayIcon::add(w.hwnd, 1, MSG_TRAY, icon, &self.tray_tip()));
    }

    fn schedule_save(&self, w: Win) {
        w.set_timer(TIMER_SAVE, 1500);
    }

    fn save(&self) {
        let _ = self.history.save(&self.paths.data_dir.join("history.lbfclip"));
    }

    fn capture(&mut self, w: Win) {
        let seq = clipboard::sequence_number();
        if seq == self.own_seq {
            return;
        }
        // Something new was copied: that is what Ctrl+V should paste now.
        self.stop_queue(w);
        if self.paused || clipboard::is_private_content() {
            return;
        }
        if let Some(owner) = clipboard::owner_process_name()
            && self.settings.ignore_apps.iter().any(|a| a.eq_ignore_ascii_case(&owner))
        {
            return;
        }
        let content = {
            let Some(c) = Opened::open(Some(w.hwnd)) else { return };
            if clipboard::has_format(CF_HDROP) {
                c.get_files().map(Content::Files)
            } else if clipboard::has_format(CF_UNICODETEXT) {
                c.get_text().map(Content::Text)
            } else if clipboard::has_format(CF_DIB) {
                c.get_bytes(CF_DIB).and_then(Content::image_from_dib)
            } else {
                None
            }
        };
        if let Some(content) = content
            && self.history.add(content, now(), self.settings.max_items, self.settings.max_images)
        {
            self.schedule_save(w);
            if w.is_visible() {
                self.refill();
            }
        }
    }

    fn refill(&mut self) {
        let ui = self.ui();
        let q = ui.search.text();
        let terms = q.trim().to_string();
        let hit = |s: &str| terms.is_empty() || lbf_text::matches_all_terms(&lbf_text::fold(s), &terms);
        // Snippets first (when they match), then the history.
        let mut shown: Vec<Row> =
            self.snippets.iter().enumerate().filter(|(_, s)| hit(&format!("{} {}", s.name, s.text))).map(|(i, _)| Row::Snippet(i)).collect();
        shown.extend(self.history.items.iter().filter(|i| hit(&i.content.search_text())).map(|i| Row::Item(i.id)));
        ui.list.clear();
        for row in &shown {
            // Marked rows start with their place in the order.
            let mark = self.marks.iter().position(|m| m == row).map(|i| format!("[{}] ", num(i + 1))).unwrap_or_default();
            match *row {
                Row::Snippet(i) => {
                    let s = &self.snippets[i];
                    let r = ui.list.push_row(&[&format!("{mark}✎ {}  ·  {}", s.name, preview(&Content::Text(s.text.clone()))), &tr("snippet")]);
                    ui.list.set_row_color(r, TextColor::Accent);
                }
                Row::Item(id) => {
                    let Some(it) = self.history.get(id) else { continue };
                    let text = format!("{mark}{}{}", if it.pinned { "📌 " } else { "" }, preview(&it.content));
                    let r = ui.list.push_row(&[&text, &ago(it.time)]);
                    ui.list.set_row_color(r, if it.pinned { TextColor::Accent } else { TextColor::Normal });
                }
            }
        }
        if !shown.is_empty() {
            ui.list.select_only(0);
        }
        let hint = if !self.marks.is_empty() {
            let key = if queue::joined(&self.marked()).is_some() { "hint-marked" } else { "hint-marked-picture" };
            tr_args(key, &[("n", Arg::Str(num(self.marks.len())))])
        } else if self.paused {
            tr("paused-banner")
        } else if self.hotkey.is_none() {
            tr_args(
                "hotkey-taken",
                &[("hotkey", Arg::from(self.settings.hotkey.clone())), ("path", Arg::from(self.paths.config_dir.join("settings.toml").display().to_string()))],
            )
        } else if self.history.items.is_empty() {
            tr("empty")
        } else {
            tr("hint")
        };
        ui.hint.set_text(&hint);
        ui.hint.set_color(Some(if self.paused && self.marks.is_empty() { TextColor::Bad } else { TextColor::Muted }));
        self.shown = shown;
        // SAFETY: repaint our own preview control.
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(self.ui().preview.0), None, true);
        }
    }

    fn selected_row(&self) -> Option<Row> {
        self.ui().list.selected().first().and_then(|&r| self.shown.get(r as usize).copied())
    }

    fn selected_id(&self) -> Option<u64> {
        match self.selected_row()? {
            Row::Item(id) => Some(id),
            Row::Snippet(_) => None,
        }
    }

    fn snippets_path(&self) -> std::path::PathBuf {
        self.paths.config_dir.join("snippets.toml")
    }

    /// The text a row would paste (snippets with their placeholders filled in); None for pictures.
    fn row_text(&self, row: Row) -> Option<String> {
        match row {
            Row::Snippet(i) => self.snippets.get(i).map(|s| snippets::expand(&s.text, local_parts())),
            Row::Item(id) => match &self.history.get(id)?.content {
                Content::Text(t) => Some(t.clone()),
                Content::Files(f) => Some(f.join("\r\n")),
                Content::Image { .. } => None,
            },
        }
    }

    // ---- several items ------------------------------------------------------------------

    /// Insert: marks the selected row (or takes the mark off) and goes to the next one.
    fn toggle_mark(&mut self) {
        let Some(row) = self.selected_row() else { return };
        let at = self.ui().list.selected().first().copied().unwrap_or(0);
        match self.marks.iter().position(|m| *m == row) {
            Some(i) => {
                self.marks.remove(i);
            }
            None => self.marks.push(row),
        }
        self.refill();
        self.ui().list.select_only((at + 1).min(self.ui().list.row_count() - 1));
    }

    fn marked(&self) -> Vec<Content> {
        self.marks
            .iter()
            .filter_map(|m| match *m {
                Row::Item(id) => self.history.get(id).map(|i| i.content.clone()),
                Row::Snippet(_) => self.row_text(*m).map(Content::Text),
            })
            .collect()
    }

    /// Enter with marked rows: all of them joined. Pictures cannot be joined; those are pasted one by one.
    fn use_marked(&mut self, w: Win, paste: bool) {
        match queue::joined(&self.marked()) {
            Some(c) => {
                self.put(w, &c, paste);
            }
            None if paste => self.start_queue(w),
            None => {}
        }
    }

    /// From now on each Ctrl+V pastes the next marked item, until all are pasted or something new is copied.
    fn start_queue(&mut self, w: Win) {
        let items = self.marked();
        if items.is_empty() {
            return;
        }
        self.stop_queue(w);
        if !self.take_paste_key(w) {
            dialogs::message(Some(w.hwnd), &tr("queue-key-taken"), &tr("app-title"), Icon::Warning);
            return;
        }
        self.queue = Queue::new(items);
        self.hide_popup(w);
        self.activate_target();
        if let Some(t) = &self.tray {
            t.update(None, Some(&self.tray_tip()));
            if !self.dry {
                t.notify(&tr("app-title"), &tr_args("queue-started", &[("n", Arg::Str(num(self.queue.left())))]));
            }
        }
    }

    fn take_paste_key(&self, w: Win) -> bool {
        self.dry || Hotkey::parse("Ctrl+V").is_some_and(|hk| hotkey::register(w.hwnd, HOTKEY_NEXT, hk))
    }

    fn stop_queue(&mut self, w: Win) {
        if !self.queue.is_active() {
            return;
        }
        self.queue = Queue::default();
        w.kill_timer(TIMER_NEXT);
        hotkey::unregister(w.hwnd, HOTKEY_NEXT);
        if let Some(t) = &self.tray {
            t.update(None, Some(&self.tray_tip()));
        }
    }

    /// Ctrl+V while the queue is active.
    fn paste_next(&mut self, w: Win) {
        let Some(c) = self.queue.first().cloned() else { return };
        // Give the key back first, or the Ctrl+V sent below would come here again.
        hotkey::unregister(w.hwnd, HOTKEY_NEXT);
        if self.write(w, &c) {
            self.queue.advance();
            if self.dry {
                eprintln!("lbfclip: ctrl+v, {} left", self.queue.left());
            } else {
                lbf_win::input::resend_paste();
            }
        }
        if self.queue.is_active() {
            w.set_timer(TIMER_NEXT, 40);
        }
        if let Some(t) = &self.tray {
            t.update(None, Some(&self.tray_tip()));
        }
    }

    fn use_row(&mut self, w: Win, row: Row, paste: bool) {
        match row {
            Row::Item(id) => self.use_item(w, id, paste),
            Row::Snippet(_) => {
                if let Some(t) = self.row_text(row) {
                    self.put_text(w, &t, paste);
                }
            }
        }
    }

    /// The "Paste as…" menu: only the transforms that apply to this text (and change it). For a picture: its text,
    /// read by the Windows OCR engine on this machine.
    fn transform_menu(&mut self, w: Win) {
        let Some(row) = self.selected_row() else { return };
        if let Row::Item(id) = row
            && let Some(Content::Image { dib, .. }) = self.history.get(id).map(|i| &i.content)
        {
            let label = tr("tf-ocr");
            if tray::popup_menu(w.hwnd, &[Some((MENU_OCR, label.as_str()))]) == Some(MENU_OCR) {
                let (h, dib) = (w.handle(), dib.clone());
                std::thread::spawn(move || {
                    let _com = lbf_win::com::ComGuard::mta();
                    let res = match lbf_ocr::dib_pixels(&dib) {
                        Some((pw, ph, px)) => lbf_ocr::recognize(pw, ph, &px),
                        None => Err(lbf_ocr::OcrError::Failed(String::new())),
                    };
                    h.post(MSG_OCR, res);
                });
            }
            return;
        }
        let Some(text) = self.row_text(row) else { return };
        let options: Vec<(Transform, String)> =
            transform::ALL.iter().filter_map(|t| transform::apply(*t, &text).filter(|r| *t == Transform::Plain || *r != text).map(|r| (*t, r))).collect();
        let labels: Vec<Option<(u16, String)>> = options.iter().enumerate().map(|(i, (t, _))| Some((MENU_TF_BASE + i as u16, tr(t.key())))).collect();
        let refs: Vec<tray::MenuItem> = labels.iter().map(|i| i.as_ref().map(|(id, s)| (*id, s.as_str()))).collect();
        if let Some(c) = tray::popup_menu(w.hwnd, &refs)
            && let Some((_, result)) = options.get((c - MENU_TF_BASE) as usize)
        {
            let r = result.clone();
            self.put_text(w, &r, true);
        }
    }

    /// Keeps the selected text as a snippet (named after its first line).
    fn save_snippet(&mut self) {
        let Some(row @ Row::Item(_)) = self.selected_row() else { return };
        let Some(text) = self.row_text(row) else { return };
        if self.snippets.iter().any(|s| s.text == text) {
            return;
        }
        self.snippets.push(Snippet { name: snippets::name_for(&text), text });
        let _ = snippets::save(&self.snippets_path(), &self.snippets);
        self.refill();
    }

    fn put_text(&mut self, w: Win, text: &str, paste: bool) {
        self.put(w, &Content::Text(text.to_string()), paste);
    }

    /// Puts something on the clipboard (not recorded again) and, with `paste`, into the previous window. False when the
    /// clipboard was not available.
    fn put(&mut self, w: Win, content: &Content, paste: bool) -> bool {
        if !self.write(w, content) {
            return false;
        }
        self.hide_popup(w);
        if paste && self.activate_target() {
            w.set_timer(TIMER_PASTE, 60);
        }
        true
    }

    /// Replaces the clipboard's content. False when another program holds the clipboard.
    fn write(&mut self, w: Win, content: &Content) -> bool {
        if self.dry {
            eprintln!("lbfclip: clipboard = {:?}", preview(content));
            return true;
        }
        {
            let Some(c) = Opened::open(Some(w.hwnd)) else { return false };
            if !c.empty() {
                return false;
            }
            match content {
                Content::Text(t) => {
                    c.set_text(t);
                }
                Content::Files(f) => {
                    c.set_files(f);
                    c.set_text(&f.join("\r\n"));
                }
                Content::Image { dib, .. } => {
                    c.set_bytes(CF_DIB, dib);
                }
            }
        }
        self.own_seq = clipboard::sequence_number();
        true
    }

    /// Back to the window the popup was opened from.
    fn activate_target(&self) -> bool {
        let target = HWND(self.target as *mut _);
        // SAFETY: plain window queries/activation.
        unsafe {
            if self.dry || !IsWindow(Some(target)).as_bool() {
                return false;
            }
            let _ = SetForegroundWindow(target);
        }
        true
    }

    /// The preview below the list: the selection's full text, or its picture.
    fn paint_preview(&self, dc: windows::Win32::Graphics::Gdi::HDC, rc: windows::Win32::Foundation::RECT) {
        use windows::Win32::Graphics::Gdi::*;
        let pal = lbf_ui::theme::palette();
        // SAFETY: drawing into the DC the control handed us.
        unsafe {
            let bg = CreateSolidBrush(pal.ctl_bg);
            FillRect(dc, &rc, bg);
            let _ = DeleteObject(HGDIOBJ(bg.0));
            let Some(row) = self.selected_row() else { return };
            let inner = windows::Win32::Foundation::RECT { left: rc.left + 8, top: rc.top + 6, right: rc.right - 8, bottom: rc.bottom - 6 };
            let image = match row {
                Row::Item(id) => match self.history.get(id).map(|i| &i.content) {
                    Some(Content::Image { dib, .. }) => Some(dib.clone()),
                    _ => None,
                },
                Row::Snippet(_) => None,
            };
            if let Some(dib) = image {
                draw_dib(dc, &dib, inner);
                return;
            }
            let text: String = self.row_text(row).unwrap_or_default().chars().take(3000).collect();
            let dpi = windows::Win32::UI::HiDpi::GetDpiForWindow(self.ui().preview.0).max(96);
            let old = SelectObject(dc, HGDIOBJ(lbf_ui::font::get(dpi, lbf_ui::font::FontKind::Normal).0));
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, pal.fg);
            let mut t: Vec<u16> = text.replace('\n', "\r\n").replace("\r\r", "\r").encode_utf16().collect();
            let mut r = inner;
            let rtl = starts_rtl(&text);
            DrawTextW(dc, &mut t, &mut r, DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL | DT_END_ELLIPSIS | if rtl { DT_RIGHT | DT_RTLREADING } else { DT_LEFT });
            SelectObject(dc, old);
        }
    }

    fn show_popup(&mut self, w: Win) {
        self.stop_queue(w);
        self.marks.clear();
        // SAFETY: plain query.
        let fg = unsafe { GetForegroundWindow() };
        if fg != w.hwnd {
            self.target = fg.0 as isize;
        }
        let (cx, cy) = window::cursor_pos();
        let area = window::work_area_at(cx, cy);
        let (pw, ph) = (w.s(460), w.s(520));
        let x = (cx - pw / 2).clamp(area.x, area.right() - pw);
        let y = (cy - ph / 3).clamp(area.y, area.bottom() - ph);
        w.set_bounds(Rect::new(x, y, pw, ph));
        // Edited in a text editor meanwhile? Read them again.
        self.snippets = snippets::load(&self.snippets_path());
        self.ui().search.set_text("");
        self.refill();
        w.set_visible(true);
        w.activate();
        self.ui().search.focus();
    }

    fn hide_popup(&self, w: Win) {
        w.set_visible(false);
    }

    /// Puts the item on the clipboard; with `paste`, also sends Ctrl+V to the previous window.
    fn use_item(&mut self, w: Win, id: u64, paste: bool) {
        let Some(item) = self.history.get(id).cloned() else { return };
        if self.put(w, &item.content, paste) {
            self.history.touch(id, now());
            self.schedule_save(w);
        }
    }

    fn move_selection(&self, delta: i32) {
        let ui = self.ui();
        let n = ui.list.row_count();
        if n == 0 {
            return;
        }
        let cur = ui.list.selected().first().copied().unwrap_or(0);
        ui.list.select_only((cur + delta).clamp(0, n - 1));
    }

    fn on_key(&mut self, w: Win, vk: u32, mods: isize) {
        let ctrl = mods & 1 != 0;
        let shift = mods & 2 != 0;
        match vk {
            0x26 => self.move_selection(-1),
            0x28 => self.move_selection(1),
            0x21 => self.move_selection(-8),
            0x22 => self.move_selection(8),
            0x2D => self.toggle_mark(),
            0x0D if ctrl && !self.marks.is_empty() => self.start_queue(w),
            0x0D if !self.marks.is_empty() => self.use_marked(w, !shift),
            0x0D if ctrl => self.transform_menu(w),
            0x5D => self.transform_menu(w),
            0x79 if shift => self.transform_menu(w),
            0x53 if ctrl => self.save_snippet(),
            0x0D => {
                if let Some(row) = self.selected_row() {
                    self.use_row(w, row, !shift);
                }
            }
            0x1B => self.hide_popup(w),
            0x2E => match self.selected_row() {
                Some(Row::Item(id)) => {
                    self.history.remove(id);
                    self.marks.retain(|m| *m != Row::Item(id));
                    self.schedule_save(w);
                    self.refill();
                }
                Some(Row::Snippet(i)) => {
                    self.snippets.remove(i);
                    // The rows below it moved up.
                    self.marks.retain(|m| !matches!(m, Row::Snippet(_)));
                    let _ = snippets::save(&self.snippets_path(), &self.snippets);
                    self.refill();
                }
                None => {}
            },
            0x50 if ctrl => {
                if let Some(id) = self.selected_id() {
                    self.history.toggle_pin(id);
                    self.schedule_save(w);
                    self.refill();
                }
            }
            _ => {}
        }
    }

    fn autostart_enabled() -> bool {
        lbf_win::registry::read_string(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE).is_some()
    }

    fn set_autostart(on: bool) {
        if let Ok(k) = RegKey::create(HKEY_CURRENT_USER, RUN_KEY) {
            if on {
                let exe = lbf_win::process::current_exe().display().to_string();
                let _ = k.set_string(RUN_VALUE, &format!("\"{exe}\" --background"));
            } else {
                let _ = k.delete_value(RUN_VALUE);
            }
        }
    }

    fn tray_menu(&mut self, w: Win) {
        let check = |b: bool, s: String| if b { format!("✓ {s}") } else { s };
        let lang = self.common.language.clone().unwrap_or_default();
        let show = match self.hotkey_label() {
            Some(h) => tr_args("menu-show", &[("hotkey", Arg::from(h))]),
            None => tr("menu-show-plain"),
        };
        let mut items = vec![
            Some((MENU_SHOW, show)),
            Some((MENU_PAUSE, tr(if self.paused { "menu-resume" } else { "menu-pause" }))),
            Some((MENU_CLEAR, tr("menu-clear"))),
            Some((MENU_SNIPPETS, tr("menu-snippets"))),
            Some((MENU_AUTOSTART, check(Self::autostart_enabled(), tr("menu-autostart")))),
            None,
            Some((MENU_LANG_SYS, check(lang.is_empty(), tr("menu-lang-system")))),
            Some((MENU_LANG_EN, check(lang == "en", tr("menu-lang-en")))),
            Some((MENU_LANG_FA, check(lang == "fa", tr("menu-lang-fa")))),
            None,
            Some((MENU_THEME_SYS, check(self.common.theme == ThemePref::System, tr("menu-theme-system")))),
            Some((MENU_THEME_LIGHT, check(self.common.theme == ThemePref::Light, tr("menu-theme-light")))),
            Some((MENU_THEME_DARK, check(self.common.theme == ThemePref::Dark, tr("menu-theme-dark")))),
            None,
            Some((MENU_ABOUT, tr("menu-about"))),
            Some((MENU_EXIT, tr("menu-exit"))),
        ];
        if self.queue.is_active() {
            items.insert(0, Some((MENU_STOP_QUEUE, tr_args("menu-stop-queue", &[("n", Arg::Str(num(self.queue.left())))]))));
        }
        let refs: Vec<tray::MenuItem> = items.iter().map(|i| i.as_ref().map(|(id, s)| (*id, s.as_str()))).collect();
        let Some(choice) = tray::popup_menu(w.hwnd, &refs) else { return };
        match choice {
            MENU_STOP_QUEUE => self.stop_queue(w),
            MENU_SHOW => self.show_popup(w),
            MENU_PAUSE => {
                self.paused = !self.paused;
                if let Some(t) = &self.tray {
                    t.update(None, Some(&self.tray_tip()));
                }
            }
            MENU_CLEAR => {
                if dialogs::ask_yes_no(None, &tr("confirm-clear"), &tr("app-title")) {
                    self.history.clear_unpinned();
                    self.save();
                }
            }
            MENU_AUTOSTART => Self::set_autostart(!Self::autostart_enabled()),
            MENU_SNIPPETS => {
                let p = self.snippets_path();
                if !p.exists() {
                    let example = vec![Snippet { name: tr("snippet-example-name"), text: tr("snippet-example-text") }];
                    let _ = snippets::save(&p, &example);
                }
                let _ = lbf_win::process::open_with_shell(&p.display().to_string());
            }
            MENU_LANG_SYS | MENU_LANG_EN | MENU_LANG_FA => {
                self.common.language = match choice {
                    MENU_LANG_EN => Some("en".into()),
                    MENU_LANG_FA => Some("fa".into()),
                    _ => None,
                };
                let _ = cfg::save(&self.paths.common_file, &self.common);
                dialogs::message(None, &tr("restart-to-apply"), &tr("app-title"), Icon::Info);
            }
            MENU_THEME_SYS | MENU_THEME_LIGHT | MENU_THEME_DARK => {
                self.common.theme = match choice {
                    MENU_THEME_LIGHT => ThemePref::Light,
                    MENU_THEME_DARK => ThemePref::Dark,
                    _ => ThemePref::System,
                };
                let _ = cfg::save(&self.paths.common_file, &self.common);
                lbf_ui::theme::init(self.common.theme);
                w.retheme();
                self.ui().list.apply_theme();
            }
            MENU_ABOUT => {
                let text = tr_args("about-text", &[("name", Arg::from(TOOL.name)), ("version", Arg::from(TOOL.version))]);
                dialogs::message(None, &text, &tr("about"), Icon::Info);
            }
            MENU_EXIT => {
                self.exiting = true;
                w.close();
            }
            _ => {}
        }
    }

    fn deferred_init(&mut self, w: Win) {
        clipboard::add_listener(w.hwnd);
        self.add_tray(w);
        // The user's choice first, then well-known free-ish combinations. Never block startup.
        let candidates: Vec<Hotkey> = if self.settings.hotkey.trim().is_empty() {
            ["Win+Alt+V", "Ctrl+`", "Ctrl+Alt+V"].iter().filter_map(|s| Hotkey::parse(s)).collect()
        } else {
            Hotkey::parse(&self.settings.hotkey).into_iter().collect()
        };
        self.hotkey = candidates.into_iter().find(|hk| hotkey::register(w.hwnd, HOTKEY_ID, *hk));
        if let Some(t) = &self.tray {
            t.update(None, Some(&self.tray_tip()));
        }
        if w.is_visible() {
            self.refill();
        }
    }

    fn do_layout(&mut self, w: Win, client: Rect) {
        let Some(ui) = &self.ui else { return };
        let mut f = Flow::new(client, w.dpi(), 8, 6);
        let lh = f.line_h();
        let width = f.remaining();
        f.place_edit(&ui.search, width);
        f.newline();
        let prev_h = f.s(96);
        let list_h = (client.h - f.y - lh - prev_h - f.gap * 2 - f.s(8)).max(f.s(60));
        f.place_fill(&ui.list.ctl(), list_h);
        f.newline();
        f.place_fill(&ui.preview, prev_h);
        f.newline();
        f.place_fill(&ui.hint, lh);
        // First column takes the remaining width.
        let col1 = w.s(64);
        ui.list.set_column_width(0, (width - col1 - w.s(28)).max(w.s(120)));
    }
}

impl Handler for App {
    fn on_create(&mut self, w: Win) {
        w.round_corners();
        let search = Ctl::edit(w, ID_SEARCH, "", EditOpts::default());
        search.set_cue(&tr("search-cue"));
        lbf_ui::controls::forward_nav_keys(search, MSG_NAV);
        let list = ListView::create(w, ID_LIST);
        list.set_columns(&[(tr("app-title"), w.s(360), Align::Start), (String::new(), w.s(64), Align::End)]);
        list.hide_header();
        let hint = Ctl::label(w, ID_HINT, "");
        let preview = Ctl::raw(w, "STATIC", "", 0x0D /* SS_OWNERDRAW */, 0, ID_PREVIEW);
        self.snippets = snippets::load(&self.paths.config_dir.join("snippets.toml"));
        self.ui = Some(Ui { search, list, preview, hint });
        if self.show_on_start {
            self.show_popup(w);
        }
        // Tray icon, hotkey and clipboard listener talk to Explorer/win32k; do them after the
        // window is up so it appears instantly.
        w.handle().signal(MSG_INIT, 0);
    }

    fn on_app(&mut self, w: Win, msg: u32, wparam: WPARAM, lparam: LPARAM) {
        if msg == MSG_INIT {
            self.deferred_init(w);
        } else if msg == MSG_TRAY {
            match (lparam.0 & 0xFFFF) as u32 {
                0x0400 /*NIN_SELECT*/ | 0x0401 /*NIN_KEYSELECT*/ | 0x0202 /*WM_LBUTTONUP*/ => self.show_popup(w),
                0x007B /*WM_CONTEXTMENU*/ | 0x0205 /*WM_RBUTTONUP*/ => self.tray_menu(w),
                _ => {}
            }
        } else if msg == MSG_OCR {
            // SAFETY: MSG_OCR is only posted with this payload type.
            let res = unsafe { lbf_ui::post::take::<Result<String, lbf_ocr::OcrError>>(lparam) };
            match res {
                Ok(text) if !text.trim().is_empty() => self.put_text(w, &text, true),
                Ok(_) => dialogs::message(None, &tr("ocr-empty"), &tr("app-title"), Icon::Info),
                Err(lbf_ocr::OcrError::NoLanguage) => {
                    if dialogs::ask_yes_no(None, &tr("ocr-no-language"), &tr("app-title")) {
                        let _ = lbf_win::process::open_with_shell("ms-settings:regionlanguage");
                    }
                }
                Err(lbf_ocr::OcrError::Failed(e)) => dialogs::message(None, format!("{}\n{e}", tr("ocr-failed")).trim(), &tr("app-title"), Icon::Error),
            }
        } else if msg == MSG_NAV {
            self.on_key(w, wparam.0 as u32, lparam.0);
        } else if msg == self.taskbar_created {
            self.add_tray(w);
        }
    }

    fn on_message(&mut self, w: Win, msg: u32, _wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        if msg == windows::Win32::UI::WindowsAndMessaging::WM_DRAWITEM {
            // SAFETY: WM_DRAWITEM carries DRAWITEMSTRUCT.
            let d = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
            if d.CtlID == ID_PREVIEW as u32 {
                self.paint_preview(d.hDC, d.rcItem);
                return Some(LRESULT(1));
            }
        }
        if msg == WM_CLIPBOARDUPDATE {
            self.capture(w);
            return Some(LRESULT(0));
        }
        None
    }

    fn layout(&mut self, w: Win, client: Rect) {
        self.do_layout(w, client);
    }
    fn on_command(&mut self, w: Win, id: u16, code: u16) {
        match id {
            ID_SEARCH if code == 0x0300 => self.refill(),
            // Enter/Escape routed by IsDialogMessage (e.g. while the list has focus).
            1 => {
                // SAFETY: plain key-state query.
                let shift = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) } < 0;
                self.on_key(w, 0x0D, if shift { 2 } else { 0 });
            }
            2 => self.hide_popup(w),
            _ => {}
        }
    }

    fn on_notify(&mut self, w: Win, nm: &NMHDR, lparam: LPARAM) -> Option<LRESULT> {
        if nm.idFrom != ID_LIST as usize {
            return None;
        }
        match nm.code {
            NM_CUSTOMDRAW => Some(self.ui().list.custom_draw(lparam, None)),
            NM_DBLCLK | NM_RETURN => {
                if let Some(row) = self.selected_row() {
                    self.use_row(w, row, true);
                }
                Some(LRESULT(0))
            }
            NM_RCLICK => {
                self.transform_menu(w);
                Some(LRESULT(1))
            }
            LVN_ITEMCHANGED => {
                // SAFETY: repaint our own preview control.
                unsafe {
                    let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(self.ui().preview.0), None, true);
                }
                None
            }
            LVN_KEYDOWN => {
                // SAFETY: LVN_KEYDOWN carries NMLVKEYDOWN.
                let kd = unsafe { &*(lparam.0 as *const NMLVKEYDOWN) };
                if matches!(kd.wVKey, 0x1B | 0x2D | 0x2E) || kd.wVKey == 0x50 {
                    // SAFETY: plain key-state query.
                    let ctrl = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) } < 0;
                    self.on_key(w, kd.wVKey as u32, ctrl as isize);
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn on_hotkey(&mut self, w: Win, id: i32) {
        if id == HOTKEY_NEXT {
            self.paste_next(w);
        } else if w.is_visible() {
            self.hide_popup(w);
        } else {
            self.show_popup(w);
        }
    }

    fn on_forwarded_args(&mut self, w: Win, _args: Vec<String>) {
        self.show_popup(w);
    }

    fn on_timer(&mut self, w: Win, id: usize) {
        w.kill_timer(id);
        match id {
            TIMER_SAVE => self.save(),
            TIMER_PASTE => {
                lbf_win::input::send_paste();
            }
            // Take Ctrl+V again for the next item; if another program took it meanwhile, end instead of hanging.
            TIMER_NEXT if self.queue.is_active() && !self.take_paste_key(w) => self.stop_queue(w),
            _ => {}
        }
    }

    fn on_activate(&mut self, w: Win, active: bool) {
        if !active && w.is_visible() {
            self.hide_popup(w);
        }
    }

    fn on_close(&mut self, w: Win) -> bool {
        if self.exiting {
            self.save();
            hotkey::unregister(w.hwnd, HOTKEY_ID);
            self.stop_queue(w);
            self.tray = None;
            true
        } else {
            self.hide_popup(w);
            false
        }
    }
}
