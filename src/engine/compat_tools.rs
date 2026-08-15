//! What compatibility tools are installed, and what each one actually is.
//!
//! Tier 1 (spec §11): a live read, never part of a snapshot. A snapshot
//! describes one launch; this describes the machine, and the two change on
//! completely different schedules.
//!
//! Everything here is read from the tool's own manifests rather than inferred
//! from its directory name. `toolmanifest.vdf` states what layer a tool
//! provides and which runtime it needs underneath, which is the difference
//! between a Proton, a container runtime and a wrapper — a distinction no
//! amount of name-matching gets right, as `SteamLinuxRuntime_4` and
//! `Proton EasyAntiCheat Runtime` both demonstrate.

use crate::snapshot::EngineError;
use keyvalues_parser::{Vdf, parse};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompatTool {
    /// What Steam calls it internally, or the directory name when only Steam
    /// knows the id.
    pub name: String,
    pub display_name: String,
    /// "compatibilitytools.d" | "steam"
    pub source: String,
    pub path: PathBuf,
    /// `compatmanager_layer_name`: "proton", "container-runtime", … `None`
    /// for a v1 manifest that does not say — which is a fact about the tool,
    /// not a gap in our reading.
    pub layer: Option<String>,
    /// `require_tool_appid`: the runtime Steam sets up underneath this tool.
    pub requires_appid: Option<String>,
    /// First line of the tool's own `version` file.
    pub version: Option<String>,
    /// What Steam runs, from `commandline`.
    pub commandline: Option<String>,
}

impl CompatTool {
    /// Can this be chosen as a game's Windows layer? Container runtimes and
    /// anti-cheat runtimes are installed as compat tools but are not answers
    /// to "what should run this game".
    pub fn is_windows_layer(&self) -> bool {
        match self.layer.as_deref() {
            Some("proton") => true,
            Some(_) => false,
            // A v1 manifest says nothing. Proton 5.0 and 6.3 are exactly this
            // — genuinely Protons, from before the key existed — so the
            // absence cannot be read as "not a Proton". The structural signal
            // is whether it ships the `proton` script Steam would run.
            None => self.path.join("proton").exists(),
        }
    }
}

/// By the name Steam stores, or failing that the label a person reads.
///
/// Both are accepted because config is hand-editable and "Proton 8.0" is what
/// someone will type, while `Proton-stl` is what a picker writes.
/// A choice that resolves at launch instead of naming one build.
///
/// `newest:proton-cachyos` means "whichever proton-cachyos is installed now".
/// Written this way so the config file stays readable and hand-editable: the
/// alternative was storing a masked pattern, which nobody could type.
pub const NEWEST: &str = "newest:";

pub fn find<'a>(tools: &'a [CompatTool], name: &str) -> Option<&'a CompatTool> {
    if let Some(prefix) = name.strip_prefix(NEWEST) {
        return newest(tools, prefix);
    }
    tools
        .iter()
        .find(|t| t.name == name)
        .or_else(|| tools.iter().find(|t| t.display_name == name))
}

/// The newest installed tool whose name starts with `prefix`.
///
/// **The point is the forgetting.** Installing a newer proton-cachyos does not
/// change what Steam runs, and the second half of that job — going back into
/// the dropdown — is the half that gets skipped. A choice that resolves at
/// launch cannot be out of date.
///
/// Windows layers only: "newest" among things that cannot run a game is not
/// an answer to anything.
pub fn newest<'a>(tools: &'a [CompatTool], family_wanted: &str) -> Option<&'a CompatTool> {
    let wanted = family_wanted.to_ascii_lowercase();
    tools
        .iter()
        .filter(|t| t.is_windows_layer())
        // The tool's OWN family, not a prefix of its name. Prefix matching
        // made `Proton` swallow every `proton-cachyos-…` build, so "newest
        // Proton" answered with a CachyOS one — a rule quietly picking from a
        // different project is worse than a rule that finds nothing.
        .filter(|t| family(&t.name).is_some_and(|f| f.to_ascii_lowercase() == wanted))
        .max_by(|a, b| natural_cmp(&a.name, &b.name))
}

