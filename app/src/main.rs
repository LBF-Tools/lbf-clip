// SPDX-License-Identifier: MIT
//! LBF Clip — fast, private clipboard history for Windows.
//!
//! Runs in the notification area. A global hotkey (default Win+Shift+V) opens a
//! searchable popup; Enter pastes the selected item into the window you came from.
#![windows_subsystem = "windows"]

mod gui;
mod queue;
mod settings;
mod snippets;
mod store;
mod transform;

use lbf_core::{AppPaths, CommonSettings, ToolInfo, settings as cfg, single_instance};

pub const TOOL: ToolInfo = ToolInfo { id: "clip", name: "LBF Clip", version: env!("CARGO_PKG_VERSION") };
pub const WINDOW_CLASS: &str = "LBF.Clip.Popup";
const FTL: &[(&str, &str)] = &[("en", include_str!("../i18n/en/lbfclip.ftl")), ("fa", include_str!("../i18n/fa/lbfclip.ftl"))];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let paths = AppPaths::new(TOOL.id);
    let mut common: CommonSettings = cfg::load(&paths.common_file);
    if let Ok(l) = std::env::var("LBF_LANG") {
        common.language = Some(l);
    }
    match std::env::var("LBF_THEME").as_deref() {
        Ok("dark") => common.theme = lbf_core::ThemePref::Dark,
        Ok("light") => common.theme = lbf_core::ThemePref::Light,
        _ => {}
    }
    lbf_i18n::init(FTL, common.language.as_deref());
    lbf_core::crash::install(TOOL, &paths);
    let instance = single_instance::SingleInstance::acquire(TOOL.id);
    if !instance.is_primary() {
        // Already running: ask it to show the history.
        single_instance::forward_to_primary(WINDOW_CLASS, &["--show".to_string()]);
        return;
    }
    let _com = lbf_win::com::ComGuard::sta();
    lbf_ui::init(common.theme);
    gui::run(paths, common, args.iter().any(|a| a == "--background"));
}
