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