/// One rolling choice on offer: the rule, what to call it, and what it means
/// right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rolling {
    pub rule: String,
    pub display: String,
    pub resolves_to: String,
}

/// Every family worth offering a rolling choice for.
///
/// Computed here rather than in the picker: it is policy — which families
/// qualify, what the entry says, what it resolves to — and policy in a widget
/// closure is policy that cannot be tested. The first version lived there and
/// shipped two bugs a test would have caught in a second: it deduplicated by
/// comparing a rule against a family name, so every build produced its own
/// identical entry.
pub fn rolling_choices(tools: &[CompatTool]) -> Vec<Rolling> {
    let mut families: Vec<String> = tools
        .iter()
        .filter(|t| t.is_windows_layer())
        .filter_map(|t| family(&t.name))
        .collect();
    families.sort_by_key(|f| f.to_ascii_lowercase());
    families.dedup_by_key(|f| f.to_ascii_lowercase());

    families
        .into_iter()
        .filter_map(|family_name| {
            let builds = tools
                .iter()
                .filter(|t| t.is_windows_layer())
                .filter(|t| {
                    family(&t.name).is_some_and(|f| {
                        f.eq_ignore_ascii_case(&family_name)
                    })
                })
                .count();
            // One build and "newest" is the same option twice.
            if builds < 2 {
                return None;
            }
            let now = newest(tools, &family_name)?;
            Some(Rolling {
                rule: format!("{NEWEST}{family_name}"),
                display: format!("newest {family_name} — now {}", now.display_name),
                resolves_to: now.name.clone(),
            })
        })
        .collect()
}

/// The family a tool belongs to: its name up to the first number.
///
/// `proton-cachyos-11.0-20260703-slr-x86_64` is `proton-cachyos`, and
/// `GE-Proton9-25` is `GE-Proton`. Structural rather than a list of known
/// projects — a build of something nobody here has heard of still groups with
/// its own siblings.
pub fn family(name: &str) -> Option<String> {
    let head: String = name.chars().take_while(|c| !c.is_ascii_digit()).collect();
    let head = head.trim_end_matches(['-', '_', '.', ' ']);
    (!head.is_empty() && head.len() < name.len()).then(|| head.to_string())
}

/// Compare names the way versions are meant to sort.
///
/// Digit runs compare as numbers, everything else as text, so `GE-Proton10-1`
/// is newer than `GE-Proton9-25`. Plain string ordering gets that backwards,
/// and it would pick the older build every time for the one project whose
/// major version has gone past nine.
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;

    let (mut x, mut y) = (a.as_bytes(), b.as_bytes());
    loop {
        match (x.first(), y.first()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(p), Some(q)) => {
                if p.is_ascii_digit() && q.is_ascii_digit() {
                    let (a_digits, a_rest) = split_digits(x);
                    let (b_digits, b_rest) = split_digits(y);
                    // Compared as numbers, so leading zeros and differing
                    // widths do not decide it.
                    match a_digits.cmp(&b_digits) {
                        Ordering::Equal => {
                            x = a_rest;
                            y = b_rest;
                        }
                        other => return other,
                    }
                } else {
                    match p.to_ascii_lowercase().cmp(&q.to_ascii_lowercase()) {
                        Ordering::Equal => {
                            x = &x[1..];
                            y = &y[1..];
                        }
                        other => return other,
                    }
                }
            }
        }
    }
}

fn split_digits(s: &[u8]) -> (u128, &[u8]) {
    let end = s.iter().position(|c| !c.is_ascii_digit()).unwrap_or(s.len());
    let value = std::str::from_utf8(&s[..end])
        .ok()
        .and_then(|t| t.parse::<u128>().ok())
        .unwrap_or(0);
    (value, &s[end..])
}

/// The tool a command is currently going to run through, if any.
///
/// Matched on the exact path of the `proton` script in the argv, not on the
/// filename: several tools ship a script by that name and only one of them is
/// in this command.
pub fn in_command<'a>(tools: &'a [CompatTool], command: &[String]) -> Option<&'a CompatTool> {
    command.iter().find_map(|arg| {
        tools.iter().find(|t| t.path.join("proton") == Path::new(arg))
    })
}

