// SPDX-License-Identifier: MIT
//! LBF Clip settings (`%APPDATA%\LBF\clip\settings.toml`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Global hotkey that opens the history (e.g. `Win+Alt+V`). Empty = first free of
    /// Win+Alt+V, Ctrl+`, Ctrl+Alt+V.
    pub hotkey: String,
    pub max_items: usize,
    pub max_images: usize,
    /// Never record copies made by these programs (lower-case exe names).
    pub ignore_apps: Vec<String>,
}

impl Settings {
    /// Whether copies made by this program must not be recorded. Works for `KeePass` and `keepass.exe`.
    pub fn ignores(&self, app: &str) -> bool {
        let name = |s: &str| {
            let s = s.trim().to_lowercase();
            s.strip_suffix(".exe").map(str::to_string).unwrap_or(s)
        };
        let app = name(app);
        self.ignore_apps.iter().any(|a| name(a) == app)
    }
}

/// True when a settings file is there but cannot be read or understood, after it was loaded: `lbf_core` then works with the
/// defaults and keeps a copy as `….toml.broken`.
pub fn damaged(path: &std::path::Path) -> bool {
    match std::fs::read(path) {
        Ok(b) => std::fs::read(path.with_extension("toml.broken")).is_ok_and(|kept| kept == b),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            hotkey: String::new(),
            max_items: 500,
            max_images: 30,
            ignore_apps: ["keepass.exe", "keepassxc.exe", "1password.exe", "bitwarden.exe", "enpass.exe", "dashlane.exe"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_to_ignore() {
        let s = Settings { ignore_apps: vec!["KeePass".into(), " Bank.EXE ".into()], ..Settings::default() };
        assert!(s.ignores("keepass.exe") && s.ignores("bank.exe"));
        assert!(!s.ignores("keepassxc.exe") && !s.ignores("notepad.exe"));
        assert!(Settings::default().ignores("Bitwarden.exe"));
    }

    #[test]
    fn a_typing_mistake_in_the_settings_is_noticed() {
        let d = std::env::temp_dir().join(format!("lbfclip-settings-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("settings.toml");
        let load = || lbf_core::settings::load::<Settings>(&p);
        load();
        assert!(!damaged(&p), "no file");
        std::fs::write(&p, "ignore_apps = [\"bank.exe\"\n").unwrap();
        assert!(!load().ignores("bank.exe"));
        assert!(damaged(&p));
        std::fs::write(&p, "ignore_apps = [\"bank.exe\"]\n").unwrap();
        assert!(load().ignores("bank.exe"));
        assert!(!damaged(&p), "corrected");
        let _ = std::fs::remove_dir_all(d);
    }
}
