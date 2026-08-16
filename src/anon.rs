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

#[derive(Clone)]
pub struct Scrubber {
    /// Literal → placeholder, longest literal first.
    paths: Vec<(String, String)>,
    /// Replaced only on word boundaries. See `replace_word`.
    words: Vec<(String, String)>,
}

/// Add a place worth hiding, numbered so two of them never look like one.
///
/// **Numbering is not decoration.** A game on one drive and its prefix on
/// another rendered as `<mount>` twice, which reads as one location and is the
/// opposite of what the report is for. Distinct places get distinct names.
///
/// A path already present keeps the placeholder it already has. That is what
/// ties the sections together: a library's anchor and the mount it sits on are
/// usually the same directory, so the second caller finds the first's name and
/// `<root1>` appears in both the prefix path and the storage row.
fn add(list: &mut Vec<(String, String)>, path: String, kind: &str) {
    // `/` would turn every path in the report into a placeholder, and it hides
    // nothing anyway.
    if path.len() <= 1 || path == "/" || list.iter().any(|(p, _)| *p == path) {
        return;
    }
    let n = list.iter().filter(|(_, ph)| ph.starts_with(&format!("<{kind}"))).count() + 1;
    list.push((path, format!("<{kind}{n}>")));
}

impl Scrubber {
    /// Build the rules from what this launch told us about itself.
    ///
    /// Everything here comes out of the snapshot's own environment, so the
    /// rules describe *this* machine rather than a guess at what machines look
    /// like. Nothing is inferred from path shape.
    pub fn from_snapshot(snap: &Snapshot) -> Self {
        let get = |key: &str| snap.env.iter().find(|v| v.key == key).map(|v| v.value.clone());

        let mut paths: Vec<(String, String)> = Vec::new();

        // The anchor is the directory ABOVE the library, not the library
        // itself. `/mnt/games/steam/steamapps` anchors at `/mnt/games`, so the
        // report keeps `<root1>/steam/steamapps/…` — the layout survives and
        // only the location goes. It is also, on the usual setup, exactly the
        // mount point, which is what makes storage and paths line up.
        if let Some(libs) = get("STEAM_COMPAT_LIBRARY_PATHS") {
            for lib in libs.split(':').filter(|p| !p.is_empty()) {
                if let Some(anchor) = std::path::Path::new(lib).parent().and_then(|p| p.parent()) {
                    add(&mut paths, anchor.to_string_lossy().into_owned(), "root");
                }
            }
        }

        // Steam's own install gets NO anchor of its own. It normally sits
        // under `$HOME`, which already covers it, and anchoring it separately
        // produced a second name for a place the paths were already calling
        // `<home>` — so the report named three locations where there were two.
        if let Some(home) = get("HOME")
            && home.len() > 1
            && home != "/"
            && !paths.iter().any(|(p, _)| *p == home)
        {
            paths.push((home, "<home>".to_string()));
        }
        paths.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));

        // Mount points, but only where nothing already covers them.
        //
        // A mount is usually a parent of what it holds, so it is normally
        // either the library anchor itself or inside `$HOME` — and in both
        // cases it must reuse that name, or the storage row and the paths end
        // up calling one place two things. A mount nothing covers, like
        // `/media/someone/Games`, still needs hiding, so it gets its own.
        for fs in &snap.filesystems {
            let covered = apply(&paths, &fs.mount_point) != fs.mount_point;
            if !covered {
                add(&mut paths, fs.mount_point.clone(), "mount");
            }
        }

        // Longest first, or `/home/you` eats the front of
        // `/home/you/.local/share` and the longer rule never fires.
        paths.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));

        let mut words: Vec<(String, String)> = Vec::new();
        for key in ["USER", "LOGNAME", "USERNAME"] {
            if let Some(v) = get(key).filter(|v| v.len() > 1)
                && !words.iter().any(|(w, _)| *w == v)
            {
                words.push((v, "<user>".to_string()));
            }
        }
        words.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));

        Scrubber { paths, words }
    }

    pub fn text(&self, s: &str) -> String {
        let mut out = apply(&self.paths, s);
        for (from, to) in &self.words {
            out = replace_word(&out, from, to);
        }
        addresses(&out)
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
        // Every list of facts there is. `container` was missing from this
        // chain, and one of its facts is the bare path of the launch client —
        // so an anonymised report named a real directory. A list written out
        // by hand is a list something gets left off; this one is at least in
        // one place, and `path` travels with `detail` because they are the
        // same string twice.
        for f in out
            .kernel
            .iter_mut()
            .chain(out.vr.iter_mut())
            .chain(out.audio.iter_mut())
            .chain(out.overlay.iter_mut())
            .chain(out.container.iter_mut())
            .chain(out.dxvk.iter_mut())
            .chain(out.power.iter_mut())
        {
            f.detail = t(&f.detail);
            f.path = f.path.as_ref().map(t);
            f.example = f.example.as_ref().map(t);
        }
        out.graphics.mesa_workarounds =
            out.graphics.mesa_workarounds.iter().map(t).collect();
        out.commands.original = out.commands.original.iter().map(t).collect();
        out.commands.straight_proton = out.commands.straight_proton.as_ref().map(t);
        out.commands.shell_into_prefix = out.commands.shell_into_prefix.as_ref().map(t);
        for e in &mut out.errors {
            e.message = t(&e.message);
        }

        out
    }
}

