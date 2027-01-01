// SPDX-License-Identifier: MIT
//! Tray icon + history popup: snippets first, then the history; "Paste as…" transforms; a preview of the selection;
//! several marked items joined or pasted one by one.

use crate::queue::{self, Queue};
use crate::settings::Settings;
use crate::snippets::{self, Snippet};
use crate::store::{self, Content, History};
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
use windows::Win32::UI::Controls::{
    CDDS_ITEMPREPAINT, CDIS_FOCUS, CDIS_SELECTED, DRAWITEMSTRUCT, LVN_ITEMCHANGED, LVN_KEYDOWN, NM_CUSTOMDRAW, NM_DBLCLK, NM_RCLICK, NM_RETURN, NMLVCUSTOMDRAW,
    NMLVKEYDOWN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOTOWNER, GetAncestor, GetClassNameW, GetForegroundWindow, IsWindow, SetForegroundWindow, WM_CLIPBOARDUPDATE, WM_ENDSESSION,
};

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
const TIMER_CAPTURE: usize = 4;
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
    /// `LBF_CLIP_DRY=1`: the clipboard is neither watched nor read nor written, no key is taken or sent; stderr says what
    /// would be (tests).
    dry: bool,
    paused: bool,
    /// Clipboard sequence number that was dealt with: recorded, skipped, or written by ourselves.
    seen: u32,
    /// How often to try again when another program keeps the clipboard open.
    capture_tries: u32,
    /// Window that was active when the popup opened (paste target).
    target: isize,
    /// How often to look again whether the target is in front, before giving up pasting.
    paste_tries: u32,
    /// The text recognition whose result is waited for; ended when the popup closes.
    ocr: Option<u32>,
    ocr_count: u32,
    /// The history file could not be read yet (in use?); it must not be replaced.
    unread: bool,
    save_failed: bool,
    /// `settings.toml` cannot be understood, so the list of programs to ignore is unknown.
    settings_damaged: bool,
    snippets_damaged: bool,
    exiting: bool,
    show_on_start: bool,
}

impl App {
    fn new(paths: AppPaths, common: CommonSettings, background: bool) -> App {
        let settings: Settings = cfg::load(&paths.settings_file());
        let settings_damaged = crate::settings::damaged(&paths.settings_file());
        let (history, unread) = match History::load(&paths.data_dir.join("history.lbfclip"), !paths.portable) {
            Ok(h) => (h, false),
            Err(_) => (History::default(), true),
        };
        App {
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
            // Without the settings nobody knows which programs must not be recorded.
            paused: settings_damaged || std::env::var("LBF_CLIP_PAUSED").is_ok_and(|v| v == "1"),
            seen: 0,
            capture_tries: 0,
            target: 0,
            paste_tries: 0,
            ocr: None,
            ocr_count: 0,
            unread,
            save_failed: false,
            settings_damaged,
            snippets_damaged: false,
            exiting: false,
            show_on_start: !background,
        }
    }
}

pub fn run(paths: AppPaths, common: CommonSettings, background: bool) {
    let app = App::new(paths, common, background);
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
            // Only as much as is shown: the text may be megabytes long.
            let mut chars = t.split_whitespace().flat_map(|w| std::iter::once(' ').chain(w.chars())).skip(1);
            let mut one: String = chars.by_ref().take(160).collect();
            if chars.next().is_some() {
                one.push('…');
            }
            own_direction(&one)
        }
        Content::Files(f) => {
            let first = f.first().map(|p| p.trim_end_matches('\\').rsplit('\\').next().unwrap_or(p)).unwrap_or_default();
            tr_args("files", &[("first", Arg::Str(lbf_i18n::ltr(first))), ("more", Arg::Str(num(f.len().saturating_sub(1)))), ("count", Arg::from(f.len()))])
        }
        Content::Image { width, height, .. } => tr_args("image", &[("w", Arg::Str(num(width))), ("h", Arg::Str(num(height)))]),
    }
}

/// Whether the first strong letter is right-to-left (Persian, Arabic, Hebrew).
fn starts_rtl(s: &str) -> bool {
    s.chars().find(|c| c.is_alphabetic()).is_some_and(|c| matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF))
}

/// Shows a text in its own reading direction inside a list of the other one, so that punctuation stays in its place.
fn own_direction(s: &str) -> String {
    match (starts_rtl(s), lbf_i18n::is_rtl()) {
        (false, true) => lbf_i18n::ltr(s),
        (true, false) => format!("\u{202B}{s}\u{202C}"),
        _ => s.to_string(),
    }
}

