// SPDX-License-Identifier: MIT
//! Snippets: texts you paste often, kept in `snippets.toml` next to the settings. `{date}`, `{time}` and
//! `{datetime}` are filled in when pasted (Solar Hijri dates in the Persian UI).

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snippet {
    pub name: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct File {
    pub snippet: Vec<Snippet>,
}

pub fn load(path: &Path) -> Vec<Snippet> {
    lbf_core::settings::load::<File>(path).snippet
}

pub fn save(path: &Path, list: &[Snippet]) -> std::io::Result<()> {
    lbf_core::settings::save(path, &File { snippet: list.to_vec() })
}

/// A name for a new snippet: its first line, shortened.
pub fn name_for(text: &str) -> String {
    let first = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let mut n: String = first.chars().take(40).collect();
    if first.chars().count() > 40 {
        n.push('…');
    }
    n
}

/// Fills in the placeholders; `parts` = (y, m, d, hour, minute) of now, already in the UI's calendar.
pub fn expand(text: &str, parts: (i64, u32, u32, u32, u32)) -> String {
    let (y, m, d, hh, mm) = parts;
    let date = lbf_i18n::num(format!("{y}/{m:02}/{d:02}"));
    let time = lbf_i18n::num(format!("{hh:02}:{mm:02}"));
    text.replace("{datetime}", &format!("{date} {time}")).replace("{date}", &date).replace("{time}", &time)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_placeholders_and_file() {
        assert_eq!(name_for("\n  Dear Sir,\nthanks"), "Dear Sir,");
        assert_eq!(name_for(&"x".repeat(50)).chars().count(), 41);
        assert_eq!(expand("on {date} at {time} ({datetime})", (2026, 12, 24, 9, 5)), "on 2026/12/24 at 09:05 (2026/12/24 09:05)");
        let p = std::env::temp_dir().join(format!("lbfclip-snippets-{}.toml", std::process::id()));
        let list = vec![Snippet { name: "Address".into(), text: "Tehran, Valiasr St.\nNo. 12".into() }];
        save(&p, &list).unwrap();
        assert_eq!(load(&p), list);
        let _ = std::fs::remove_file(&p);
    }
}