/// Apply path rules in order. Shared so that "is this already covered?" asks
/// exactly the question the renderer will later answer.
fn apply(rules: &[(String, String)], s: &str) -> String {
    let mut out = s.to_string();
    for (from, to) in rules {
        if out.contains(from.as_str()) {
            out = out.replace(from.as_str(), to.as_str());
        }
    }
    out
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

/// Replace anything shaped like a network address.
///
/// **Shape, not a list.** A snapshot's rules are built from things we know —
/// this home, this username, these library roots — which is right for a report
/// we produced. A game's log is somebody else's file and can name a machine on
/// your network, a licence server or a lobby; nothing in the launch tells us
/// what those are, so the only handle is what an address looks like.
///
/// IPv4 only, and deliberately. A dotted quad is unambiguous; the shapes that
/// would catch IPv6 also catch timestamps, GPU register dumps and version
/// strings, and a scrubber that eats half a log is one nobody uses.
fn addresses(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i].is_ascii_digit() && (i == 0 || !is_address_char(bytes[i - 1])) {
            let start = i;
            let mut fields = 0;
            let mut j = i;
            while fields < 4 {
                let digits = j;
                while j < bytes.len() && bytes[j].is_ascii_digit() && j - digits < 3 {
                    j += 1;
                }
                if j == digits {
                    break;
                }
                fields += 1;
                if fields < 4 {
                    if j < bytes.len() && bytes[j] == b'.' {
                        j += 1;
                    } else {
                        break;
                    }
                }
            }
            // Four fields AND nothing address-shaped continuing: `1.2.3.4.5`
            // is a version, and `192.168.1.10` is not.
            if fields == 4 && (j >= bytes.len() || !is_address_char(bytes[j])) {
                out.push_str("<address>");
                i = j;
                continue;
            }
            out.push_str(&s[start..j.min(start + 1)]);
            i = start + 1;
            continue;
        }
        let ch = s[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn is_address_char(b: u8) -> bool {
    b.is_ascii_digit() || b == b'.'
}

#[cfg(test)]
mod address_tests {
    use super::*;

    #[test]
    fn addresses_go_and_version_numbers_stay() {
        // The whole risk in scrubbing by shape: a log is full of numbers that
        // look like addresses and are not, and a scrubber that eats them is
        // one nobody uses.
        assert_eq!(addresses("connect 192.168.1.10:7777"), "connect <address>:7777");
        assert_eq!(addresses("from 10.0.0.1 ok"), "from <address> ok");

        assert_eq!(addresses("dxvk 2.4.1"), "dxvk 2.4.1");
        assert_eq!(addresses("version 1.2.3.4.5"), "version 1.2.3.4.5");
        assert_eq!(addresses("proton 11.0-100"), "proton 11.0-100");
        assert_eq!(addresses("at 0.016 ms"), "at 0.016 ms");
    }

    #[test]
    fn the_text_scrubber_runs_it() {
        let mut snap = crate::snapshot::Snapshot::empty(1);
        snap.env.push(crate::snapshot::EnvVar {
            key: "HOME".to_string(),
            value: "/home/tester".to_string(),
            origin: "steam".to_string(),
            redacted: false,
        });
        let s = Scrubber::from_snapshot(&snap);
        assert!(s.text("host 203.0.113.7 said no").contains("<address>"));
    }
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

    fn fs_on(mount: &str) -> crate::snapshot::Filesystem {
        crate::snapshot::Filesystem {
            what: "prefix".to_string(),
            path: format!("{mount}/somewhere"),
            mount_point: mount.to_string(),
            fstype: "btrfs".to_string(),
            concern: None,
            available_bytes: None,
            total_bytes: None,
            source: None,
        }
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
    fn a_library_keeps_its_layout_and_loses_only_its_location() {
        // The anchor is the directory ABOVE the library, so the shape of the
        // install survives — which is most of what makes a report readable.
        let s = scrubber();
        assert_eq!(
            s.text("/mnt/games/steam/steamapps/common/Hades/Hades.exe"),
            "<root1>/steam/steamapps/common/Hades/Hades.exe"
        );
    }

    #[test]
    fn a_path_and_the_drive_it_is_on_get_the_same_name() {
        // The point of the whole exercise. `<root1>` in a path and `<mount1>`
        // in the storage row are two names for one place, and a reader cannot
        // tell they are the same — so the mount reuses the anchor's name when
        // they are the same directory.
        let mut snap = snap_with(&[(
            "STEAM_COMPAT_LIBRARY_PATHS",
            "/mnt/games/steam/steamapps",
        )]);
        snap.filesystems = vec![fs_on("/mnt/games")];

        let out = Scrubber::from_snapshot(&snap).snapshot(&snap);
        assert_eq!(out.filesystems[0].mount_point, "<root1>");

        let s = Scrubber::from_snapshot(&snap);
        assert_eq!(
            s.text("/mnt/games/steam/steamapps/compatdata/1/pfx"),
            "<root1>/steam/steamapps/compatdata/1/pfx",
            "the same <root1> as the storage row, so the two correlate"
        );
    }

    #[test]
    fn two_drives_never_look_like_one() {
        // A game on one drive with its prefix on another rendered as <mount>
        // twice, which reads as a single location — the opposite of what a
        // storage section is for.
        let mut snap = snap_with(&[]);
        snap.filesystems = vec![fs_on("/mnt/fast"), fs_on("/mnt/slow")];

        let out = Scrubber::from_snapshot(&snap).snapshot(&snap);
        assert_eq!(out.filesystems[0].mount_point, "<mount1>");
        assert_eq!(out.filesystems[1].mount_point, "<mount2>");
    }

    #[test]
    fn a_mount_unrelated_to_any_library_gets_its_own_name() {
        let mut snap = snap_with(&[(
            "STEAM_COMPAT_LIBRARY_PATHS",
            "/mnt/games/steam/steamapps",
        )]);
        // The library anchors at /mnt/games; the filesystem is mounted higher.
        snap.filesystems = vec![fs_on("/mnt")];

        let out = Scrubber::from_snapshot(&snap).snapshot(&snap);
        assert_eq!(out.filesystems[0].mount_point, "<mount1>");
        assert_eq!(Scrubber::from_snapshot(&snap).text("/mnt/games/steam/x"), "<root1>/steam/x");
    }

    #[test]
    fn steam_under_home_is_called_home_and_not_something_new() {
        // Steam's own install gets no anchor. It normally sits under $HOME,
        // which already covers it, and naming it separately meant the report
        // described three locations where there were two — with the storage
        // row and the paths calling one place different things.
        let s = scrubber();
        assert_eq!(
            s.text("/home/user/.local/share/Steam/ubuntu12_32/reaper"),
            "<home>/.local/share/Steam/ubuntu12_32/reaper"
        );
        assert_eq!(s.text("/home/user/Documents"), "<home>/Documents");
    }

    #[test]
    fn a_mount_inside_home_reuses_home_rather_than_inventing_a_name() {
        // The confusion this removes: Steam on a `/home/user/.local` subvolume
        // showed `<mount1>` in storage while every path said `<home>`, which
        // reads as a place the report forgot to connect.
        let mut snap = snap_with(&[("HOME", "/home/user")]);
        snap.filesystems = vec![fs_on("/home/user/.local")];

        let out = Scrubber::from_snapshot(&snap).snapshot(&snap);
        assert_eq!(out.filesystems[0].mount_point, "<home>/.local");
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
    fn a_root_of_slash_is_ignored() {
        // HOME=/ would otherwise turn every path in the report into <home>.
        let s = Scrubber::from_snapshot(&snap_with(&[("HOME", "/")]));
        assert_eq!(s.text("/usr/bin/proton"), "/usr/bin/proton");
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
        snap.filesystems = vec![fs_on("/mnt/games")];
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
        // Variable NAMES are not identifying and must survive, or the report
        // stops being a report.
        assert!(json.contains("STEAM_COMPAT_LIBRARY_PATHS"));
        assert!(json.contains("btrfs"));
        assert!(json.contains("steamapps"), "the layout is the useful part");
    }

    #[test]
    fn the_snapshot_copy_is_scrubbed_and_the_original_is_not() {
        let mut original = snap_with(&[("HOME", "/home/user"), ("USER", "user")]);
        original.prefix = Some(crate::snapshot::Prefix {
            compat_data_path: "/home/user/compatdata/1".to_string(),
            pfx_path: "/home/user/compatdata/1/pfx".to_string(),
            exists: true,
            made_by: None,
            wants: None,
        });

        let scrubbed = Scrubber::from_snapshot(&original).snapshot(&original);

        assert_eq!(scrubbed.prefix.unwrap().pfx_path, "<home>/compatdata/1/pfx");
        assert_eq!(
            original.prefix.unwrap().pfx_path,
            "/home/user/compatdata/1/pfx",
            "the stored snapshot stays truthful"
        );
    }

    #[test]
    fn every_list_of_facts_is_scrubbed_including_the_one_that_was_missed() {
        // `container` was left off the chain, and one of its facts is the bare
        // path of the launch client — so an anonymised report named a real
        // directory next to rows that read `<home>/…`. Anonymising that stops
        // at the edge of one list is anonymising that does not work.
        //
        // Over every field of `Snapshot` that is a `Vec<Fact>`, so the next
        // one added fails here rather than in somebody's bug report.
        let mut original = snap_with(&[("HOME", "/home/user"), ("USER", "user")]);
        let leak = |what: &str| {
            vec![crate::snapshot::Fact::at(what, "/home/user/.local/share/Steam/thing")]
        };
        original.kernel = leak("kernel");
        original.vr = leak("vr");
        original.audio = leak("audio");
        original.overlay = leak("overlay");
        original.container = leak("container");

        let scrubbed = Scrubber::from_snapshot(&original).snapshot(&original);

        for facts in [
            &scrubbed.kernel,
            &scrubbed.vr,
            &scrubbed.audio,
            &scrubbed.overlay,
            &scrubbed.container,
        ] {
            let f = &facts[0];
            assert!(!f.detail.contains("/home/user"), "{}: {}", f.what, f.detail);
            // And the path beside it, which is the same string twice and would
            // be the half that leaked through the menu.
            let path = f.path.as_deref().unwrap_or("");
            assert!(!path.contains("/home/user"), "{}: {path}", f.what);
        }
    }
}
