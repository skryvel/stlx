//! Which Vulkan drivers are present, and which one this launch selects.
//!
//! STL has exactly one hardcoded `VK_ICD_FILENAMES` line
//! (`steamtinkerlaunch:12701`) and no option at all, so this is a gap rather
//! than a reimplementation.

use crate::engine::input::LaunchInput;
use crate::snapshot::{EngineError, Vulkan};

/// Selection variables, in precedence order. `VK_DRIVER_FILES` is the modern
/// replacement for `VK_ICD_FILENAMES`; `MESA_VK_DEVICE_SELECT` picks between
/// devices rather than drivers but is reported for the same reason.
const SELECTORS: &[&str] = &["VK_DRIVER_FILES", "VK_ICD_FILENAMES", "MESA_VK_DEVICE_SELECT"];

pub fn inspect(input: &LaunchInput) -> (Vulkan, Vec<EngineError>) {
    let mut available_icds = Vec::new();

    for dir in search_paths(input) {
        let Ok(entries) = std::fs::read_dir(input.resolve(&dir)) else { continue };
        for entry in entries.filter_map(|e| e.ok()) {
            let path = entry.path();
            if path.extension().is_some_and(|x| x == "json") {
                // Report the path as it exists on the real machine, not the
                // fixture-rerooted one.
                available_icds.push(format!(
                    "{}/{}",
                    dir.trim_end_matches('/'),
                    path.file_name().unwrap_or_default().to_string_lossy()
                ));
            }
        }
    }
    available_icds.sort();

    let (selected, selected_via) = SELECTORS
        .iter()
        .find_map(|var| {
            input
                .env
                .get(*var)
                .filter(|v| !v.is_empty())
                .map(|v| (Some(v.clone()), Some(var.to_string())))
        })
        .unwrap_or((None, None));

    (Vulkan { available_icds, selected, selected_via }, Vec::new())
}

fn search_paths(input: &LaunchInput) -> Vec<String> {
    let mut dirs = vec![
        "/usr/share/vulkan/icd.d".to_string(),
        "/usr/local/share/vulkan/icd.d".to_string(),
        "/etc/vulkan/icd.d".to_string(),
    ];

    if let Some(home) = input.env.get("HOME") {
        dirs.push(format!("{}/.local/share/vulkan/icd.d", home.trim_end_matches('/')));
    }

    if let Some(data_dirs) = input.env.get("XDG_DATA_DIRS") {
        for d in data_dirs.split(':').filter(|s| !s.is_empty()) {
            dirs.push(format!("{}/vulkan/icd.d", d.trim_end_matches('/')));
        }
    }

    dirs.sort();
    dirs.dedup();
    dirs
}
