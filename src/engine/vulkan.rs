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
                let shown = format!(
                    "{}/{}",
                    dir.trim_end_matches('/'),
                    path.file_name().unwrap_or_default().to_string_lossy()
                );
                // **Named by the library it points at.** A list of filenames
                // is a list you have to already know how to read:
                // `radeon_icd.json` says nothing about being Mesa's open
                // driver, and the two AMD ones differ by a word. Same lesson
                // as the VR runtime that declares itself Monado.
                let library = library_path(&path);
                available_icds.push(format!(
                    "{shown}  —  {}",
                    describe(library.as_deref(), &shown)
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

/// The shared library an ICD manifest points at.
fn library_path(path: &std::path::Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(value.get("ICD")?.get("library_path")?.as_str()?.to_string())
}

/// What a Vulkan driver IS, in the words somebody would use for it.
///
/// **A name table, and the open/proprietary split is the point.** On AMD the
/// same card can be driven by Mesa's RADV, by AMD's open AMDVLK or by the
/// proprietary build of AMDVLK, and every one of them is a `.json` in the same
/// directory with a filename that does not say. Which you are on decides
/// whether a bug belongs to Mesa or to AMD, and it is the first question in
/// every thread about one.
///
/// Keyed on the library rather than the manifest's name, for the same reason
/// the VR runtime is: the file is named by whoever packaged it, and the
/// library is what actually runs. The pro build gives itself away by living
/// under `/opt/amdgpu-pro` or naming itself `pro`, which is measured from
/// where those packages install rather than assumed.
fn describe(library: Option<&str>, manifest: &str) -> String {
    let Some(library) = library else {
        return "unreadable manifest".to_string();
    };
    let file = library.rsplit('/').next().unwrap_or(library).to_ascii_lowercase();
    let proprietary_path =
        library.contains("amdgpu-pro") || manifest.contains("amdgpu-pro") || file.contains("pro");

    let what = if file.contains("vulkan_radeon") {
        "RADV — Mesa's AMD driver, open source"
    } else if file.contains("vulkan_intel") {
        "ANV — Mesa's Intel driver, open source"
    } else if file.contains("vulkan_nouveau") {
        "NVK — Mesa's NVIDIA driver, open source"
    } else if file.contains("vulkan_lvp") || file.contains("lavapipe") {
        // Not a card at all. Worth its own words: a game that lands here runs,
        // and runs at a few frames a second, and nothing says why.
        "lavapipe — software rendering on the CPU, no GPU involved"
    } else if file.contains("amdvlk") {
        if proprietary_path {
            "AMDVLK PRO — AMD's proprietary driver"
        } else {
            "AMDVLK — AMD's own driver, open source"
        }
    } else if file.contains("nvidia") {
        "NVIDIA — proprietary"
    } else if file.contains("vulkan_virtio") || file.contains("lvp") {
        "virtio — a virtual machine's GPU"
    } else {
        return file.to_string();
    };
    what.to_string()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_driver_is_named_by_its_library_and_the_pro_build_by_its_path() {
        // A list of filenames is a list you have to already know how to read.
        // `radeon_icd.json` says nothing about being Mesa's open driver, and
        // AMD ships the same `libamdvlk64.so` open and proprietary — which is
        // the first question in every thread about an AMD bug.
        assert!(describe(Some("libvulkan_radeon.so"), "radeon_icd.json").contains("open source"));
        assert!(describe(Some("libamdvlk64.so"), "amd_icd64.json").starts_with("AMDVLK —"));
        assert!(
            describe(Some("/opt/amdgpu-pro/lib/libamdvlk64.so"), "amd_icd64.json")
                .contains("proprietary")
        );
        // Not a card at all, and a game here runs at a few frames a second.
        assert!(describe(Some("libvulkan_lvp.so"), "lvp_icd.json").contains("CPU"));
        // Something we do not know is named, not guessed at.
        assert_eq!(describe(Some("libvulkan_wibble.so"), "x.json"), "libvulkan_wibble.so");
        assert_eq!(describe(None, "x.json"), "unreadable manifest");
    }
}
