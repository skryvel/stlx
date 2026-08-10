//! What changed between two launches.
//!
//! A structural diff, not a text diff: the snapshot is typed, so we can say
//! "Proton changed" rather than making someone read two walls of output and
//! spot it. This is the "it worked yesterday" feature, and it exists because
//! keeping history was nearly free once snapshots were being written anyway
//! (spec §8).

use crate::snapshot::{EnvVar, Snapshot};
use std::collections::BTreeMap;
use std::fmt::Write;

pub fn render(old: &Snapshot, new: &Snapshot) -> String {
    let mut o = String::new();
    let mut changes = 0;

    let _ = writeln!(
        o,
        "{}  [{}]",
        new.game_name.as_deref().unwrap_or("(unknown game)"),
        new.appid
    );
    let _ = writeln!(o, "  from  {}", old.recorded_at_unix);
    let _ = writeln!(o, "  to    {}", new.recorded_at_unix);

    changes += runtime(&mut o, old, new);
    changes += chain(&mut o, old, new);
    changes += prefix(&mut o, old, new);
    changes += storage(&mut o, old, new);
    changes += vulkan(&mut o, old, new);
    changes += logs(&mut o, old, new);
    changes += environment(&mut o, old, new);

    if changes == 0 {
        let _ = writeln!(o, "\nNo differences.");
    }

    o
}

fn heading(o: &mut String, title: &str) {
    let _ = writeln!(o, "\n{title}");
}

/// `-` old, `+` new — the convention everyone already reads.
fn changed(o: &mut String, label: &str, old: &str, new: &str) {
    let _ = writeln!(o, "  {label}");
    let _ = writeln!(o, "    - {old}");
    let _ = writeln!(o, "    + {new}");
}

fn opt(v: Option<&str>) -> &str {
    v.unwrap_or("(none)")
}

fn runtime(o: &mut String, old: &Snapshot, new: &Snapshot) -> usize {
    let pairs: [(&str, Option<&str>, Option<&str>); 3] = [
        ("container", old.runtime.container.as_deref(), new.runtime.container.as_deref()),
        (
            "container shim",
            old.runtime.container_shim.as_deref(),
            new.runtime.container_shim.as_deref(),
        ),
        (
            "windows layer",
            old.runtime.windows_layer.as_deref(),
            new.runtime.windows_layer.as_deref(),
        ),
    ];

    let mut n = 0;
    for (label, a, b) in pairs {
        if a != b {
            if n == 0 {
                heading(o, "RUNTIME");
            }
            changed(o, label, opt(a), opt(b));
            n += 1;
        }
    }
    if old.runtime.flatpak != new.runtime.flatpak {
        if n == 0 {
            heading(o, "RUNTIME");
        }
        changed(o, "flatpak", &old.runtime.flatpak.to_string(), &new.runtime.flatpak.to_string());
        n += 1;
    }
    n
}

/// A game moved to another drive is the other good answer to "it worked
/// yesterday", and one nobody thinks to mention when reporting it.
fn storage(o: &mut String, old: &Snapshot, new: &Snapshot) -> usize {
    let by_what = |s: &Snapshot| -> BTreeMap<String, String> {
        s.filesystems
            .iter()
            .map(|f| (f.what.clone(), format!("{} on {}", f.fstype, f.mount_point)))
            .collect()
    };
    let (a, b) = (by_what(old), by_what(new));

    let mut whats: Vec<&String> = a.keys().chain(b.keys()).collect();
    whats.sort();
    whats.dedup();

    let mut n = 0;
    for what in whats {
        let (x, y) = (a.get(what), b.get(what));
        if x == y {
            continue;
        }
        if n == 0 {
            heading(o, "STORAGE");
        }
        changed(o, what, opt(x.map(String::as_str)), opt(y.map(String::as_str)));
        n += 1;
    }
    n
}

fn chain(o: &mut String, old: &Snapshot, new: &Snapshot) -> usize {
    let by_role = |s: &Snapshot| -> BTreeMap<String, (String, Option<String>)> {
        s.chain
            .iter()
            .map(|l| (l.role.clone(), (l.path.clone(), l.version.clone())))
            .collect()
    };
    let (a, b) = (by_role(old), by_role(new));

    let mut roles: Vec<&String> = a.keys().chain(b.keys()).collect();
    roles.sort();
    roles.dedup();

    let mut n = 0;
    for role in roles {
        match (a.get(role), b.get(role)) {
            (Some(x), Some(y)) if x == y => {}
            (Some(x), Some(y)) => {
                if n == 0 {
                    heading(o, "CHAIN");
                }
                if x.0 != y.0 {
                    changed(o, role, &x.0, &y.0);
                }
                if x.1 != y.1 {
                    // The single most likely answer to "it worked yesterday".
                    changed(
                        o,
                        &format!("{role} version"),
                        opt(x.1.as_deref()),
                        opt(y.1.as_deref()),
                    );
                }
                n += 1;
            }
            (Some(x), None) => {
                if n == 0 {
                    heading(o, "CHAIN");
                }
                let _ = writeln!(o, "  {role}\n    - {}", x.0);
                n += 1;
            }
            (None, Some(y)) => {
                if n == 0 {
                    heading(o, "CHAIN");
                }
                let _ = writeln!(o, "  {role}\n    + {}", y.0);
                n += 1;
            }
            (None, None) => {}
        }
    }
    n
}