/// The tools worth offering as a Windows layer, the safe ones first.
///
/// "Safe" means it wants the runtime Steam has already set up. A tool wanting
/// a different one is still offered — for many games it works, and refusing
/// would be stlx overruling the person choosing — but it belongs after the
/// ones that carry no caveat, not interleaved with them.
///
/// Each entry says which group it is in, so the caller can label the boundary
/// rather than leaving a silently reordered list.
pub fn choices<'a>(
    tools: &'a [CompatTool],
    current: Option<&CompatTool>,
) -> Vec<(&'a CompatTool, bool)> {
    // With no current tool there is no container to disagree with, so nothing
    // can be sorted down — everything is equally unqualified.
    let wanted = current.map(|c| &c.requires_appid);

    let mut out: Vec<(&CompatTool, bool)> = tools
        .iter()
        .filter(|t| t.is_windows_layer())
        .map(|t| (t, wanted.is_none_or(|w| *w == t.requires_appid)))
        .collect();

    out.sort_by_key(|(t, fits)| (!*fits, t.display_name.to_lowercase()));
    out
}

/// Steam library roots, from what Steam told this launch.
///
/// `STEAM_COMPAT_LIBRARY_PATHS` is colon-separated and names each library's
/// `steamapps`; the root is one level up. No `libraryfolders.vdf` read is
/// needed, so §4.3 stays intact.
pub fn library_roots(
    env: &std::collections::BTreeMap<String, String>,
    steam_root: &Path,
) -> Vec<PathBuf> {
    let mut roots = vec![steam_root.to_path_buf()];
    if let Some(paths) = env.get("STEAM_COMPAT_LIBRARY_PATHS") {
        roots.extend(
            paths
                .split(':')
                .filter(|p| !p.is_empty())
                .filter_map(|p| Path::new(p).parent().map(Path::to_path_buf)),
        );
    }
    roots.sort();
    roots.dedup();
    roots
}

/// Every compat tool reachable from a Steam root and its libraries.
///
/// `library_roots` are Steam library directories — the ones that contain
/// `steamapps`. Steam hands these to every launch in
/// `STEAM_COMPAT_LIBRARY_PATHS`, so the caller normally has them without
/// reading anything.
pub fn list(steam_root: &Path, library_roots: &[PathBuf]) -> (Vec<CompatTool>, Vec<EngineError>) {
    let mut out = Vec::new();
    let mut errors = Vec::new();

    let user_dir = steam_root.join("compatibilitytools.d");
    match std::fs::read_dir(&user_dir) {
        Ok(entries) => {
            for dir in entries.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir()) {
                if let Some(tool) = read_tool(&dir, "compatibilitytools.d") {
                    out.push(tool);
                }
            }
        }
        // Not having one is completely ordinary; only say so if asked to look
        // somewhere that should exist.
        Err(_) if !steam_root.is_dir() => errors.push(EngineError::new(
            "compat-tools",
            format!("no Steam root at {}", steam_root.display()),
        )),
        Err(_) => {}
    }

    for root in library_roots {
        let common = root.join("steamapps").join("common");
        let Ok(entries) = std::fs::read_dir(&common) else { continue };
        for dir in entries.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir()) {
            if !dir.join("toolmanifest.vdf").is_file() {
                continue; // an ordinary game
            }
            if let Some(tool) = read_tool(&dir, "steam") {
                out.push(tool);
            }
        }
    }

    // The same library can be reached twice — a Steam root IS a library root.
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out.dedup_by(|a, b| a.path == b.path);
    out.sort_by_key(|t| t.display_name.to_lowercase());

    (out, errors)
}

