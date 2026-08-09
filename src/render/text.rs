//! The human report. Sections follow spec §7's order.

use crate::snapshot::Snapshot;
use std::fmt::Write;

pub fn render(snap: &Snapshot) -> String {
    let mut o = String::new();

    let name = snap.game_name.as_deref().unwrap_or("(unknown game)");
    let _ = writeln!(o, "{name}  [{}]", snap.appid);
    if snap.is_shortcut {
        let _ = writeln!(o, "  non-Steam shortcut");
    }
    if snap.argv_lossy {
        let _ = writeln!(o, "  ! command contained non-UTF-8 bytes; shown lossily");
    }

    section(&mut o, "RUNTIME");
    let rt = &snap.runtime;
    let _ = writeln!(o, "  container      {}", rt.container.as_deref().unwrap_or("none"));
    if let Some(shim) = &rt.container_shim {
        let _ = writeln!(o, "  shim           {shim}");
    }
    let _ = writeln!(
        o,
        "  windows layer  {}",
        rt.windows_layer.as_deref().unwrap_or("none (native binary, or a wrapper decides)")
    );
    if rt.flatpak {
        let _ = writeln!(o, "  flatpak        yes");
    }

    section(&mut o, "CHAIN");
    for link in &snap.chain {
        let _ = writeln!(o, "  {:<20} {}", link.role, link.path);
        if let Some(v) = &link.version {
            let _ = writeln!(o, "  {:<20}   version: {v}", "");
        }
        if !link.args.is_empty() {
            let _ = writeln!(o, "  {:<20}   args: {}", "", link.args.join(" "));
        }
    }

    section(&mut o, "PREFIX");
    match &snap.prefix {
        Some(p) if p.exists => {
            let _ = writeln!(o, "  {}", p.pfx_path);
            if let Some(v) = &p.wine_version {
                let _ = writeln!(o, "  wine version   {v}");
            }
        }
        Some(p) => {
            let _ = writeln!(o, "  {}", p.compat_data_path);
            let _ = writeln!(o, "  no pfx inside: this launch has no wine prefix");
        }
        None => {
            let _ = writeln!(o, "  none");
        }
    }

    section(&mut o, "VULKAN");
    match &snap.vulkan.selected {
        Some(sel) => {
            let via = snap.vulkan.selected_via.as_deref().unwrap_or("?");
            let _ = writeln!(o, "  selected       {sel}  (via {via})");
        }
        None => {
            let _ = writeln!(o, "  selected       nothing (system default)");
        }
    }
    for icd in &snap.vulkan.available_icds {
        let _ = writeln!(o, "  available      {icd}");
    }

    section(&mut o, "LOGS");
    for log in &snap.logs {
        let state = if log.enabled { "on " } else { "off" };
        let _ = writeln!(o, "  {state} {:<7} {}", log.what, log.path);
    }

    section(&mut o, "ENVIRONMENT");
    for origin in ["launch-options", "steam", "inherited", "unknown"] {
        let group: Vec<_> = snap.env.iter().filter(|v| v.origin == origin).collect();
        if group.is_empty() {
            continue;
        }
        let _ = writeln!(o, "  [{origin}]  {} variables", group.len());
        // Only the interesting groups are listed in full; `inherited` and
        // `unknown` are usually the whole session environment.
        if matches!(origin, "launch-options" | "steam") {
            for v in group {
                let _ = writeln!(o, "    {}={}", v.key, elide(&v.value));
            }
        }
    }

    section(&mut o, "COMMANDS");
    let _ = writeln!(o, "  original");
    let _ = writeln!(o, "    {}", snap.commands.original.join(" "));
    if let Some(sp) = &snap.commands.straight_proton {
        let _ = writeln!(o, "  outside steam{}", if snap.commands.approximate { " (unverified)" } else { "" });
        let _ = writeln!(o, "    {sp}");
    }
    if let Some(sh) = &snap.commands.shell_into_prefix {
        let _ = writeln!(o, "  into the prefix");
        let _ = writeln!(o, "    {sh}");
    }

    if !snap.errors.is_empty() {
        section(&mut o, "UNRESOLVED");
        for e in &snap.errors {
            let _ = writeln!(o, "  [{}] {}", e.stage, e.message);
        }
    }

    o
}

fn section(o: &mut String, title: &str) {
    let _ = writeln!(o, "\n{title}");
}

/// Shorten pathologically long values.
///
/// `SteamGenericControllers` is roughly 4 KB of USB ids and
/// `STEAM_RUNTIME_LIBRARY_PATH` is a wall of paths. Printed in full they bury
/// everything the report exists to show. The full value is always in the JSON.
fn elide(value: &str) -> String {
    const LIMIT: usize = 110;
    if value.chars().count() <= LIMIT {
        return value.to_string();
    }
    let head: String = value.chars().take(LIMIT).collect();
    format!("{head}… ({} chars, full value in --json)", value.chars().count())
}
