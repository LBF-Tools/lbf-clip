app-title = LBF Clip
search-cue = Search clipboard history…
hint = Enter paste · Ctrl+Enter paste as… · Shift+Enter copy · Ctrl+S keep as snippet · Ctrl+P pin · Del delete
empty = Nothing here yet — copy something!
paused-banner = Paused — new copies are not recorded
files = { $count ->
    [one] 📁 { $first }
   *[other] 📁 { $first } (+{ $more })
}
image = 🖼 Image { $w } × { $h }
time-now = now
time-min = { $n } min
time-hour = { $n } h
time-day = { $n } d
tray-tip = LBF Clip — { $hotkey }
tray-tip-nohotkey = LBF Clip
menu-show = Show history ({ $hotkey })
menu-show-plain = Show history
menu-pause = Pause recording
menu-resume = Resume recording
menu-clear = Clear history (keeps pinned)
menu-autostart = Start with Windows
menu-lang-system = Language: System default
menu-lang-en = Language: English
menu-lang-fa = Language: فارسی (Persian)
menu-theme-system = Theme: System
menu-theme-light = Theme: Light
menu-theme-dark = Theme: Dark
menu-about = About LBF Clip
menu-exit = Exit
confirm-clear = Delete all unpinned items from the clipboard history?
restart-to-apply = Restart LBF Clip to apply this change.
hotkey-taken = The hotkey { $hotkey } is used by another program. Open the history from the tray icon, or change "hotkey" in { $path }.
snippet = snippet
menu-snippets = Edit snippets…
snippet-example-name = Signature
snippet-example-text = Best regards,
    Sara
    {date}
tf-plain = Paste as plain text
tf-upper = UPPER CASE
tf-lower = lower case
tf-title = Title Case
tf-trim = Trim spaces
tf-one-line = Join into one line
tf-sort = Sort lines
tf-unique = Remove duplicate lines
tf-url-encode = URL-encode
tf-url-decode = URL-decode
tf-b64-encode = Base64-encode
tf-b64-decode = Base64-decode
tf-json-pretty = Format JSON
tf-json-compact = Compact JSON
tf-ocr = Paste the text in this picture (OCR)
ocr-empty = No text was found in the picture.
ocr-no-language = Windows has no text-recognition (OCR) language installed for your languages. Open language settings to add one?
ocr-failed = Text recognition failed.