fn read_tool(dir: &Path, source: &str) -> Option<CompatTool> {
    let manifest = dir.join("toolmanifest.vdf");
    if !manifest.is_file() {
        return None;
    }

    let dir_name = dir.file_name()?.to_string_lossy().into_owned();
    let m = read_manifest(&manifest).unwrap_or_default();
    // Steam-installed tools carry no `compatibilitytool.vdf`; Steam knows them
    // by appid. Their directory name is what the Steam UI shows, so it is the
    // honest display name rather than a placeholder.
    let (name, display_name) = read_registration(&dir.join("compatibilitytool.vdf"))
        .unwrap_or_else(|| (dir_name.clone(), dir_name.clone()));

    Some(CompatTool {
        name,
        display_name,
        source: source.to_string(),
        path: dir.to_path_buf(),
        layer: m.layer,
        requires_appid: m.requires_appid,
        version: read_version(dir),
        commandline: m.commandline,
    })
}

#[derive(Default)]
struct Manifest {
    layer: Option<String>,
    requires_appid: Option<String>,
    commandline: Option<String>,
}

fn read_manifest(path: &Path) -> Option<Manifest> {
    let text = std::fs::read_to_string(path).ok()?;
    let vdf = parse(&text).map(Vdf::from).ok()?;
    let obj = vdf.value.get_obj()?;
    let get = |k: &str| obj.get(k)?.first()?.get_str().map(str::to_string);

    Some(Manifest {
        layer: get("compatmanager_layer_name"),
        requires_appid: get("require_tool_appid"),
        commandline: get("commandline"),
    })
}

/// `compatibilitytools` → `compat_tools` → `<internal name>` → `display_name`.
fn read_registration(path: &Path) -> Option<(String, String)> {
    let text = std::fs::read_to_string(path).ok()?;
    let vdf = parse(&text).map(Vdf::from).ok()?;
    let tools = vdf.value.get_obj()?.get("compat_tools")?.first()?.get_obj()?;

    // Exactly one entry in every file seen; taking the first is not a guess
    // between alternatives, it is the only one.
    let (name, values) = tools.iter().next()?;
    let display = values
        .first()
        .and_then(|v| v.get_obj())
        .and_then(|o| o.get("display_name")?.first()?.get_str().map(str::to_string));

    Some((name.to_string(), display.unwrap_or_else(|| name.to_string())))
}

