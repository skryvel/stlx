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

    // First, because "what did stlx itself do here" is the question a reader
    // of someone else's pasted report needs answered before anything below
    // can be trusted as Steam's doing.
    if !snap.applied.is_empty() {
        section(&mut o, &format!("CHANGED BY STLX ({})", snap.applied.len()));
        for c in &snap.applied {
            let scope = c.scope.strip_prefix("config-").unwrap_or(&c.scope);
            let _ = writeln!(o, "  {:<8} {:<8} {}", c.what, scope, c.detail);
        }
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
            if let Some(v) = &p.made_by {
                let _ = writeln!(o, "  made by        {v}");
            }
            if let Some(w) = &p.wants
                && p.made_by.as_ref() != Some(w)
            {
                let _ = writeln!(o, "  this launch    {w}");
                let _ = writeln!(
                    o,
                    "  ! Proton compares these and will rebuild the prefix when they differ."
                );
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

    if !snap.filesystems.is_empty() {
        section(&mut o, "STORAGE");
        for r in crate::render::storage_rows(&snap.filesystems) {
            let _ = writeln!(o, "  {:<14} {}", r.what, r.where_());
            for c in [r.concern.as_deref(), r.cramped().as_deref()].into_iter().flatten() {
                let _ = writeln!(o, "  {:<14} ! {c}", "");
            }
        }
    }

    if !snap.graphics.cards.is_empty() || !snap.graphics.mesa_workarounds.is_empty() {
        section(&mut o, "GPU");
        for c in &snap.graphics.cards {
            let name = c.name.as_deref().unwrap_or("(not in pci.ids)");
            let driver = c.driver.as_deref().unwrap_or("no driver bound");
            let id = c.pci_id.as_deref().unwrap_or("?");
            let _ = writeln!(o, "  {:<10} {name}  [{driver}, {id}]", c.card);
        }
        // Named separately from the environment dump, because "is this thing
        // under some configuration?" should not need reading 170 rows.
        for key in crate::engine::gpu::OVERRIDES {
            if let Some(v) = snap.env.iter().find(|v| &v.key == key) {
                let _ = writeln!(o, "  {:<10} {}={}", "override", v.key, elide(&v.value));
            }
        }
        for f in &snap.graphics.mesa_workarounds {
            let _ = writeln!(o, "  {:<10} this executable is named in {f}", "mesa");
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

    if !snap.kernel.is_empty() {
        section(&mut o, "KERNEL");
        for f in &snap.kernel {
            let _ = writeln!(o, "  {:<12} {}", f.what, f.detail);
            if let Some(c) = &f.concern {
                let _ = writeln!(o, "  {:<12} ! {c}", "");
            }
        }
    }

    if !snap.vr.is_empty() {
        section(&mut o, "VR");
        for f in &snap.vr {
            let _ = writeln!(o, "  {:<12} {}", f.what, f.detail);
            if let Some(c) = &f.concern {
                let _ = writeln!(o, "  {:<12} ! {c}", "");
            }
        }
        for key in crate::engine::vr::OVERRIDES {
            if let Some(v) = snap.env.iter().find(|v| &v.key == key) {
                let _ = writeln!(o, "  {:<12} {}={}", "override", v.key, elide(&v.value));
            }
        }
    }

    if !snap.audio.is_empty() {
        section(&mut o, "AUDIO");
        for f in &snap.audio {
            let _ = writeln!(o, "  {:<12} {}", f.what, f.detail);
            if let Some(c) = &f.concern {
                let _ = writeln!(o, "  {:<12} ! {c}", "");
            }
        }
        for key in crate::engine::audio::OVERRIDES {
            if let Some(v) = snap.env.iter().find(|v| &v.key == key) {
                let _ = writeln!(o, "  {:<12} {}={}", "override", v.key, elide(&v.value));
            }
        }
    }

    if !snap.container.is_empty() {
        section(&mut o, "CONTAINER");
        for f in &snap.container {
            let _ = writeln!(o, "  {:<12} {}", f.what, f.detail);
            if let Some(c) = &f.concern {
                let _ = writeln!(o, "  {:<12} ! {c}", "");
            }
        }
        for key in crate::engine::container::OVERRIDES {
            if let Some(v) = snap.env.iter().find(|v| &v.key == key) {
                let _ = writeln!(o, "  {:<12} {}={}", "override", v.key, elide(&v.value));
            }
        }
    }

    if !snap.overlay.is_empty() {
        section(&mut o, "OVERLAY");
        for f in &snap.overlay {
            let _ = writeln!(o, "  {:<12} {}", f.what, f.detail);
            if let Some(c) = &f.concern {
                let _ = writeln!(o, "  {:<12} ! {c}", "");
            }
        }
        for key in crate::engine::overlay::OVERRIDES {
            if let Some(v) = snap.env.iter().find(|v| &v.key == key) {
                let _ = writeln!(o, "  {:<12} {}={}", "override", v.key, elide(&v.value));
            }
        }
    }

    if !snap.dxvk.is_empty() {
        section(&mut o, "DXVK");
        for f in &snap.dxvk {
            let _ = writeln!(o, "  {:<12} {}", f.what, f.detail);
            if let Some(c) = &f.concern {
                let _ = writeln!(o, "  {:<12} ! {c}", "");
            }
        }
        for key in crate::engine::dxvk::OVERRIDES {
            if let Some(v) = snap.env.iter().find(|v| &v.key == key) {
                let _ = writeln!(o, "  {:<12} {}={}", "override", v.key, elide(&v.value));
            }
        }
    }

    if !snap.input_devices.is_empty() {
        section(&mut o, "INPUT DEVICES");
        for d in &snap.input_devices {
            let driver = d.driver.as_deref().unwrap_or("driver unknown");
            let _ = writeln!(o, "  {:<10} {}  [{driver}]", d.kind, d.name);
        }
    }

    section(&mut o, "LOGS");
    for log in &snap.logs {
        let state = if log.enabled { "on " } else { "off" };
        let _ = writeln!(o, "  {state} {:<7} {}", log.what, log.path);
    }

    section(&mut o, "ENVIRONMENT");
    for origin in crate::snapshot::ENV_ORIGINS {
        let origin = *origin;
        let group: Vec<_> = snap.env.iter().filter(|v| v.origin == origin).collect();
        if group.is_empty() {
            continue;
        }
        let _ = writeln!(o, "  [{origin}]  {} variables", group.len());
        // Only the interesting groups are listed in full; `inherited` and
        // `unknown` are usually the whole session environment.
        // Config and launch options are what someone chose; steam's are worth
        // seeing. `inherited` and `unknown` are usually the whole session.
        if !matches!(origin, "inherited" | "unknown") {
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

/// One line of `stlx games`.
pub struct GameLine {
    pub key: String,
    pub name: String,
    pub exe: Option<String>,
    pub snapshots: usize,
    pub last_seen: String,
}

/// What has been seen, and what to pass to everything else.
///
/// The key column is labelled because that is the whole point of the command:
/// keys stopped being appids when non-Steam launches got their own, so the
/// thing you type is no longer guessable. The snapshot count is there because
/// `diff` needs two and nothing else says which games have them.
pub fn render_games(games: &[GameLine]) -> String {
    let mut o = String::new();
    if games.is_empty() {
        return "Nothing recorded yet.\n\n\
                Put stlx in a game's launch options and start it once:\n\
                \n    stlx %command%\n"
            .to_string();
    }

    // What a snapshot IS, once. Every line below talks about them, and a
    // reader who has only ever run `stlx games` has never been told.
    let _ = writeln!(
        o,
        "Each time a game starts under stlx, it records a SNAPSHOT: everything that was\n\
         true about that launch — the Proton, the prefix, the environment, the hardware.\n"
    );
    let _ = writeln!(o, "{} game(s) recorded.\n", games.len());
    let _ = writeln!(o, "  {:<26} {:<34} {:>9}  LAST SEEN", "KEY", "GAME", "SNAPSHOTS");

    for g in games {
        let _ = writeln!(
            o,
            "  {:<26} {:<34} {:>9}  {}",
            g.key,
            elide_to(&g.name, 34),
            g.snapshots,
            g.last_seen
        );
        if let Some(exe) = &g.exe {
            let _ = writeln!(o, "  {:<26} {exe}", "");
        }
    }

    // A real key from the list, not a placeholder. `<key>` makes a reader
    // work out both what to substitute and whether it is the same one in
    // every line; a key they can see above and paste answers both at once.
    let k = &games[0].key;
    let examples = [
        (format!("stlx last {k}"), "show that game's newest snapshot"),
        (format!("stlx last {k} --json"), "the whole thing, for a tool"),
        (format!("stlx diff {k}"), "what changed between its last two launches"),
        (format!("stlx prefix {k}"), "what is inside its wine prefix"),
    ];
    // Width from the longest, so the descriptions line up whatever the key is.
    let width = examples.iter().map(|(c, _)| c.chars().count()).max().unwrap_or(0);

    let _ = writeln!(
        o,
        "\nThe KEY in the first column is what every other command takes — the same one \
         each time:\n"
    );
    for (command, what) in &examples {
        let _ = writeln!(o, "  {command:<width$}  {what}");
    }
    let _ = writeln!(
        o,
        "\nA Steam game is filed under its appid; anything else under a name derived\n\
         from its launcher. `stlx help` lists every command."
    );
    o
}

fn elide_to(s: &str, limit: usize) -> String {
    if s.chars().count() <= limit {
        return s.to_string();
    }
    format!("{}…", s.chars().take(limit - 1).collect::<String>())
}

/// Tier-1 (spec §11): what is installed, live. Not part of any snapshot.
pub fn render_tools(tools: &[crate::engine::compat_tools::CompatTool]) -> String {
    let mut o = String::new();
    let usable = tools.iter().filter(|t| t.is_windows_layer()).count();
    let _ = writeln!(o, "{} compatibility tools, {usable} of them can run a game", tools.len());

    for t in tools {
        let _ = writeln!(o);
        let mark = if t.is_windows_layer() { "*" } else { " " };
        let _ = writeln!(o, "{mark} {}  ({})", t.display_name, t.source);
        // The internal name is what Steam stores, and what a picker must
        // write; it is only worth a line when it differs from the label.
        if t.name != t.display_name {
            let _ = writeln!(o, "    steam id   {}", t.name);
        }
        if let Some(v) = &t.version {
            let _ = writeln!(o, "    version    {v}");
        }
        let layer = match (t.layer.as_deref(), t.is_windows_layer()) {
            (Some(l), _) => l,
            // Proton 5.0 and 6.3 really are like this: old manifests that
            // predate the layer key. Saying how we decided beats a bare
            // "unknown" next to a tool we have just marked usable.
            (None, true) => "not stated; ships a proton script",
            (None, false) => "not stated (a v1 manifest)",
        };
        let _ = writeln!(o, "    layer      {layer}");
        if let Some(appid) = &t.requires_appid {
            let _ = writeln!(o, "    needs      runtime appid {appid}");
        }
        let _ = writeln!(o, "    path       {}", t.path.display());
    }

    o
}

/// Tier-1 prefix contents (spec §11). A live read, not part of a snapshot.
pub fn render_prefix(d: &crate::engine::prefix_details::PrefixDetails) -> String {
    let mut o = String::new();
    let _ = writeln!(o, "{}", d.pfx_path);

    section(&mut o, "WINDOWS");
    match (&d.windows, &d.windows_build) {
        (Some(name), Some(build)) => {
            let _ = writeln!(o, "  {name}  (build {build})");
        }
        // An unrecognised build still reports the fact we have.
        (None, Some(build)) => {
            let _ = writeln!(o, "  build {build}  (unrecognised version)");
        }
        _ => {
            let _ = writeln!(o, "  unknown");
        }
    }

    section(&mut o, ".NET");
    if d.dotnet.is_empty() {
        let _ = writeln!(o, "  none installed");
    }
    for v in &d.dotnet {
        let _ = writeln!(o, "  {v}");
    }

    if !d.dlls.is_empty() {
        section(&mut o, "GRAPHICS DLLS");
        for dll in &d.dlls {
            let provider = dll.provider.as_deref().unwrap_or("not recognised");
            let over = dll
                .override_setting
                .as_deref()
                .map(|s| format!("  [{s}]"))
                .unwrap_or_default();
            let _ = writeln!(
                o,
                "  {:<11} {:<13} {:>9}{}",
                dll.name,
                provider,
                crate::render::size(dll.bytes),
                over
            );
            if let Some(target) = &dll.links_to {
                let _ = writeln!(o, "  {:<11}   -> {target}", "");
            }
        }
    }

    section(&mut o, &format!("DLL OVERRIDES ({})", d.dll_overrides.len()));
    for (dll, setting) in &d.dll_overrides {
        let _ = writeln!(o, "  {dll:<44} {setting}");
    }

    if !d.user_data.is_empty() {
        section(&mut o, "YOURS INSIDE THE PREFIX");
        for u in &d.user_data {
            let _ = writeln!(
                o,
                "  {:<14} {:>9}  {} files",
                u.what,
                crate::render::size(u.bytes),
                u.files
            );
        }
        // Proton rebuilds a missing prefix on the next launch; it does not
        // rebuild this. Said here because "delete the prefix and relaunch" is
        // the most repeated advice on every forum, and it is good advice
        // exactly until it costs somebody their saves.
        let _ = writeln!(
            o,
            "\n  Deleting the prefix loses these. Proton builds a new prefix on the next\n  \
             launch, but nothing puts this back."
        );
    }

    section(&mut o, &format!("INSTALLED ({})", d.installed.len()));
    for p in &d.installed {
        let _ = writeln!(o, "  {p}");
    }

    if !d.errors.is_empty() {
        section(&mut o, "UNRESOLVED");
        for e in &d.errors {
            let _ = writeln!(o, "  [{}] {}", e.stage, e.message);
        }
    }

    o
}
