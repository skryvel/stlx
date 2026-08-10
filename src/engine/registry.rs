//! A small reader for wine's `.reg` files.
//!
//! Format, roughly INI:
//!
//! ```text
//! [Software\\Wine\\DllOverrides] 1786245576
//! #time=1dd27ade834b75e
//! "api-ms-win-crt-heap-l1-1-0"="native,builtin"
//! @="default value"
//! ```
//!
//! Only what this tool needs: section lookup and string values. No binary
//! value decoding, no writing — this is tier 1 (spec §11), read-only, and
//! deliberately shallow.

use std::collections::BTreeMap;
use std::path::Path;

pub type Section = BTreeMap<String, String>;

/// Read one section's string values. `None` if the file or section is absent.
///
/// Section names are matched as they appear in the file, with the doubled
/// backslashes wine writes: `Software\\Wine\\DllOverrides`.
pub fn section(path: &Path, wanted: &str) -> Option<Section> {
    let text = std::fs::read_to_string(path).ok()?;
    let header = format!("[{wanted}]");

    let mut out = Section::new();
    let mut inside = false;

    for line in text.lines() {
        let line = line.trim();

        if line.starts_with('[') {
            // Section headers carry a trailing timestamp: `[Key] 1786245576`.
            let name = line.split(']').next().map(|s| format!("{s}]")).unwrap_or_default();
            inside = name == header;
            continue;
        }

        if !inside || line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }

        if let Some((k, v)) = parse_pair(line) {
            out.insert(k, v);
        }
    }

    inside_or_found(out)
}

/// Every section whose name starts with `prefix`, keyed by the remainder.
///
/// Used for the uninstall tree, where each installed program is its own
/// subkey rather than a value.
pub fn sections_under(path: &Path, prefix: &str) -> BTreeMap<String, Section> {
    let Ok(text) = std::fs::read_to_string(path) else { return BTreeMap::new() };

    let mut out: BTreeMap<String, Section> = BTreeMap::new();
    let mut current: Option<String> = None;

    for line in text.lines() {
        let line = line.trim();

        if line.starts_with('[') {
            let full = line.strip_prefix('[').and_then(|s| s.split(']').next()).unwrap_or("");
            current = full.strip_prefix(prefix).map(str::to_string);
            if let Some(name) = &current {
                out.entry(name.clone()).or_default();
            }
            continue;
        }

        let Some(name) = &current else { continue };
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some((k, v)) = parse_pair(line) {
            out.entry(name.clone()).or_default().insert(k, v);
        }
    }

    out
}

/// `"name"="value"` → (name, value). Non-string values are skipped.
fn parse_pair(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix('"')?;
    let end = rest.find("\"=")?;
    let key = &rest[..end];
    let value = rest[end + 2..].trim();
    let value = value.strip_prefix('"')?.strip_suffix('"')?;
    Some((unescape(key), unescape(value)))
}

/// wine escapes backslashes and quotes inside values.
fn unescape(s: &str) -> String {
    s.replace("\\\\", "\\").replace("\\\"", "\"")
}

fn inside_or_found(out: Section) -> Option<Section> {
    // An empty section is still a present section; the caller decides.
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(name: &str, body: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("stlx-reg-{}-{name}", std::process::id()));
        std::fs::write(&p, body).unwrap();
        p
    }

    #[test]
    fn reads_a_sections_string_values() {
        let p = write(
            "over",
            "WINE REGISTRY Version 2\n\n\
             [Software\\\\Wine\\\\DllOverrides] 1786245576\n\
             #time=1dd27ade834b75e\n\
             \"api-ms-win-crt-heap-l1-1-0\"=\"native,builtin\"\n\
             \"d3d11\"=\"builtin\"\n\n\
             [Software\\\\Wine\\\\Other] 1\n\
             \"ignored\"=\"yes\"\n",
        );
        let s = section(&p, "Software\\\\Wine\\\\DllOverrides").unwrap();
        assert_eq!(s.get("d3d11").map(String::as_str), Some("builtin"));
        assert_eq!(s.len(), 2, "must not bleed into the next section");
    }

    #[test]
    fn unescapes_backslashes() {
        let p = write("esc", "[K] 1\n\"path\"=\"C:\\\\Program Files\\\\Thing\"\n");
        let s = section(&p, "K").unwrap();
        assert_eq!(s.get("path").map(String::as_str), Some(r"C:\Program Files\Thing"));
    }

    #[test]
    fn collects_subkeys_under_a_prefix() {
        let p = write(
            "uninst",
            "[Software\\\\Microsoft\\\\Windows\\\\CurrentVersion\\\\Uninstall\\\\Steam] 1\n\
             \"DisplayName\"=\"Steam\"\n\
             [Software\\\\Microsoft\\\\Windows\\\\CurrentVersion\\\\Uninstall\\\\DXVK] 1\n\
             \"DisplayName\"=\"DXVK\"\n",
        );
        let subs = sections_under(&p, "Software\\\\Microsoft\\\\Windows\\\\CurrentVersion\\\\Uninstall\\\\");
        assert_eq!(subs.len(), 2);
        assert_eq!(subs["Steam"].get("DisplayName").map(String::as_str), Some("Steam"));
    }

    #[test]
    fn a_missing_file_is_not_an_error() {
        assert!(section(std::path::Path::new("/nonexistent/user.reg"), "K").is_none());
    }
}
