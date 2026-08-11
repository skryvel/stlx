//! Render-time anonymisation, for pasting a report somewhere public.
//!
//! **Not redaction.** `engine::redact` runs at capture and removes secrets,
//! because a stored snapshot must be safe on disk (spec §8). This runs at
//! render and removes *identity* — a username, a home directory, where the
//! libraries are. Those are not secrets, they are merely nobody's business,
//! and a report is far more useful with them than without. So the snapshot
//! stays locally truthful and only the view changes.
//!
//! Off by default for the same reason: the common case is reading your own
//! report, where `<home>` is strictly worse than `/home/you`.

use crate::snapshot::Snapshot;

pub struct Scrubber {
    /// Literal → placeholder, longest literal first.
    paths: Vec<(String, &'static str)>,
    /// Replaced only on word boundaries. See `replace_word`.
    words: Vec<(String, &'static str)>,
}

impl Scrubber {
    /// Build the rules from what this launch told us about itself.
    ///
    /// Everything here comes out of the snapshot's own environment, so the
    /// rules describe *this* machine rather than a guess at what machines look
    /// like. Nothing is inferred from path shape.
    pub fn from_snapshot(snap: &Snapshot) -> Self {
        let get = |key: &str| snap.env.iter().find(|v| v.key == key).map(|v| v.value.clone());

        let mut paths: Vec<(String, &'static str)> = Vec::new();

        // Library roots first only in intent; ordering is fixed below by
        // length, which is what actually matters.
        if let Some(libs) = get("STEAM_COMPAT_LIBRARY_PATHS") {
            for lib in libs.split(':').filter(|p| !p.is_empty()) {
                // The value names `<root>/steamapps`; the root is one up, and
                // it is the root someone would recognise as theirs.
                if let Some(root) = std::path::Path::new(lib).parent() {
                    paths.push((root.to_string_lossy().into_owned(), "<root>"));
                }
            }
        }
        for key in ["STEAM_COMPAT_CLIENT_INSTALL_PATH", "STEAM_BASE_FOLDER"] {
            if let Some(v) = get(key) {
                paths.push((v, "<root>"));
            }
        }
        if let Some(home) = get("HOME") {
            paths.push((home, "<home>"));
        }

        // Mount points last, so a mount that IS the home directory keeps the
        // more informative `<home>` when the two rules tie on length.
        //
        // These need their own rule because a mount point is a PARENT of the
        // library root — `/mnt/games` above `/mnt/games/steam` — so no rule
        // derived from the library path can ever match it. Storage was the one
        // section still naming the machine in anonymous mode.
        for fs in &snap.filesystems {
            paths.push((fs.mount_point.clone(), "<mount>"));
        }

        paths.retain(|(from, _)| from.len() > 1 && from != "/");
        // Longest first, or `/home/you` eats the front of
        // `/home/you/.local/share/Steam` and the longer rule never fires.
        paths.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));
        paths.dedup_by(|a, b| a.0 == b.0);

        let mut words: Vec<(String, &'static str)> = Vec::new();
        for key in ["USER", "LOGNAME", "USERNAME"] {
            if let Some(v) = get(key).filter(|v| v.len() > 1) {
                words.push((v, "<user>"));
            }
        }
        words.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));
        words.dedup_by(|a, b| a.0 == b.0);

        Scrubber { paths, words }
    }

    pub fn text(&self, s: &str) -> String {
        let mut out = s.to_string();
        for (from, to) in &self.paths {
            if out.contains(from.as_str()) {
                out = out.replace(from.as_str(), to);
            }
        }
        for (from, to) in &self.words {
            out = replace_word(&out, from, to);
        }
        out
    }

    /// The same snapshot with every human-readable string scrubbed.
    ///
    /// A copy, never in place: the stored file stays truthful, and a view is
    /// the only thing that changes.
    pub fn snapshot(&self, snap: &Snapshot) -> Snapshot {
        let t = |s: &String| self.text(s);
        let mut out = snap.clone();

        out.game_name = out.game_name.as_ref().map(|s| self.text(s));
        for c in &mut out.applied {
            c.detail = t(&c.detail);
        }
        for link in &mut out.chain {
            link.path = t(&link.path);
            link.args = link.args.iter().map(t).collect();
        }
        out.runtime.container = out.runtime.container.as_ref().map(t);
        out.runtime.container_shim = out.runtime.container_shim.as_ref().map(t);
        out.runtime.windows_layer = out.runtime.windows_layer.as_ref().map(t);
        if let Some(p) = &mut out.prefix {
            p.compat_data_path = t(&p.compat_data_path);
            p.pfx_path = t(&p.pfx_path);
        }
        for fs in &mut out.filesystems {
            fs.path = t(&fs.path);
            fs.mount_point = t(&fs.mount_point);
        }
        for v in &mut out.env {
            v.value = t(&v.value);
        }
        out.vulkan.available_icds = out.vulkan.available_icds.iter().map(t).collect();
        out.vulkan.selected = out.vulkan.selected.as_ref().map(t);
        for log in &mut out.logs {
            log.path = t(&log.path);
        }
        for d in &mut out.input_devices {
            d.name = t(&d.name);
        }
        out.commands.original = out.commands.original.iter().map(t).collect();
        out.commands.straight_proton = out.commands.straight_proton.as_ref().map(t);
        out.commands.shell_into_prefix = out.commands.shell_into_prefix.as_ref().map(t);
        for e in &mut out.errors {
            e.message = t(&e.message);
        }

        out
    }
}