/// Where the popup goes: around the mouse pointer, inside the work area and never larger than it.
fn popup_rect((cx, cy): (i32, i32), area: Rect, (w, h): (i32, i32)) -> Rect {
    let (w, h) = (w.min(area.w), h.min(area.h));
    Rect::new((cx - w / 2).clamp(area.x, area.right() - w), (cy - h / 3).clamp(area.y, area.bottom() - h), w, h)
}

/// Whether what is on the clipboard now must not be recorded: password managers and Windows mark such copies.
/// The clipboard has to be open already, or something else could be there by the time it is read.
fn is_private(c: &Opened) -> bool {
    let marked = |name: &str| clipboard::has_format(clipboard::register_format(name));
    if marked("ExcludeClipboardContentFromMonitorProcessing") || marked("Clipboard Viewer Ignore") {
        return true;
    }
    let allowed = clipboard::register_format("CanIncludeInClipboardHistory");
    // A mark that cannot be read counts as “no”.
    clipboard::has_format(allowed) && c.get_bytes(allowed).is_none_or(|b| b.iter().take(4).all(|x| *x == 0))
}

/// Program that made the copy. Some do not say who owns the clipboard; then it is most likely the active window.
fn copied_by() -> Option<String> {
    clipboard::owner_process_name().or_else(|| {
        let mut pid = 0u32;
        // SAFETY: plain window queries.
        unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
        lbf_win::process::image_name(pid)
    })
}

/// What is on the clipboard, in the form it is kept. None: nothing to record.
fn read_clipboard(c: &Opened, settings: &Settings) -> Option<Raw> {
    if is_private(c) || copied_by().is_some_and(|app| settings.ignores(&app)) {
        return None;
    }
    if clipboard::has_format(CF_HDROP) {
        c.get_files().map(|f| Raw::Ready(Content::Files(f)))
    } else if clipboard::has_format(CF_UNICODETEXT) {
        c.get_text().and_then(Content::text).map(Raw::Ready)
    } else if clipboard::has_format(CF_DIB) {
        c.get_bytes(CF_DIB).map(Raw::Picture)
    } else {
        None
    }
}

/// A picture is compressed only after the clipboard is closed again: others wait for it.
enum Raw {
    Ready(Content),
    Picture(Vec<u8>),
}

/// The same program window, or a dialog of it.
fn same_window(a: HWND, b: HWND) -> bool {
    // SAFETY: plain window queries.
    a == b || unsafe { GetAncestor(a, GA_ROOTOWNER) == GetAncestor(b, GA_ROOTOWNER) && IsWindow(Some(a)).as_bool() }
}