fn prefix(o: &mut String, old: &Snapshot, new: &Snapshot) -> usize {
    let facts = |s: &Snapshot| {
        s.prefix.as_ref().map(|p| (p.exists, p.wine_version.clone(), p.pfx_path.clone()))
    };
    let (a, b) = (facts(old), facts(new));
    if a == b {
        return 0;
    }

    heading(o, "PREFIX");
    match (a, b) {
        (Some(x), Some(y)) => {
            if x.2 != y.2 {
                changed(o, "path", &x.2, &y.2);
            }
            if x.0 != y.0 {
                changed(o, "exists", &x.0.to_string(), &y.0.to_string());
            }
            if x.1 != y.1 {
                changed(o, "wine version", opt(x.1.as_deref()), opt(y.1.as_deref()));
            }
        }
        (Some(x), None) => {
            let _ = writeln!(o, "    - {}", x.2);
        }
        (None, Some(y)) => {
            let _ = writeln!(o, "    + {}", y.2);
        }
        (None, None) => {}
    }
    1
}

fn vulkan(o: &mut String, old: &Snapshot, new: &Snapshot) -> usize {
    if old.vulkan.selected == new.vulkan.selected
        && old.vulkan.selected_via == new.vulkan.selected_via
    {
        return 0;
    }
    heading(o, "VULKAN");
    changed(
        o,
        "selected",
        opt(old.vulkan.selected.as_deref()),
        opt(new.vulkan.selected.as_deref()),
    );
    1
}

fn logs(o: &mut String, old: &Snapshot, new: &Snapshot) -> usize {
    let state = |s: &Snapshot| -> BTreeMap<String, bool> {
        s.logs.iter().map(|l| (l.what.clone(), l.enabled)).collect()
    };
    let (a, b) = (state(old), state(new));

    let mut n = 0;
    for (what, was) in &a {
        if let Some(now) = b.get(what)
            && was != now
        {
            if n == 0 {
                heading(o, "LOGS");
            }
            let f = |v: bool| if v { "on" } else { "off" };
            changed(o, what, f(*was), f(*now));
            n += 1;
        }
    }
    n
}

fn environment(o: &mut String, old: &Snapshot, new: &Snapshot) -> usize {
    fn map(s: &Snapshot) -> BTreeMap<&str, &EnvVar> {
        s.env.iter().map(|v| (v.key.as_str(), v)).collect()
    }
    let (a, b) = (map(old), map(new));

    let mut added: Vec<&EnvVar> = Vec::new();
    let mut removed: Vec<&EnvVar> = Vec::new();
    let mut modified: Vec<(&EnvVar, &EnvVar)> = Vec::new();

    for (key, x) in &a {
        match b.get(key) {
            None => removed.push(x),
            Some(y) if x.value != y.value => modified.push((x, y)),
            Some(_) => {}
        }
    }
    for (key, y) in &b {
        if !a.contains_key(key) {
            added.push(y);
        }
    }

    if added.is_empty() && removed.is_empty() && modified.is_empty() {
        return 0;
    }

    heading(o, "ENVIRONMENT");
    for v in &added {
        let _ = writeln!(o, "  + {}={}  [{}]", v.key, v.value, v.origin);
    }
    for v in &removed {
        let _ = writeln!(o, "  - {}={}  [{}]", v.key, v.value, v.origin);
    }
    for (x, y) in &modified {
        // Origin is worth showing: a value that changed AND moved from
        // inherited to launch-options is a different story from one that
        // merely changed.
        let origin =
            if x.origin == y.origin { y.origin.clone() } else { format!("{} → {}", x.origin, y.origin) };
        let _ = writeln!(o, "  ~ {}  [{origin}]", x.key);
        let _ = writeln!(o, "    - {}", x.value);
        let _ = writeln!(o, "    + {}", y.value);
    }

    added.len() + removed.len() + modified.len()
}