/// Replace `from` only where it stands alone.
///
/// A bare `replace` is wrong here and the counterexample is everywhere: a user
/// called `user` turns `.../Steam/userdata/` into `.../Steam/<user>data/`,
/// which is both wrong and conspicuously so in a pasted report. Boundaries are
/// anything that is not alphanumeric, `_` or `-`.
fn replace_word(haystack: &str, from: &str, to: &str) -> String {
    let boundary = |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '-'));

    let mut out = String::with_capacity(haystack.len());
    let mut rest = haystack;
    while let Some(at) = rest.find(from) {
        let before = rest[..at].chars().next_back();
        let after = rest[at + from.len()..].chars().next();

        out.push_str(&rest[..at]);
        if boundary(before) && boundary(after) {
            out.push_str(to);
        } else {
            out.push_str(from);
        }
        rest = &rest[at + from.len()..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::EnvVar;

    fn snap_with(env: &[(&str, &str)]) -> Snapshot {
        let mut s = Snapshot::empty(1145360);
        s.env = env
            .iter()
            .map(|(k, v)| EnvVar {
                key: k.to_string(),
                value: v.to_string(),
                origin: "steam".to_string(),
                redacted: false,
            })
            .collect();
        s
    }

    fn scrubber() -> Scrubber {
        Scrubber::from_snapshot(&snap_with(&[
            ("HOME", "/home/user"),
            ("USER", "user"),
            ("STEAM_COMPAT_LIBRARY_PATHS", "/mnt/games/steam/steamapps"),
            ("STEAM_COMPAT_CLIENT_INSTALL_PATH", "/home/user/.local/share/Steam"),
        ]))
    }

    #[test]
    fn library_roots_and_home_become_placeholders() {
        let s = scrubber();
        assert_eq!(
            s.text("/mnt/games/steam/steamapps/common/Hades/Hades.exe"),
            "<root>/steamapps/common/Hades/Hades.exe"
        );
        assert_eq!(s.text("/home/user/Documents"), "<home>/Documents");
    }

    #[test]
    fn the_longest_rule_wins() {
        // /home/user is a prefix of the Steam install path. Replacing it first
        // would leave `<home>/.local/share/Steam`, and the longer rule that
        // was supposed to produce `<root>` could then never match.
        let s = scrubber();
        assert_eq!(
            s.text("/home/user/.local/share/Steam/ubuntu12_32/reaper"),
            "<root>/ubuntu12_32/reaper"
        );
    }

    #[test]
    fn a_username_inside_a_longer_word_is_left_alone() {
        // The counterexample that makes a bare replace unusable: `userdata` is
        // a Steam directory, not an occurrence of the name `user`.
        let s = scrubber();
        assert_eq!(s.text("/opt/userdata/thing"), "/opt/userdata/thing");
        assert_eq!(s.text("SteamUser=user"), "SteamUser=<user>");
        assert_eq!(s.text("user-mode"), "user-mode", "hyphenated is still one word");
    }

    #[test]
    fn a_username_standing_alone_is_replaced() {
        let s = scrubber();
        assert_eq!(s.text("owner: user"), "owner: <user>");
        assert_eq!(s.text("/srv/user/x"), "/srv/<user>/x");
    }

    #[test]
    fn nothing_to_scrub_is_not_an_error() {
        let s = Scrubber::from_snapshot(&snap_with(&[]));
        assert_eq!(s.text("/home/user/thing"), "/home/user/thing");
    }

    #[test]
    fn a_mount_point_above_the_library_is_scrubbed_too() {
        // The leak: STEAM_COMPAT_LIBRARY_PATHS gives `/mnt/games/steam`,
        // so `<root>` never matches the `/mnt/games` the Storage
        // section actually prints.
        let mut snap = snap_with(&[
            ("HOME", "/home/user"),
            ("STEAM_COMPAT_LIBRARY_PATHS", "/mnt/games/steam/steamapps"),
        ]);
        snap.filesystems = vec![crate::snapshot::Filesystem {
            what: "prefix".to_string(),
            path: "/mnt/games/steam/steamapps/compatdata/1".to_string(),
            mount_point: "/mnt/games".to_string(),
            fstype: "btrfs".to_string(),
            concern: None,
        }];

        let out = Scrubber::from_snapshot(&snap).snapshot(&snap);
        assert_eq!(out.filesystems[0].mount_point, "<mount>");
        // And the longer rule still wins where it applies.
        assert_eq!(out.filesystems[0].path, "<root>/steamapps/compatdata/1");
    }

    #[test]
    fn a_mount_that_is_home_keeps_the_more_informative_name() {
        let mut snap = snap_with(&[("HOME", "/home/user")]);
        snap.filesystems = vec![crate::snapshot::Filesystem {
            what: "prefix".to_string(),
            path: "/home/user/x".to_string(),
            mount_point: "/home/user".to_string(),
            fstype: "ext4".to_string(),
            concern: None,
        }];

        let out = Scrubber::from_snapshot(&snap).snapshot(&snap);
        assert_eq!(out.filesystems[0].mount_point, "<home>");
    }

    #[test]
    fn nothing_identifying_survives_anywhere_in_the_document() {
        // Field by field, this was already tested and still shipped a leak:
        // the scrubbing was right and six sections of the WINDOW read the
        // unscrubbed snapshot instead. This asserts over the whole serialised
        // document, so a field added later that nobody remembers to scrub
        // fails here rather than in a pasted bug report.
        let mut snap = snap_with(&[
            ("HOME", "/home/user"),
            ("USER", "user"),
            ("STEAM_COMPAT_LIBRARY_PATHS", "/mnt/games/steam/steamapps"),
        ]);
        snap.game_name = Some("A Game".to_string());
        snap.filesystems = vec![crate::snapshot::Filesystem {
            what: "prefix".to_string(),
            path: "/mnt/games/steam/steamapps/compatdata/1".to_string(),
            mount_point: "/mnt/games".to_string(),
            fstype: "btrfs".to_string(),
            concern: None,
        }];
        snap.chain = vec![crate::snapshot::ChainLink {
            role: "game".to_string(),
            path: "/mnt/games/steam/steamapps/common/G/g.exe".to_string(),
            args: vec!["--config=/home/user/.config/g".to_string()],
            version: None,
        }];
        snap.logs = vec![crate::snapshot::LogTarget {
            what: "proton".to_string(),
            path: "/home/user/steam-1.log".to_string(),
            enabled: true,
        }];
        snap.errors = vec![crate::snapshot::EngineError::new(
            "prefix",
            "no pfx under /mnt/games/steam/steamapps/compatdata/1",
        )];
        snap.commands.original = vec!["/home/user/.local/share/Steam/x".to_string()];

        let out = Scrubber::from_snapshot(&snap).snapshot(&snap);
        let json = serde_json::to_string(&out).unwrap();

        for leak in ["/home/user", "/mnt/games"] {
            assert!(!json.contains(leak), "{leak} survived into:\n{json}");
        }
        // The variable NAMES are not identifying and must survive, or the
        // report stops being a report.
        assert!(json.contains("STEAM_COMPAT_LIBRARY_PATHS"));
        assert!(json.contains("btrfs"));
    }

    #[test]
    fn a_root_of_slash_is_ignored() {
        // HOME=/ would otherwise turn every path in the report into <home>…
        let s = Scrubber::from_snapshot(&snap_with(&[("HOME", "/")]));
        assert_eq!(s.text("/usr/bin/proton"), "/usr/bin/proton");
    }

    #[test]
    fn the_snapshot_copy_is_scrubbed_and_the_original_is_not() {
        let mut original = snap_with(&[("HOME", "/home/user"), ("USER", "user")]);
        original.prefix = Some(crate::snapshot::Prefix {
            compat_data_path: "/home/user/compatdata/1".to_string(),
            pfx_path: "/home/user/compatdata/1/pfx".to_string(),
            exists: true,
            wine_version: None,
        });

        let scrubbed = Scrubber::from_snapshot(&original).snapshot(&original);

        assert_eq!(scrubbed.prefix.unwrap().pfx_path, "<home>/compatdata/1/pfx");
        assert_eq!(
            original.prefix.unwrap().pfx_path,
            "/home/user/compatdata/1/pfx",
            "the stored snapshot stays truthful"
        );
    }
}