/// The tool's `version` file, first line only.
///
/// NOT `toolmanifest.vdf`, whose first line is often the comment
/// `// Generated file, do not edit` — the same trap the chain reader fell into.
fn read_version(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("version")).ok()?;
    let line = text.lines().find(|l| !l.trim().is_empty() && !l.trim_start().starts_with("//"))?;
    Some(line.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, contents: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    /// A Steam tree with one of each shape actually seen on a real machine.
    fn tree(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("stlx-tools-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);

        // A third-party Proton in compatibilitytools.d: registered, v2, needs
        // a runtime underneath.
        let cachyos = root.join("compatibilitytools.d/proton-cachyos-11.0");
        write(
            &cachyos.join("toolmanifest.vdf"),
            "\"manifest\"\n{\n  \"version\" \"2\"\n  \"commandline\" \"/proton %verb%\"\n  \
             \"require_tool_appid\" \"4183110\"\n  \"compatmanager_layer_name\" \"proton\"\n}\n",
        );
        write(
            &cachyos.join("compatibilitytool.vdf"),
            "\"compatibilitytools\"\n{\n \"compat_tools\"\n {\n  \"proton-cachyos-11.0\"\n  {\n   \
             \"install_path\" \".\"\n   \"display_name\" \"Proton CachyOS 11\"\n  }\n }\n}\n",
        );
        write(&cachyos.join("version"), "1731350438 proton-cachyos-11.0\n");
        std::fs::write(cachyos.join("proton"), "#!/usr/bin/env python3\n").unwrap();

        // A v1 wrapper: no layer name, no runtime, no `proton` script.
        let stl = root.join("compatibilitytools.d/SteamTinkerLaunch");
        write(
            &stl.join("toolmanifest.vdf"),
            "\"manifest\"\n{\n  \"commandline\" \"/steamtinkerlaunch run\"\n}\n",
        );
        write(
            &stl.join("compatibilitytool.vdf"),
            "\"compatibilitytools\"\n{\n \"compat_tools\"\n {\n  \"Proton-stl\"\n  {\n   \
             \"display_name\" \"Steam Tinker Launch\"\n  }\n }\n}\n",
        );

        // Steam-installed: no compatibilitytool.vdf at all.
        let p8 = root.join("steamapps/common/Proton 8.0");
        write(
            &p8.join("toolmanifest.vdf"),
            "\"manifest\"\n{\n  \"version\" \"2\"\n  \"commandline\" \"/proton %verb%\"\n  \
             \"require_tool_appid\" \"1628350\"\n  \"compatmanager_layer_name\" \"proton\"\n}\n",
        );
        write(&p8.join("version"), "1731350438 proton-8.0-5d\n");

        // A container runtime, installed exactly the same way.
        let slr = root.join("steamapps/common/SteamLinuxRuntime_sniper");
        write(
            &slr.join("toolmanifest.vdf"),
            "// Generated file, do not edit\n\"manifest\"\n{\n  \
             \"commandline\" \"/_v2-entry-point --verb=%verb% --\"\n  \
             \"compatmanager_layer_name\" \"container-runtime\"\n}\n",
        );

        // And an ordinary game, which must not appear at all.
        write(&root.join("steamapps/common/Hades/README"), "not a tool\n");

        root
    }

    #[test]
    fn finds_tools_from_both_places_and_ignores_games() {
        let root = tree("both");
        let (tools, errors) = list(&root, std::slice::from_ref(&root));
        assert!(errors.is_empty(), "{errors:?}");

        let names: Vec<&str> = tools.iter().map(|t| t.display_name.as_str()).collect();
        assert_eq!(
            names,
            ["Proton 8.0", "Proton CachyOS 11", "Steam Tinker Launch", "SteamLinuxRuntime_sniper"]
        );
    }

    #[test]
    fn a_steam_installed_tool_is_named_by_its_directory() {
        // It has no compatibilitytool.vdf — Steam knows it by appid — and the
        // directory name is what the Steam UI shows, so it is not a fallback
        // so much as the actual answer.
        let root = tree("steamname");
        let (tools, _) = list(&root, std::slice::from_ref(&root));
        let p8 = tools.iter().find(|t| t.display_name == "Proton 8.0").unwrap();
        assert_eq!(p8.source, "steam");
        assert_eq!(p8.requires_appid.as_deref(), Some("1628350"));
        assert_eq!(p8.version.as_deref(), Some("1731350438 proton-8.0-5d"));
    }

    #[test]
    fn the_registered_internal_name_is_kept_separate_from_the_display_name() {
        // Steam matches on the internal name; a person recognises the display
        // name. Collapsing them would make a picker unable to write the value
        // Steam actually stores.
        let root = tree("names");
        let (tools, _) = list(&root, std::slice::from_ref(&root));
        let stl = tools.iter().find(|t| t.display_name == "Steam Tinker Launch").unwrap();
        assert_eq!(stl.name, "Proton-stl");
    }

    #[test]
    fn only_proton_layers_are_offered_as_a_windows_layer() {
        let root = tree("layers");
        let (tools, _) = list(&root, std::slice::from_ref(&root));
        let by = |n: &str| tools.iter().find(|t| t.display_name == n).unwrap();

        assert!(by("Proton 8.0").is_windows_layer());
        assert!(by("Proton CachyOS 11").is_windows_layer());
        // Installed the same way, and not an answer to "what should run this
        // game".
        assert!(!by("SteamLinuxRuntime_sniper").is_windows_layer());
        // A v1 wrapper says nothing about its layer, and ships no proton.
        assert!(!by("Steam Tinker Launch").is_windows_layer());
    }

    #[test]
    fn a_generated_file_comment_is_not_a_version() {
        // The trap the chain reader fell into: SteamLinuxRuntime's manifest
        // opens with `// Generated file, do not edit`, and a naive first-line
        // read reports that as the version.
        let root = tree("comment");
        let (tools, _) = list(&root, std::slice::from_ref(&root));
        let slr = tools.iter().find(|t| t.display_name == "SteamLinuxRuntime_sniper").unwrap();
        assert_eq!(slr.version, None, "no version file means no version, not a comment");
    }

    #[test]
    fn a_v1_proton_is_still_a_proton() {
        // Measured on a real machine: Proton 5.0 and 6.3 ship manifests with
        // no `compatmanager_layer_name`, and reading that absence as "not a
        // Windows layer" would hide two working Protons from the picker.
        let root = tree("v1proton");
        let old = root.join("steamapps/common/Proton 6.3");
        write(
            &old.join("toolmanifest.vdf"),
            "\"manifest\"\n{\n  \"commandline\" \"/proton %verb%\"\n  \
             \"require_tool_appid\" \"1391110\"\n}\n",
        );
        std::fs::write(old.join("proton"), "#!/usr/bin/env python3\n").unwrap();

        let (tools, _) = list(&root, std::slice::from_ref(&root));
        let p63 = tools.iter().find(|t| t.display_name == "Proton 6.3").unwrap();
        assert_eq!(p63.layer, None, "the manifest really does not say");
        assert!(p63.is_windows_layer(), "but it ships the script Steam runs");
    }

    #[test]
    fn a_directory_without_a_manifest_is_not_a_tool() {
        // Uninstalling a Proton can leave `dist/` behind. Measured: "Proton
        // 7.0" and "Proton BattlEye Runtime" are both directories under
        // steamapps/common with no manifest, and neither is selectable.
        let root = tree("leftovers");
        write(&root.join("steamapps/common/Proton 7.0/dist/keep"), "leftover\n");

        let (tools, _) = list(&root, std::slice::from_ref(&root));
        assert!(!tools.iter().any(|t| t.display_name == "Proton 7.0"));
    }

    #[test]
    fn tools_needing_another_runtime_are_offered_last_rather_than_hidden() {
        let root = tree("choices");
        let (tools, _) = list(&root, std::slice::from_ref(&root));
        // Steam set this launch up for the CachyOS build (4183110).
        let current = tools.iter().find(|t| t.display_name == "Proton CachyOS 11").cloned();

        let offered = choices(&tools, current.as_ref());
        let names: Vec<(&str, bool)> =
            offered.iter().map(|(t, fits)| (t.display_name.as_str(), *fits)).collect();

        assert_eq!(names, [("Proton CachyOS 11", true), ("Proton 8.0", false)]);
        // Not filtered out — offered with a caveat, because for many games it
        // works and refusing would be stlx overruling the person choosing.
        assert!(offered.iter().any(|(t, _)| t.display_name == "Proton 8.0"));
        // And never the container runtime.
        assert!(!offered.iter().any(|(t, _)| t.display_name.starts_with("SteamLinuxRuntime")));
    }

    #[test]
    fn with_no_current_tool_nothing_is_sorted_down() {
        // There is no container to disagree with, so claiming one option is
        // riskier than another would be an invention.
        let root = tree("nocurrent");
        let (tools, _) = list(&root, std::slice::from_ref(&root));
        assert!(choices(&tools, None).iter().all(|(_, fits)| *fits));
    }

    #[test]
    fn a_missing_steam_root_is_reported_rather_than_read_as_empty() {
        let (tools, errors) = list(Path::new("/nonexistent/steam"), &[]);
        assert!(tools.is_empty());
        assert_eq!(errors.len(), 1);
    }
}

#[cfg(test)]
mod newest_tests {
    use super::*;

    fn tool(name: &str, layer: Option<&str>) -> CompatTool {
        CompatTool {
            name: name.to_string(),
            display_name: name.to_string(),
            source: "compatibilitytools.d".to_string(),
            path: PathBuf::from("/nowhere").join(name),
            layer: layer.map(str::to_string),
            requires_appid: None,
            version: None,
            commandline: Some("/proton %verb%".to_string()),
        }
    }

    #[test]
    fn the_newest_build_of_a_family_wins() {
        // The whole feature: install a newer one and the choice follows,
        // because the half of the job that gets skipped is going back into
        // the dropdown.
        let tools = vec![
            tool("proton-cachyos-11.0-20260506-slr-x86_64", Some("proton")),
            tool("proton-cachyos-11.0-20260703-slr-x86_64", Some("proton")),
            tool("GE-Proton9-25", Some("proton")),
        ];
        let found = find(&tools, "newest:proton-cachyos").unwrap();
        assert_eq!(found.name, "proton-cachyos-11.0-20260703-slr-x86_64");
    }

    #[test]
    fn ten_is_newer_than_nine() {
        // Plain string ordering says otherwise, and would pick the older
        // build for every project whose major version has gone past nine.
        let tools = vec![
            tool("GE-Proton9-25", Some("proton")),
            tool("GE-Proton10-1", Some("proton")),
        ];
        assert_eq!(find(&tools, "newest:GE-Proton").unwrap().name, "GE-Proton10-1");
    }

    #[test]
    fn only_things_that_can_run_a_game_are_candidates() {
        // "Newest" among things that cannot run a game answers nothing.
        let tools = vec![
            tool("proton-cachyos-11.0-20260703-slr-x86_64", Some("proton")),
            tool("proton-cachyos-99-runtime", Some("container-runtime")),
        ];
        let found = find(&tools, "newest:proton-cachyos").unwrap();
        assert_eq!(found.name, "proton-cachyos-11.0-20260703-slr-x86_64");
    }

    #[test]
    fn a_family_nobody_has_installed_resolves_to_nothing() {
        // And the caller already says "Steam's choice stands" for that, which
        // is the right thing to do with a rule that matches nothing.
        let tools = vec![tool("GE-Proton9-25", Some("proton"))];
        assert!(find(&tools, "newest:proton-cachyos").is_none());
    }

    #[test]
    fn one_entry_per_family_and_no_repeats() {
        // Shipped broken: the picker deduplicated by comparing a RULE against
        // a family name, which never matches, so every installed build added
        // its own identical line to the dropdown.
        let tools = vec![
            tool("proton-cachyos-11.0-20260506-slr-x86_64", Some("proton")),
            tool("proton-cachyos-11.0-20260703-slr-x86_64", Some("proton")),
            tool("Proton 8.0", Some("proton")),
            tool("Proton 9.0", Some("proton")),
        ];
        let offers = rolling_choices(&tools);
        let rules: Vec<&str> = offers.iter().map(|r| r.rule.as_str()).collect();

        assert_eq!(rules, ["newest:Proton", "newest:proton-cachyos"]);
    }

    #[test]
    fn a_family_does_not_swallow_a_longer_one() {
        // Also shipped broken: matching by name prefix made `Proton` claim
        // every `proton-cachyos-…` build, so "newest Proton" answered with a
        // CachyOS one. A rule quietly picking from another project is worse
        // than a rule that finds nothing.
        let tools = vec![
            tool("Proton 8.0", Some("proton")),
            tool("Proton 9.0", Some("proton")),
            tool("proton-cachyos-11.0-20260703-slr-x86_64", Some("proton")),
        ];
        assert_eq!(find(&tools, "newest:Proton").unwrap().name, "Proton 9.0");
        assert_eq!(
            find(&tools, "newest:proton-cachyos").unwrap().name,
            "proton-cachyos-11.0-20260703-slr-x86_64"
        );
    }

    #[test]
    fn a_lone_build_is_not_offered_as_a_choice() {
        let tools = vec![
            tool("proton-cachyos-11.0-20260703-slr-x86_64", Some("proton")),
            tool("Proton 9.0", Some("proton")),
        ];
        assert!(rolling_choices(&tools).is_empty(), "one build each is no choice");
    }

    #[test]
    fn a_family_is_the_name_up_to_its_first_number() {
        assert_eq!(family("proton-cachyos-11.0-20260703-slr-x86_64").as_deref(), Some("proton-cachyos"));
        assert_eq!(family("GE-Proton9-25").as_deref(), Some("GE-Proton"));
        // Nothing to group by, so nothing offered.
        assert_eq!(family("SteamTinkerLaunch"), None);
    }
}
