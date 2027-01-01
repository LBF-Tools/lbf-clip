# Changelog

## 0.4.1 — 2027-01-01

- **The history is encrypted with your Windows account.** An existing history is encrypted at the first start, and so are copies of
  damaged files. Other accounts, backups and a stolen drive no longer give it away; programs that you run still could.
- Portable copies do not encrypt, because only the same account on the same PC could open the history again.
- A history that cannot be opened (from another account or PC, or damaged) is kept as `history.lbfclip.broken`, and LBF Clip says so.
- Good to know: version 0.4.0 cannot read the encrypted history.

## 0.4.0 — 2027-01-01

- Persian UI: the picture preview was a mirror image.
- Several items at once: Insert marks rows (numbered in the order marked). Enter pastes them joined (texts and paths a
  line each, file lists as one list), Ctrl+Enter — or Enter when a picture is among them — one by one: Ctrl+V is taken
  with RegisterHotKey only while items are waiting (no keyboard hook) and passed on after the next item is on the
  clipboard. Ends after the last item, on a new copy, when the popup opens, or from the tray menu.
- `LBF_CLIP_DRY=1`: the clipboard is neither watched nor read nor written and no key is taken or sent; stderr says what would
  be (tests).
- Checked before the first release (2027-01-01), fixed:
  - a history file that was in use at the start was replaced by an empty one, pinned items included; one damaged item lost all
    older ones;
  - private copies: the marks were checked before the clipboard was opened, so a password copied right after something else
    could be stored; a mistake in `settings.toml` silently switched off your own list of programs;
  - “Clear history” said nothing when the file could not be written, and the items stayed in it;
  - after deleting or pinning an item, or when something was copied meanwhile, the first row was selected: the next Del or
    Enter acted on another item;
  - Enter pasted into whatever window was in front; now only into the one the popup was opened from. The same for text
    recognised in a picture after the popup was closed;
  - each copy froze the program for 0.2 s per screenshot in the history, and a 4K screenshot took 33 MB of memory; pictures
    are now kept compressed;
  - on small or enlarged screens (1366 × 768 at 150 %) opening the popup ended the program;
  - copies made while another program held the clipboard, or while a menu was open, were missed;
  - the tray icon disappeared for good when Explorer was restarted; a right click could open the menu twice;
  - `snippets.toml` with a mistake in it was replaced when a snippet was added or deleted;
  - damaged pictures are refused; the history survives a power cut and shutting down Windows;
  - looks: the selected row can be seen in the dark theme, the keys and messages below the list are no longer cut off, English
    texts in the Persian preview have their punctuation in the right place, pictures are found by their Persian name.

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