/// The taskbar and its overflow area: in front after a click on the tray icon, but nothing can be pasted there.
fn is_taskbar(h: HWND) -> bool {
    let mut buf = [0u16; 64];
    // SAFETY: valid buffer.
    let n = unsafe { GetClassNameW(h, &mut buf) }.max(0) as usize;
    matches!(
        String::from_utf16_lossy(&buf[..n]).as_str(),
        "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "NotifyIconOverflowWindow" | "TopLevelWindowForOverflowXamlIsland"
    )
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
    let Some(store::DibLayout { width: w, height: h, start: off, .. }) = store::dib_layout(dib) else { return };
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
        if self.paused {
            return tr("tray-tip-paused");
        }
        match self.hotkey_label() {
            Some(h) => tr_args("tray-tip", &[("hotkey", Arg::from(h))]),
            None => tr("tray-tip-nohotkey"),
        }
    }

    fn add_tray(&mut self, w: Win) {
        let icon = window::app_icon(true, w.dpi());
        match &self.tray {
            // Explorer started anew. (A new `TrayIcon` in place of the old one would be removed by it.)
            Some(t) => t.readd(icon, &self.tray_tip()),
            None => self.tray = Some(TrayIcon::add(w.hwnd, 1, MSG_TRAY, icon, &self.tray_tip())),
        }
    }

    fn update_tip(&self) {
        if let Some(t) = &self.tray {
            t.update(None, Some(&self.tray_tip()));
        }
    }

    fn schedule_save(&self, w: Win) {
        w.set_timer(TIMER_SAVE, 1500);
    }

    fn history_path(&self) -> std::path::PathBuf {
        self.paths.data_dir.join("history.lbfclip")
    }

    /// The history file was in use when we started: takes in what is in it before it is replaced.
    fn read_late(&mut self) -> bool {
        if self.unread
            && let Ok(old) = History::load(&self.history_path(), !self.paths.portable)
        {
            self.history.locked |= old.locked;
            self.history.append(old);
            self.history.trim(self.settings.max_items, self.settings.max_images);
            self.unread = false;
        }
        !self.unread
    }

    fn save(&mut self, w: Win) -> bool {
        let ok = self.read_late() && self.history.save(&self.history_path(), !self.paths.portable).is_ok();
        if ok {
            self.save_failed = false;
        } else {
            // Say it once, and try again.
            if !self.save_failed
                && let Some(t) = &self.tray
            {
                t.notify(&tr("app-title"), &tr("save-failed"));
            }
            self.save_failed = true;
            w.set_timer(TIMER_SAVE, 10_000);
        }
        ok
    }

    fn clear(&mut self, w: Win) {
        self.stop_queue(w);
        self.marks.clear();
        let read = self.read_late();
        self.history.clear_unpinned();
        let broken = store::broken_copy(&self.history_path());
        let gone = !broken.exists() || std::fs::remove_file(&broken).is_ok();
        self.history.locked &= !gone;
        if !(read && self.save(w) && gone) {
            dialogs::message(None, &tr("clear-failed"), &tr("app-title"), Icon::Error);
        }
        self.refill(false);
    }

    fn capture(&mut self, w: Win) {
        if self.dry || clipboard::sequence_number() == self.seen {
            return;
        }
        // Something new was copied: that is what Ctrl+V should paste now.
        self.stop_queue(w);
        if self.paused {
            self.seen = clipboard::sequence_number();
            return;
        }
        let raw = {
            let Some(c) = Opened::open(Some(w.hwnd)) else {
                // Another program keeps it open. Its content is still new, so look again soon.
                if self.capture_tries < 10 {
                    self.capture_tries += 1;
                    w.set_timer(TIMER_CAPTURE, 300);
                }
                return;
            };
            self.capture_tries = 0;
            let raw = read_clipboard(&c, &self.settings);
            self.seen = clipboard::sequence_number();
            raw
        };
        let content = match raw {
            Some(Raw::Ready(c)) => Some(c),
            Some(Raw::Picture(dib)) => Content::image_from_dib(&dib),
            None => None,
        };
        if let Some(content) = content
            && self.history.add(content, now(), self.settings.max_items, self.settings.max_images)
        {
            self.schedule_save(w);
            if w.is_visible() {
                self.refill(true);
            }
        }
    }

    /// Fills the list. With `keep` the selected row stays selected (or the one that took its place), so that the next key
    /// acts on what the user sees; otherwise the first one is.
    fn refill(&mut self, keep: bool) {
        let ui = self.ui();
        let at = if keep { ui.list.selected().first().copied() } else { None };
        let selected = at.and_then(|r| self.shown.get(r as usize).copied());
        let q = ui.search.text();
        let terms = q.trim().to_string();
        let hit = |s: &str| terms.is_empty() || lbf_text::matches_all_terms(&lbf_text::fold(s), &terms);
        // Snippets first (when they match), then the history.
        let mut shown: Vec<Row> =
            self.snippets.iter().enumerate().filter(|(_, s)| hit(&format!("{} {}", s.name, s.text))).map(|(i, _)| Row::Snippet(i)).collect();
        // Pictures are also found by what they are called in the list.
        let hit_item = |c: &Content| hit(&c.search_text()) || (matches!(c, Content::Image { .. }) && hit(&preview(c)));
        shown.extend(self.history.items.iter().filter(|i| hit_item(&i.content)).map(|i| Row::Item(i.id)));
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
            let row = selected.and_then(|s| shown.iter().position(|r| *r == s)).map(|r| r as i32).or(at).unwrap_or(0);
            ui.list.select_only(row.min(shown.len() as i32 - 1));
        }
        let hint = if !self.marks.is_empty() {
            let key = if queue::joined(&self.marked()).is_some() { "hint-marked" } else { "hint-marked-picture" };
            tr_args(key, &[("n", Arg::Str(num(self.marks.len())))])
        } else if self.settings_damaged {
            tr_args("settings-damaged", &[("path", Arg::Str(lbf_i18n::ltr(&self.paths.settings_file().display().to_string())))])
        } else if self.paused {
            tr("paused-banner")
        } else if self.save_failed {
            tr("save-failed")
        } else if self.hotkey.is_none() && self.settings.hotkey.trim().is_empty() {
            tr("hotkey-none")
        } else if self.hotkey.is_none() {
            tr_args(
                "hotkey-taken",
                &[("hotkey", Arg::from(self.settings.hotkey.clone())), ("path", Arg::from(self.paths.config_dir.join("settings.toml").display().to_string()))],
            )
        } else if self.history.locked {
            tr("history-locked-short")
        } else if self.history.items.is_empty() {
            tr("empty")
        } else {
            tr("hint")
        };
        ui.hint.set_text(&hint);
        let bad = self.paused || self.settings_damaged || self.save_failed;
        ui.hint.set_color(Some(if bad && self.marks.is_empty() { TextColor::Bad } else { TextColor::Muted }));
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
        self.refill(true);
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
        self.update_tip();
        if !self.dry
            && let Some(t) = &self.tray
        {
            t.notify(&tr("app-title"), &tr_args("queue-started", &[("n", Arg::Str(num(self.queue.left())))]));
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
        self.update_tip();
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
        self.update_tip();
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
            && let Some(picture @ Content::Image { .. }) = self.history.get(id).map(|i| i.content.clone())
        {
            let label = tr("tf-ocr");
            let chosen = tray::popup_menu(w.hwnd, &[Some((MENU_OCR, label.as_str()))]);
            self.capture(w);
            if chosen == Some(MENU_OCR) {
                self.ocr_count += 1;
                self.ocr = Some(self.ocr_count);
                let (h, n) = (w.handle(), self.ocr_count);
                std::thread::spawn(move || {
                    let _com = lbf_win::com::ComGuard::mta();
                    let res = match picture.dib().and_then(|d| lbf_ocr::dib_pixels(&d)) {
                        Some((pw, ph, px)) => lbf_ocr::recognize(pw, ph, &px),
                        None => Err(lbf_ocr::OcrError::Failed(String::new())),
                    };
                    h.post(MSG_OCR, (n, res));
                });
            }
            return;
        }
        let Some(text) = self.row_text(row) else { return };
        let options: Vec<(Transform, String)> =
            transform::ALL.iter().filter_map(|t| transform::apply(*t, &text).filter(|r| *t == Transform::Plain || *r != text).map(|r| (*t, r))).collect();
        let labels: Vec<Option<(u16, String)>> = options.iter().enumerate().map(|(i, (t, _))| Some((MENU_TF_BASE + i as u16, tr(t.key())))).collect();
        let refs: Vec<tray::MenuItem> = labels.iter().map(|i| i.as_ref().map(|(id, s)| (*id, s.as_str()))).collect();
        let chosen = tray::popup_menu(w.hwnd, &refs);
        // What was copied while the menu was open.
        self.capture(w);
        if let Some(c) = chosen
            && let Some((_, result)) = options.get((c - MENU_TF_BASE) as usize)
        {
            self.put_text(w, result, true);
        }
    }

    /// Keeps the selected text as a snippet (named after its first line).
    fn save_snippet(&mut self, w: Win) {
        let Some(row @ Row::Item(_)) = self.selected_row() else { return };
        let Some(text) = self.row_text(row) else { return };
        if self.snippets.iter().any(|s| s.text == text) {
            return;
        }
        let mut list = self.snippets.clone();
        list.push(Snippet { name: snippets::name_for(&text), text });
        self.set_snippets(w, list);
        self.refill(true);
    }

    /// Takes over a changed list of snippets if it could be saved, and says so if not.
    fn set_snippets(&mut self, w: Win, list: Vec<Snippet>) {
        let path = self.snippets_path();
        // A file with a typing mistake is not replaced: its other snippets would be lost.
        if self.snippets_damaged || snippets::save(&path, &list).is_err() {
            let key = if self.snippets_damaged { "snippets-damaged" } else { "snippets-not-saved" };
            let path = lbf_i18n::ltr(&path.display().to_string());
            dialogs::message(Some(w.hwnd), &tr_args(key, &[("path", Arg::Str(path))]), &tr("app-title"), Icon::Error);
            return;
        }
        self.snippets = list;
    }

    fn load_snippets(&mut self) {
        let path = self.snippets_path();
        self.snippets = snippets::load(&path);
        self.snippets_damaged = crate::settings::damaged(&path);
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
            self.paste_tries = 10;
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
        // Before the clipboard is emptied: a picture that cannot be unpacked must not cost what is there.
        let dib = content.dib();
        if dib.is_none() && matches!(content, Content::Image { .. }) {
            return false;
        }
        let done = {
            let Some(c) = Opened::open(Some(w.hwnd)) else { return false };
            c.empty()
                && match content {
                    Content::Text(t) => c.set_text(t),
                    Content::Files(f) => c.set_files(f) && c.set_text(&f.join("\r\n")),
                    Content::Image { .. } => dib.is_some_and(|d| c.set_bytes(CF_DIB, &d)),
                }
        };
        self.seen = clipboard::sequence_number();
        done
    }

    /// Back to the window the popup was opened from.
    fn activate_target(&self) -> bool {
        let target = HWND(self.target as *mut _);
        // SAFETY: plain window queries/activation.
        unsafe {
            if self.dry || self.target == 0 || !IsWindow(Some(target)).as_bool() {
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
                    Some(c @ Content::Image { .. }) => Some(c),
                    _ => None,
                },
                Row::Snippet(_) => None,
            };
            if let Some(picture) = image {
                if let Some(dib) = picture.dib() {
                    draw_dib(dc, &dib, inner);
                }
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
        if is_taskbar(fg) {
            self.target = 0;
        } else if fg != w.hwnd {
            self.target = fg.0 as isize;
        }
        let at = window::cursor_pos();
        let area = window::work_area_at(at.0, at.1);
        // Twice: moving it to another screen may have changed its scale.
        for _ in 0..2 {
            w.set_bounds(popup_rect(at, area, (w.s(460), w.s(520))));
        }
        // Edited in a text editor meanwhile? Read them again.
        self.load_snippets();
        self.ui().search.set_text("");
        self.refill(false);
        self.do_layout(w, w.client_rect());
        if window::no_activate() {
            window::show(w);
        } else {
            w.set_visible(true);
            w.activate();
        }
        self.ui().search.focus();
    }

    fn hide_popup(&mut self, w: Win) {
        // A text still being recognised was for the window that was active then.
        self.ocr = None;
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

    /// Paints the selected row ourselves in the dark theme: the keyboard stays in the search box, and Windows shows the
    /// selection of a list without the keyboard almost in the colour of the background there.
    fn mark_selection(&self, lparam: LPARAM) {
        // SAFETY: NM_CUSTOMDRAW from a list view carries NMLVCUSTOMDRAW.
        let cd = unsafe { &mut *(lparam.0 as *mut NMLVCUSTOMDRAW) };
        if lbf_ui::theme::is_dark() && cd.nmcd.dwDrawStage == CDDS_ITEMPREPAINT && self.ui().list.selected().contains(&(cd.nmcd.dwItemSpec as i32)) {
            cd.nmcd.uItemState &= !(CDIS_SELECTED | CDIS_FOCUS);
            cd.clrTextBk = windows::Win32::Foundation::COLORREF(0x0070_4A20);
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
            0x53 if ctrl => self.save_snippet(w),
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
                    self.refill(true);
                }
                Some(Row::Snippet(i)) => {
                    let mut list = self.snippets.clone();
                    list.remove(i);
                    // The rows below it moved up.
                    self.marks.retain(|m| !matches!(m, Row::Snippet(_)));
                    self.set_snippets(w, list);
                    self.refill(true);
                }
                None => {}
            },
            0x50 if ctrl => {
                if let Some(id) = self.selected_id() {
                    self.history.toggle_pin(id);
                    self.schedule_save(w);
                    self.refill(true);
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
        let choice = tray::popup_menu(w.hwnd, &refs);
        // Copies made while the menu was open were not reported; deal with them before recording is paused or resumed.
        self.capture(w);
        let Some(choice) = choice else { return };
        match choice {
            MENU_STOP_QUEUE => self.stop_queue(w),
            MENU_SHOW => self.show_popup(w),
            MENU_PAUSE => {
                self.paused = !self.paused;
                self.update_tip();
            }
            MENU_CLEAR => {
                if dialogs::ask_yes_no(None, &tr("confirm-clear"), &tr("app-title")) {
                    self.clear(w);
                }
            }
            MENU_AUTOSTART => Self::set_autostart(!Self::autostart_enabled()),
            MENU_SNIPPETS => {
                let p = self.snippets_path();
                if !p.exists() {
                    self.snippets_damaged = false;
                    self.set_snippets(w, vec![Snippet { name: tr("snippet-example-name"), text: tr("snippet-example-text") }]);
                }
                let _ = lbf_win::process::open_with_shell(&p.display().to_string());
            }
            MENU_LANG_SYS | MENU_LANG_EN | MENU_LANG_FA => {
                // Another LBF tool may have changed these settings meanwhile.
                self.common = cfg::load(&self.paths.common_file);
                self.common.language = match choice {
                    MENU_LANG_EN => Some("en".into()),
                    MENU_LANG_FA => Some("fa".into()),
                    _ => None,
                };
                let _ = cfg::save(&self.paths.common_file, &self.common);
                dialogs::message(None, &tr("restart-to-apply"), &tr("app-title"), Icon::Info);
            }
            MENU_THEME_SYS | MENU_THEME_LIGHT | MENU_THEME_DARK => {
                self.common = cfg::load(&self.paths.common_file);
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
        if !self.dry {
            // What is there already was copied before we were asked to watch.
            self.seen = clipboard::sequence_number();
            clipboard::add_listener(w.hwnd);
        }
        self.add_tray(w);
        if self.settings_damaged
            && let Some(t) = &self.tray
        {
            let path = lbf_i18n::ltr(&self.paths.settings_file().display().to_string());
            t.notify(&tr("app-title"), &tr_args("settings-damaged", &[("path", Arg::Str(path))]));
        }
        if self.history.plain {
            self.schedule_save(w); // written by an older version: encrypted from now on
        }
        if self.history.locked
            && let Some(t) = &self.tray
        {
            let path = lbf_i18n::ltr(&store::broken_copy(&self.history_path()).display().to_string());
            t.notify(&tr("app-title"), &tr_args("history-locked", &[("path", Arg::Str(path))]));
        }
        // The user's choice first, then well-known free-ish combinations. Never block startup.
        let candidates: Vec<Hotkey> = if self.settings.hotkey.trim().is_empty() {
            ["Win+Alt+V", "Ctrl+`", "Ctrl+Alt+V"].iter().filter_map(|s| Hotkey::parse(s)).collect()
        } else {
            Hotkey::parse(&self.settings.hotkey).into_iter().collect()
        };
        self.hotkey = candidates.into_iter().find(|hk| self.dry || hotkey::register(w.hwnd, HOTKEY_ID, *hk));
        self.update_tip();
        if w.is_visible() {
            self.refill(true);
        }
    }

    fn do_layout(&mut self, w: Win, client: Rect) {
        let Some(ui) = &self.ui else { return };
        let mut f = Flow::new(client, w.dpi(), 8, 6);
        let width = f.remaining();
        f.place_edit(&ui.search, width);
        f.newline();
        let prev_h = f.s(96);
        // The messages about problems are longer than the list of keys.
        let hint_h = f.s(18) * if ui.hint.text().chars().count() > 130 { 4 } else { 2 };
        let list_h = (client.h - f.y - hint_h - prev_h - f.gap * 2 - f.s(8)).max(f.s(60));
        f.place_fill(&ui.list.ctl(), list_h);
        f.newline();
        f.place_fill(&ui.preview, prev_h);
        f.newline();
        f.place_fill(&ui.hint, hint_h);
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
        // Several lines, unlike `Ctl::label`.
        let hint = Ctl::raw(w, "STATIC", "", 0x80 /* SS_NOPREFIX */, 0, ID_HINT);
        let preview = Ctl::raw(w, "STATIC", "", 0x0D /* SS_OWNERDRAW */, 0, ID_PREVIEW);
        // Not mirrored: the text decides its direction (`paint_preview`), not the language of the program.
        preview.set_ltr();
        self.ui = Some(Ui { search, list, preview, hint });
        self.load_snippets();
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
                // Each click arrives as WM_xBUTTONUP too; the second one would open the menu again after it was closed.
                0x0400 /*NIN_SELECT*/ | 0x0401 /*NIN_KEYSELECT*/ => self.show_popup(w),
                0x007B /*WM_CONTEXTMENU*/ => self.tray_menu(w),
                _ => {}
            }
        } else if msg == MSG_OCR {
            // SAFETY: MSG_OCR is only posted with this payload type.
            let (n, res) = unsafe { lbf_ui::post::take::<(u32, Result<String, lbf_ocr::OcrError>)>(lparam) };
            if self.ocr != Some(n) {
                return;
            }
            self.ocr = None;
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

    fn on_message(&mut self, w: Win, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        if msg == windows::Win32::UI::WindowsAndMessaging::WM_DRAWITEM {
            // SAFETY: WM_DRAWITEM carries DRAWITEMSTRUCT.
            let d = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
            if d.CtlID == ID_PREVIEW as u32 {
                self.paint_preview(d.hDC, d.rcItem);
                return Some(LRESULT(1));
            }
        }
        if msg == WM_ENDSESSION && wparam.0 != 0 {
            // Windows shuts down and does not wait for the timer.
            self.save(w);
        }
        if msg == WM_CLIPBOARDUPDATE {
            self.capture_tries = 0;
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
            ID_SEARCH if code == 0x0300 => self.refill(false),
            // Enter/Escape routed by IsDialogMessage (e.g. while the list has focus).
            1 if code == 0 => {
                // SAFETY: plain key-state query.
                let held = |vk| unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(vk) } < 0;
                self.on_key(w, 0x0D, held(0x11) as isize | (held(0x10) as isize) << 1);
            }
            2 if code == 0 => self.hide_popup(w),
            _ => {}
        }
    }

    fn on_notify(&mut self, w: Win, nm: &NMHDR, lparam: LPARAM) -> Option<LRESULT> {
        if nm.idFrom != ID_LIST as usize {
            return None;
        }
        match nm.code {
            NM_CUSTOMDRAW => {
                let r = self.ui().list.custom_draw(lparam, None);
                self.mark_selection(lparam);
                Some(r)
            }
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
                if matches!(kd.wVKey, 0x1B | 0x2D | 0x2E | 0x50 | 0x53 | 0x5D) {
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
            TIMER_SAVE => {
                self.save(w);
            }
            TIMER_CAPTURE => self.capture(w),
            // Only into the window it was meant for: another one may have come to the front meanwhile.
            TIMER_PASTE => {
                // SAFETY: plain query.
                if same_window(unsafe { GetForegroundWindow() }, HWND(self.target as *mut _)) {
                    lbf_win::input::send_paste();
                } else if self.paste_tries > 0 {
                    self.paste_tries -= 1;
                    w.set_timer(TIMER_PASTE, 40);
                }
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
            self.save(w);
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

/// Recording and pasting with a real clipboard, but not the user's: every window station has its own one. The test starts
/// itself again as a process of its own, which moves to a new window station before it touches a clipboard.
#[cfg(test)]
mod clipboard_tests {
    use super::*;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::CountClipboardFormats;
    use windows::Win32::System::StationsAndDesktops::*;
    use windows::core::{PCWSTR, w};

    struct Plain;
    impl Handler for Plain {}

    /// Leaves the clipboard as empty as it was, also when the test fails.
    struct OwnClipboard;
    impl Drop for OwnClipboard {
        fn drop(&mut self) {
            if let Some(c) = Opened::open(None) {
                c.empty();
            }
        }
    }

    /// Moves this process away from the user's window station, to the one Windows has for programs without a screen. None
    /// when that is not possible or somebody else has something on the clipboard there.
    fn leave_the_users_clipboard() -> Option<OwnClipboard> {
        // SAFETY: valid strings and out-buffers; the handles stay open until the process ends.
        unsafe {
            let station = CreateWindowStationW(PCWSTR::null(), 0, 0x37F /* WINSTA_ALL_ACCESS */, None).ok()?;
            SetProcessWindowStation(station).ok()?;
            let desktop = CreateDesktopW(w!("test"), PCWSTR::null(), None, DESKTOP_CONTROL_FLAGS(0), 0x1FF, None).ok()?;
            SetThreadDesktop(desktop).ok()?;
            let mut name = [0u16; 64];
            let now = GetProcessWindowStation().ok()?;
            GetUserObjectInformationW(HANDLE(now.0), UOI_NAME, Some(name.as_mut_ptr() as *mut _), 128, None).ok()?;
            let name = lbf_win::from_wide(&name);
            assert!(!name.eq_ignore_ascii_case("WinSta0") && !name.is_empty(), "still in {name}");
            (CountClipboardFormats() == 0).then_some(OwnClipboard)
        }
    }

    #[test]
    fn recording_with_a_clipboard_of_our_own() {
        let exe = std::env::current_exe().unwrap();
        let out = std::process::Command::new(exe).args(["--exact", "gui::clipboard_tests::inside", "--ignored", "--nocapture"]).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success() && text.contains("1 passed"), "{text}");
    }

    #[test]
    #[ignore = "started by the test above"]
    fn inside() {
        let Some(_own) = leave_the_users_clipboard() else {
            eprintln!("no clipboard of our own here; skipped");
            return;
        };
        let dir = std::env::temp_dir().join(format!("lbfclip-station-{}", std::process::id()));
        let paths = AppPaths { portable: true, config_dir: dir.clone(), data_dir: dir.clone(), common_file: dir.join("common.toml") };
        let mut app = App::new(paths, CommonSettings::default(), true);
        assert!(!app.dry && !app.paused);
        let w = window::create(WindowSpec { class: "LBF.Clip.Test".into(), main: false, ..Default::default() }, Box::new(Plain)).unwrap();
        let copy = |owner: Option<HWND>, text: &str, mark: Option<(&str, &[u8])>| {
            let c = Opened::open(owner).unwrap();
            assert!(c.empty() && c.set_text(text));
            if let Some((name, data)) = mark {
                assert!(c.set_bytes(clipboard::register_format(name), data));
            }
        };
        let texts = |a: &App| a.history.items.iter().map(|i| i.content.search_text().into_owned()).collect::<Vec<_>>();

        copy(None, "one", None);
        app.capture(w);
        app.capture(w);
        assert_eq!(texts(&app), ["one"]);

        // Marked as private in each of the known ways.
        copy(None, "secret 1", Some(("ExcludeClipboardContentFromMonitorProcessing", &[0])));
        app.capture(w);
        copy(None, "secret 2", Some(("Clipboard Viewer Ignore", &[1])));
        app.capture(w);
        copy(None, "secret 3", Some(("CanIncludeInClipboardHistory", &[0, 0, 0, 0])));
        app.capture(w);
        copy(None, "allowed", Some(("CanIncludeInClipboardHistory", &[1, 0, 0, 0])));
        app.capture(w);
        assert_eq!(texts(&app), ["allowed", "one"]);

        // Pause: not then, and not afterwards either.
        app.paused = true;
        copy(None, "secret 4", None);
        app.capture(w);
        app.paused = false;
        app.capture(w);
        assert_eq!(texts(&app), ["allowed", "one"]);

        // A program on the list (this one).
        let me = lbf_win::process::current_exe().file_name().unwrap().to_string_lossy().into_owned();
        app.settings.ignore_apps.push(me.to_uppercase());
        copy(Some(w.hwnd), "secret 5", None);
        app.capture(w);
        app.settings.ignore_apps.pop();
        assert_eq!(texts(&app), ["allowed", "one"]);

        // What we put there ourselves is not recorded, and arrives complete.
        let mut dib = vec![0u8; 40 + 16];
        for (at, v) in [(0, 40u8), (4, 2), (8, 2), (12, 1), (14, 32), (50, 99)] {
            dib[at] = v;
        }
        for c in [Content::Text("سلام".into()), Content::Files(vec![r"C:\a b".into()]), Content::image_from_dib(&dib).unwrap()] {
            assert!(app.write(w, &c));
            app.capture(w);
            assert_eq!(app.history.items.len(), 2);
            let c2 = match read_clipboard(&Opened::open(None).unwrap(), &app.settings).unwrap() {
                Raw::Ready(c) => c,
                Raw::Picture(d) => Content::image_from_dib(&d).unwrap(),
            };
            assert_eq!(c2, c);
        }
        // A picture that cannot be unpacked leaves the clipboard alone.
        assert!(!app.write(w, &Content::Image { width: 1, height: 1, raw_len: 99, packed: vec![1, 2, 3] }));
        assert!(clipboard::has_format(CF_DIB));

        // Copying something new ends pasting one by one, also when it is private.
        app.queue = Queue::new(vec![Content::Text("x".into())]);
        copy(None, "secret 6", Some(("Clipboard Viewer Ignore", &[1])));
        app.capture(w);
        assert!(!app.queue.is_active());

        // Nothing private reached the file; clearing empties it.
        assert!(app.save(w));
        let file = std::fs::read(app.history_path()).unwrap();
        assert!(!file.windows(6).any(|w| w == b"secret") && file.windows(7).any(|w| w == b"allowed"));
        // Dry mode does not even look.
        app.dry = true;
        copy(None, "dry", None);
        app.capture(w);
        assert_eq!(texts(&app), ["allowed", "one"]);
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_popup_fits_on_small_screens() {
        // 1366 × 768 at 150 %: the popup would be higher than the screen, which ended the program.
        let area = Rect::new(0, 0, 1366, 720);
        assert_eq!(popup_rect((700, 700), area, (690, 780)), Rect::new(355, 0, 690, 720));
        // A screen left of the main one, pointer in its corner.
        let left = Rect::new(-1920, 0, 1920, 1040);
        assert_eq!(popup_rect((-1920, 1039), left, (460, 520)), Rect::new(-1920, 520, 460, 520));
    }

    #[test]
    fn previews_are_short() {
        assert_eq!(preview(&Content::Text(" a \r\n b\tc ".into())), "a b c");
        let long = preview(&Content::Text("word ".repeat(1_000_000)));
        assert_eq!(long.chars().count(), 161);
        assert!(long.ends_with('…'));
        assert_eq!(preview(&Content::Text("x".repeat(160))).chars().count(), 160);
    }
}
