# Changelog

## 0.3.0 — unreleased

- Text from pictures: for an image item the Paste as… menu offers "Paste the text in this picture (OCR)" — the CF_DIB is
  read by the new SDK crate `lbf-ocr` (24/32-bit, bottom-up or top-down, standard bit fields; alpha ignored) and
  recognized by `Windows.Media.Ocr` on a worker thread; no language / no text / failure each get a clear message (the
  first offers to open language settings). Exe 0.89 → 1.07 MB; start time unchanged (WinRT entry points live in
  combase, which ole32 already loads).

## 0.2.0 — unreleased

- Paste as… menu with 14 transforms (case, trim, one line, sort, unique lines, URL/Base64 encode/decode, JSON pretty/
  compact — JSON validated with serde_json but re-indented without reordering keys); only applicable transforms that
  change the text are listed.
- Snippets in `snippets.toml` (Ctrl+S to keep an item, Edit snippets… in the tray menu, Del removes), shown first when
  they match; `{date}`/`{time}`/`{datetime}` placeholders in the UI's calendar.
- Preview pane: full text (right-to-left aware) or the image (CF_DIB drawn with halftone scaling).
- `LBF_CLIP_PAUSED=1` starts paused (tests).

## 0.1.0 — unreleased

- Clipboard history for text, file lists and images with de-duplication, pinning and limits.
- Popup with search (script-aware folding), keyboard navigation, paste into the previous window, copy-only, delete, pin.
- Global hotkey with automatic fallback (Win+Alt+V → Ctrl+` → Ctrl+Alt+V) or a custom one in settings.
- Privacy: honours ExcludeClipboardContentFromMonitorProcessing / CanIncludeInClipboardHistory / Clipboard Viewer Ignore, ignore list for password managers, pause.
- Tray menu: show, pause/resume, clear (keeps pinned), start with Windows, language, theme.
- Compact binary history file written atomically; tolerant of truncated files.
- English and Persian UI, light/dark theme.
