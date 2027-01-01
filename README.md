# LBF Clip

**Fast, private clipboard history for Windows** — part of [LBF Tools](https://github.com/LBF-Tools).

[فارسی](README.fa.md)

- Remembers what you copy: **text, files and images**.
- Press the hotkey (**Win+Alt+V**, or the first free of Ctrl+\` / Ctrl+Alt+V), type to search, **Enter** pastes into the window you were using.
- **Shift+Enter** copies without pasting · **Del** deletes (when the search box is empty) · **Ctrl+P** pins (pinned items are
  never trimmed) · **Esc** closes. Opened with the tray icon instead of the hotkey, Enter only copies.
- Search understands Persian/Arabic letter variants, diacritics and full-width characters (of very long texts the first
  200,000 characters are searched).
- **Paste as…** (Ctrl+Enter, right-click or the menu key): plain text, UPPER/lower/Title case, trimmed, one line, sorted
  or de-duplicated lines, URL and Base64 encode/decode, formatted or compact JSON — only what applies is offered.
  For a **picture**, it offers the **text in the picture**, read by the OCR engine built into Windows (on this PC,
  nothing uploaded).
- **Snippets:** texts you paste often, listed first when they match; Ctrl+S keeps the selected item as one, the tray
  menu opens them for editing (`snippets.toml`). `{date}`, `{time}` and `{datetime}` are filled in when pasted
  (Solar Hijri dates in Persian).
- **Several at once:** mark items with **Insert** in the order you want them. **Enter** pastes them joined, a line each
  (files as one list); **Ctrl+Enter** pastes them **one by one** — each **Ctrl+V** gives the next, ideal for filling in
  forms. It ends after the last item, when you copy something new, or from the tray menu.
- A **preview** of the selection below the list: the whole text, or the picture.
- **Private by design:** copies that password managers and Windows mark as “don't record this” are never stored, nor are
  those made in KeePass, KeePassXC, 1Password, Bitwarden, Enpass, Dashlane or other programs you list. Passwords copied
  from a browser are only recognised when the browser or its add-on marks them. Recording can be paused from the tray
  (until you resume it or start LBF Clip again). It never touches the network.
- Runs quietly in the notification area (~2 MB of memory plus the history, pictures compressed). Optional **Start with
  Windows**.
- English and Persian (right-to-left), light/dark theme.

| Measured (release, x64) | LBF Clip | Budget |
|---|---|---|
| Start → popup visible | ~30 ms | ≤ 50 ms |
| Idle private memory | ~2.1 MB | ≤ 6 MB |
| Program size | ~1.1 MB | ≤ 1.5 MB |

## Data

History: `%LOCALAPPDATA%\LBF\clip\history.lbfclip` (compact binary file; images deflated). It is **encrypted with your
Windows account**: other accounts, backups and a stolen drive do not give it away, but programs that you run could read it.
Only the same account on the same PC can open it, so a **portable copy does not encrypt** its history: it has to work on other
PCs. Snippets and settings are plain text files. It keeps the last 500 items, at most 30 of them pictures; texts over 16 MB and pictures
over 64 MB (uncompressed) are not kept. Deleted and cleared items are removed from the file; *Clear history* keeps pinned items.
If the file is ever damaged, what can be read is kept and a copy is saved as `history.lbfclip.broken` until you clear the
history.

Settings: `%APPDATA%\LBF\clip\settings.toml` (create it if you want to change something, then start LBF Clip again). While it
contains a mistake, recording is paused:

```toml
hotkey = "Win+Alt+V"          # empty = automatic
max_items = 500
max_images = 30
ignore_apps = ["keepass.exe", "keepassxc.exe", "1password.exe", "bitwarden.exe", "enpass.exe", "dashlane.exe"]
```

## Install

Portable: download the zip from [Releases](https://github.com/LBF-Tools/lbf-clip/releases), extract it anywhere and run
`lbfclip.exe`. The program is not signed yet, so Windows SmartScreen may warn on first start; `SHA256SUMS` on the release
page lets you check the download.

## Uninstall

1. Right-click the tray icon, untick **Start with Windows** if it is ticked, then choose **Exit**.
2. Delete the folder you extracted it to.
3. To delete your settings and data too, delete `%APPDATA%\LBF\clip` and `%LOCALAPPDATA%\LBF\clip`, as far as they exist. They hold your clipboard history.

With a file named `portable` next to the program, its data is in the `data` folder there instead. Preferences shared by all LBF
tools are in `%APPDATA%\LBF\common.toml`.

[Code signing policy](https://github.com/LBF-Tools/.github/blob/main/CODE_SIGNING.md) · [Privacy](https://github.com/LBF-Tools/.github/blob/main/PRIVACY.md)

MIT License.
