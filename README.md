# LBF Clip

**Fast, private clipboard history for Windows** — part of [LBF Tools](https://github.com/LBF-Tools).

[فارسی](README.fa.md)

- Remembers what you copy: **text, files and images**.
- Press the hotkey (**Win+Alt+V**, or the first free of Ctrl+\` / Ctrl+Alt+V), type to search, **Enter** pastes into the window you were using.
- **Shift+Enter** copies without pasting · **Del** deletes · **Ctrl+P** pins (pinned items are never trimmed) · **Esc** closes.
- Search understands Persian/Arabic letter variants, diacritics and full-width characters.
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
- **Private by design:** respects the “don't record this” markers that password managers and Windows set, ignores KeePass/1Password/Bitwarden/… by default, can be paused from the tray, never touches the network.
- Runs quietly in the notification area (~2 MB of memory). Optional **Start with Windows**.
- English and Persian (right-to-left), light/dark theme.

| Measured (release, x64) | LBF Clip | Budget |
|---|---|---|
| Start → popup visible | ~30 ms | ≤ 50 ms |
| Idle private memory | ~2.1 MB | ≤ 6 MB |
| Program size | ~1.1 MB | ≤ 1.5 MB |

## Data

History: `%LOCALAPPDATA%\LBF\clip\history.lbfclip` (compact binary file; images deflated).
Settings: `%APPDATA%\LBF\clip\settings.toml`:

```toml
hotkey = "Win+Alt+V"          # empty = automatic
max_items = 500
max_images = 30
ignore_apps = ["keepass.exe", "keepassxc.exe", "1password.exe", "bitwarden.exe"]
```

Planned: encrypted folder sync.

MIT License.
