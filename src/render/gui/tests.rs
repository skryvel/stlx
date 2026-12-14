//! What the window is tested by.
//!
//! Two kinds, and the split is the interesting part. `rendered` drives the
//! real app through a headless harness and asks what ended up on screen;
//! `pieces` asks the tables and the board directly, with no window at all.
//! The second kind is fast and exact and cannot see a layout bug — which is
//! how a blank window reached a tagged release.

use super::*;

/// The window, rendered without a compositor.
///
/// **Why this exists.** Every GUI change until now was verified by reasoning
/// about egui's layout rules, and twice that was wrong in ways no test could
/// see: controls drawn on top of the title, and then a header that took the
/// whole window and left the report blank — which reached a tagged release.
/// Both are obvious in a picture and invisible in the source.
///
/// The same harness makes the README's screenshots, from a recorded fixture
/// rather than from whoever is holding the machine: the paths in the image are
/// the fixture's, so no real home directory, username or library can leak into
/// a document meant to be published.
mod rendered {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::NodeT;

    /// A snapshot of a recorded launch — Hades under Proton in the Steam
    /// Linux Runtime. Never the machine running the test.
    pub(super) fn recorded() -> Snapshot {
        let input =
            crate::engine::input::LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap();
        let mut snap = crate::engine::build_snapshot(&input);
        // The recording is Hades. A name normally comes from Steam's appinfo,
        // which a fixture has no copy of, so it is supplied here rather than
        // published as "(unknown game)" — it is the truth about this launch,
        // not decoration.
        snap.game_name = Some("Hades".to_string());
        snap
    }

    /// Settings as somebody mid-experiment would have them: one variable
    /// applying, one set aside with its value kept.
    fn mid_experiment() -> Editing {
        let mut config = crate::config::Config::new();
        crate::render::edit::set_env(
            &mut config,
            "1145360",
            crate::render::edit::Scope::Game,
            "RUST_LOG",
            "xrizer=all,trace",
        );
        crate::render::edit::set_env_keeping_previous(
            &mut config,
            "1145360",
            crate::render::edit::Scope::Game,
            "RUST_LOG",
            "warn",
        );
        crate::render::edit::set_env(
            &mut config,
            "1145360",
            crate::render::edit::Scope::Default,
            "PROTON_LOG",
            "1",
        );
        crate::render::edit::swap_env(
            &mut config,
            "1145360",
            crate::render::edit::Scope::Default,
            "PROTON_LOG",
        );
        Editing {
            path: std::path::PathBuf::from("/home/user/.config/stlx/config.toml"),
            config,
            tools: Vec::new(),
            steam_choice: None,
            resolve: None,
        }
    }

    fn inspector_editing(state: crate::uistate::UiState, editing: Option<Editing>) -> Inspector {
        Inspector::new(
            recorded(),
            Mode::Inspect,
            editing,
            true,
            crate::engine::input::LaunchInput::from_process(Vec::new(), true),
            &state,
        )
    }

    fn inspector(state: crate::uistate::UiState) -> Inspector {
        inspector_editing(state, None)
    }

    /// Run the window for a few passes and read back what it drew.
    ///
    /// More than one pass because egui settles over frames — a collapsing
    /// header's openness is animated, and the first frame of a scroll area
    /// does not know its own extent yet.
    /// Run the real app for a few passes and read back what it drew.
    ///
    /// `build_eframe`, not `build_ui`: kittest's ui harness wraps the closure
    /// in a frame of its own, so `available_rect` is not the viewport and the
    /// panel geometry is not the real one — which is exactly the thing being
    /// tested. Driving `eframe::App` runs the same code path as the window.
    ///
    /// `run_steps`, not `run`: this window asks for a repaint every frame on
    /// purpose — it polls for Steam's Stop signal and for the gamepad — so
    /// "run until it settles" never terminates, and `run` treats that as an
    /// error. A fixed number of passes is what settling means here.
    fn harness(state: crate::uistate::UiState) -> Harness<'static, Inspector> {
        harness_editing(state, None)
    }

    fn harness_editing(
        state: crate::uistate::UiState,
        editing: Option<Editing>,
    ) -> Harness<'static, Inspector> {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1100.0, 900.0))
            .build_eframe(move |cc| {
                // As `show` does, so the harness lays out at the same scale
                // the window will.
                cc.egui_ctx.set_zoom_factor(state.zoom);
                inspector_editing(state, editing)
            });
        harness.run_steps(4);
        harness
    }

    /// What is on screen, and where.
    ///
    /// The accessibility tree alone is NOT a test of visibility: laid-out
    /// widgets appear in it whether or not they ended up inside the window.
    /// That was measured, not assumed — the first version of this test passed
    /// against the very bug it was written for. The rectangle is the fact that
    /// matters, so it travels with the label.
    fn drawn(harness: &Harness<'static, Inspector>) -> Vec<(String, egui::Rect)> {
        harness
            .root()
            .children_recursive()
            .filter_map(|n| {
                n.accesskit_node().label().map(|l| (l.to_string(), n.rect()))
            })
            .collect()
    }

    #[test]
    fn the_window_actually_draws_the_report() {
        // The blank-window bug, as a test. It would have failed on the commit
        // that shipped: the header panel took the whole window and every
        // section below it had nowhere to go.
        let h = harness(crate::uistate::UiState::default());
        let seen = drawn(&h);
        let viewport = h.ctx.viewport_rect();
        let joined: String = seen
            .iter()
            .map(|(l, r)| format!("{l}  @ y {:.0}..{:.0}", r.min.y, r.max.y))
            .collect::<Vec<_>>()
            .join("\n");

        // Section headings, not values: the accessibility tree carries
        // interactive nodes, and a heading is the button that opens one. It is
        // the right thing to assert anyway — in the blank window the controls
        // were still on screen and every section was gone.
        // What THIS fixture produces. Storage and GPU are absent on purpose:
        // the recording has no mount table and no sysfs, so those sections
        // have nothing to say and correctly do not render. Listing them here
        // would be asserting the fixture is a whole machine, which it is not.
        let sections = [
            "Runtime", "Chain", "Prefix", "Vulkan", "Kernel", "Audio", "Logs", "Commands",
            "Environment", "Unresolved",
        ];
        for expected in sections {
            assert!(
                seen.iter().any(|(l, _)| l.contains(expected)),
                "`{expected}` is not in the window at all. What is:\n{joined}"
            );
        }

        // And the report has to START near the top.
        //
        // Presence in the tree is not visibility: laid-out widgets appear in
        // it whether or not they ended up on screen. That was measured, not
        // assumed — the first two versions of this test passed against the
        // very bug they were written for, once because labels survive being
        // pushed off-screen and once because kittest's ui harness wraps the
        // app in a frame of its own instead of using the real panels.
        //
        // What does discriminate is where the report begins. Measured on the
        // shipped bug, the first section started at y 429 of 900 because the
        // header had taken the space; correct, it starts at 89. So: a header
        // is a header, not a quarter of the page. Deliberately loose, because
        // the number that matters is the order of magnitude, not the pixel.
        let top = seen
            .iter()
            .filter(|(l, _)| sections.contains(&l.as_str()))
            .map(|(_, r)| r.min.y)
            .fold(f32::INFINITY, f32::min);
        let budget = viewport.height() * 0.25;
        assert!(
            top < budget,
            "the report does not start until y {top:.0}, past the {budget:.0} a header may \
             have of a {:.0}-tall window. Something above it is taking the space:\n{joined}",
            viewport.height(),
        );
    }

    #[test]
    fn the_report_is_the_bulk_of_the_window() {
        // Deliberately coarse. The specific failure was one container taking
        // all the space, and any future variant of that shows up as a report
        // that has almost nothing in it — whatever the cause.
        let labels = drawn(&harness(crate::uistate::UiState::default()));
        assert!(
            labels.len() > 15,
            "only {} things drew; the window is nearly empty:\n{}",
            labels.len(),
            labels.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>().join("\n")
        );
    }

    #[test]
    fn settings_buttons_keep_their_column_beside_a_long_checklist() {
        // Reported with a screenshot: "the right side gets slim". A checklist
        // variable (DXVK_HUD, MANGOHUD_CONFIG) took the width the buttons after
        // it needed, `set aside` stood one letter to a line down the window's
        // edge, and `remove` went past it. Measured at the reporter's size —
        // a 1763px window at zoom 1.7 — because that is where it showed.
        let mut config = crate::config::Config::new();
        let game = crate::render::edit::Scope::Game;
        for (key, value) in [("DXVK_HUD", "fps"), ("MANGOHUD_CONFIG", "fps"), ("MANGOHUD", "0")] {
            crate::render::edit::set_env(&mut config, "1145360", game, key, value);
        }
        crate::render::edit::set_env(&mut config, "1145360", game, "HELPER_EXE", "c:\\logi-tf-relay.exe");
        crate::render::edit::swap_env(&mut config, "1145360", game, "HELPER_EXE");
        let editing = Editing {
            path: std::path::PathBuf::from("/home/user/.config/stlx/config.toml"),
            config,
            tools: Vec::new(),
            steam_choice: None,
            resolve: None,
        };
        let mut h = Harness::builder()
            .with_size(egui::vec2(1763.0 / 1.7, 606.0))
            .build_eframe(move |cc| {
                cc.egui_ctx.set_zoom_factor(1.7);
                inspector_editing(crate::uistate::UiState::default(), Some(editing))
            });
        h.run_steps(6);

        let right = h.ctx.viewport_rect().max.x;
        let buttons: Vec<(String, egui::Rect)> = drawn(&h)
            .into_iter()
            .filter(|(l, _)| {
                *l == iconic(icon::TRASH, "remove")
                    || *l == iconic(icon::PAUSE_CIRCLE, "set aside")
                    || l.contains("  use ")
            })
            .collect();
        assert!(buttons.len() >= 4, "the settings rows are not on screen: {buttons:?}");
        for (label, r) in &buttons {
            assert!(r.max.x <= right, "`{label}` runs past the window's edge: {r:?} against {right}");
            // One line of text, not a column of letters.
            assert!(r.height() < 40.0, "`{label}` has been squeezed into {:.0}pt of height", r.height());
        }
    }

    #[test]
    fn a_notice_said_twice_is_new_twice() {
        // The reason notices are timed at all: `copy`, then `copy` again, left
        // the same "copied" in the same place, and the second press looked
        // like nothing happening. Each saying has to restart the highlight.
        let mut app = inspector(crate::uistate::UiState::default());
        app.tell((true, "copied".to_string()));
        app.notice_said = Some(12.0); // drawn, and settling
        app.tell((true, "copied".to_string()));
        assert_eq!(app.notice_said, None, "the repeat should be marked new, not left settled");
    }

    #[test]
    fn every_icon_on_a_window_button_can_be_drawn() {
        for label in [
            iconic_wide(icon::PLAY, "Run"),
            iconic_wide(icon::EYE, "Run and watch"),
            iconic_wide(icon::STEAM_LOGO, "Run original"),
            iconic_wide(icon::X, "Cancel"),
            iconic(icon::COPY, "copy report"),
            iconic_wide(icon::STOP_CIRCLE, "Stop the game"),
            iconic_wide(icon::ARROW_CLOCKWISE, "Start it again"),
            iconic_wide(icon::SLIDERS_HORIZONTAL, "Adjust and start again"),
            iconic_wide(icon::FILE_TEXT, "Look at the report"),
            iconic_wide(icon::PLAY, "Continue anyway"),
        ] {
            assert!(drawable(&label), "{label:?} has a character no loaded font can draw");
        }
    }

    /// The images in the README, made from a recording.
    ///
    /// **Not a test — a generator**, which is why it is inert unless asked.
    /// Run it with a destination and it writes PNGs:
    ///
    /// ```sh
    /// STLX_SCREENSHOTS=docs/img cargo test --lib screenshots
    /// ```
    ///
    /// The whole point is that nobody's desktop is in them. The window is
    /// rendered from `tests/fixtures/slr-proton`, a launch recorded and
    /// scrubbed by hand, so the home directory, username and library paths in
    /// the picture belong to the fixture and cannot leak a real one — which a
    /// screenshot taken of a running window always can, and which no amount of
    /// care at capture time fixes.
    #[test]
    fn screenshots() {
        let Some(dir) = std::env::var_os("STLX_SCREENSHOTS") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).expect("somewhere to put them");

        // Anonymised as well, belt and braces: the fixture is already
        // scrubbed, and this is what the report looks like when someone
        // pastes it into a bug report, which is the honest thing to show.
        let shots: [(&str, crate::uistate::UiState); 3] = [
            ("window", crate::uistate::UiState::default()),
            (
                "light",
                crate::uistate::UiState { light: true, ..Default::default() },
            ),
            (
                "anonymous",
                crate::uistate::UiState { anonymous: true, ..Default::default() },
            ),
        ];

        {
            // The lazy read, after the click that pays for it.
            let mut app = inspector_editing(
                crate::uistate::UiState {
                    filter: "Prefix".to_string(),
                    ..Default::default()
                },
                None,
            );
            // A prefix built by a different Proton, which is the case the
            // warning exists for and the order it has to read in.
            if let Some(p) = app.truth.prefix.as_mut() {
                p.exists = true;
                p.made_by = Some("11.0-100".to_string());
                p.wants = Some("CachyOS-11.0-100".to_string());
            }
            app.anon = app.scrubber.snapshot(&app.truth);
            app.dlls = Some(vec![
                crate::engine::prefix_details::Dll {
                    name: "d3d9".into(),
                    path: String::new(),
                    links_to: None,
                    provider: Some("DXVK".into()),
                    bytes: 6_900_000,
                    override_setting: Some("native".into()),
                },
                crate::engine::prefix_details::Dll {
                    name: "d3d12core".into(),
                    path: String::new(),
                    links_to: None,
                    provider: Some("VKD3D-Proton".into()),
                    bytes: 5_800_000,
                    override_setting: Some("native".into()),
                },
                crate::engine::prefix_details::Dll {
                    name: "d3d10core".into(),
                    path: String::new(),
                    links_to: None,
                    provider: None,
                    bytes: 135_168,
                    override_setting: None,
                },
            ]);
            let mut h = Harness::builder()
                .with_size(egui::vec2(1100.0, 420.0))
                .build_eframe(move |cc| {
                    cc.egui_ctx.set_zoom_factor(1.2);
                    std::mem::replace(&mut app, inspector(Default::default()))
                });
            h.run_steps(4);
            let path = dir.join("dlls.png");
            h.render().expect("a GPU").save(&path).expect("to write");
            println!("wrote {}", path.display());
        }

        {
            // The buttons, made of rows from this very fixture.
            let mut app = inspector_editing(
                crate::uistate::UiState {
                    buttons: vec![
                        crate::uistate::Button {
                            section: "logs".into(),
                            label: "proton".into(),
                        },
                        crate::uistate::Button {
                            section: "env".into(),
                            label: "PROTON_CRASH_REPORT_DIR".into(),
                        },
                        crate::uistate::Button {
                            section: "Overlay".into(),
                            label: "mangohud".into(),
                        },
                    ],
                    ..Default::default()
                },
                Some(mid_experiment()),
            );
            let mut h = Harness::builder()
                .with_size(egui::vec2(1100.0, 620.0))
                .build_eframe(move |cc| {
                    cc.egui_ctx.set_zoom_factor(1.2);
                    std::mem::replace(&mut app, inspector(Default::default()))
                });
            h.run_steps(6);
            let path = dir.join("buttons.png");
            h.render().expect("a GPU").save(&path).expect("to write");
            println!("wrote {}", path.display());
        }

        {
            // The editing surface, which the other two cannot show: with no
            // config file stlx is a pure inspector and the section reads
            // "nothing set", which is true and uninformative.
            let mut app = inspector_editing(
                crate::uistate::UiState {
                    filter: "LOG".to_string(),
                    ..Default::default()
                },
                Some(mid_experiment()),
            );
            let mut h = Harness::builder()
                .with_size(egui::vec2(1100.0, 620.0))
                .build_eframe(move |cc| {
                    cc.egui_ctx.set_zoom_factor(1.2);
                    std::mem::replace(&mut app, inspector(Default::default()))
                });
            h.run_steps(4);
            let path = dir.join("settings.png");
            h.render().expect("a GPU").save(&path).expect("to write");
            println!("wrote {}", path.display());
        }

        for (name, state) in shots {
            let mut h = harness(state);
            let image = h.render().expect("a GPU to render with");
            let path = dir.join(format!("{name}.png"));
            image.save(&path).expect("to write the image");
            println!("wrote {}", path.display());
        }
    }

    /// The README's animation: one filter narrowing the whole report.
    ///
    /// Frames only — the generator writes numbered PNGs and `tools/demo.sh`
    /// hands them to ffmpeg. Splitting it there keeps the encoder's dozen
    /// flags out of a Rust test, and means the timing can be retuned without
    /// re-rendering anything.
    ///
    /// Scripted by setting the filter directly rather than by simulating
    /// keystrokes: what is being demonstrated is what the filter DOES, and
    /// driving the text field would make the recording depend on focus,
    /// key repeat and cursor position — three things that can break the video
    /// without anything being wrong with the window.
    #[test]
    fn demo_frames() {
        let Some(dir) = std::env::var_os("STLX_DEMO") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).expect("somewhere to put them");

        // Typed one character at a time, then held, then cleared — the shape
        // of actually using it.
        let typed = "PROTON_";
        let mut script: Vec<String> = vec![String::new(); 6];
        for i in 1..=typed.len() {
            script.push(typed[..i].to_string());
        }
        script.extend(std::iter::repeat_n(typed.to_string(), 6));
        script.extend(std::iter::repeat_n(String::new(), 5));

        let mut h = harness(crate::uistate::UiState::default());
        for (frame, filter) in script.iter().enumerate() {
            h.state_mut().filter.clone_from(filter);
            h.run_steps(2);
            let image = h.render().expect("a GPU to render with");
            image
                .save(dir.join(format!("{frame:03}.png")))
                .expect("to write the frame");
        }
        println!("wrote {} frames to {}", script.len(), dir.display());
    }

    #[test]
    fn space_pages_the_report_but_not_over_a_focused_row() {
        // Space activates whatever has the keyboard — that is how a row opens
        // its menu — so paging can only have the key when nothing does.
        let mut h = harness(crate::uistate::UiState::default());
        let before = h.state().report_offset;

        h.key_press(egui::Key::Space);
        h.run_steps(3);
        let paged = h.state().report_offset;
        assert!(paged > before, "space should page down when nothing is focused");

        h.event_modifiers(
            egui::Event::Key {
                key: egui::Key::Space,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::SHIFT,
            },
            egui::Modifiers::SHIFT,
        );
        h.run_steps(3);
        assert!(
            h.state().report_offset < paged,
            "shift and space should page back up"
        );

        // With a row focused it belongs to the row.
        use egui_kittest::kittest::Queryable;
        h.get_by_label_contains("CachyOS-11.0-100").focus();
        h.run_steps(2);
        let held = h.state().report_offset;
        h.key_press(egui::Key::Space);
        h.run_steps(3);
        assert_eq!(
            h.state().report_offset,
            held,
            "a focused row keeps space for its own menu"
        );
    }

    #[test]
    fn applying_to_a_tree_reports_both_halves() {
        // A change that partly worked is not a success and not a failure, and
        // saying only one half would be a lie in either direction.
        let me = crate::engine::running::Process {
            pid: std::process::id(),
            name: "stlx".to_string(),
            nice: 0,
            threads: 1,
            cpus: "0".to_string(),
        };

        // Nothing asked for is not an error to report, it is a question.
        let (ok, message) = apply_to_tree(std::slice::from_ref(&me), "", "");
        assert!(!ok && message.contains("nothing to apply"));

        // A value that is not a number never reaches the kernel.
        let (ok, message) = apply_to_tree(std::slice::from_ref(&me), "soon", "");
        assert!(!ok, "{message}");
        assert!(message.contains("not a nice value"), "{message}");

        // And a refusal is carried through rather than swallowed: lowering
        // nice needs a capability this has no business holding.
        let (ok, message) = apply_to_tree(std::slice::from_ref(&me), "-5", "");
        if !ok {
            assert!(message.contains("CAP_SYS_NICE"), "{message}");
        }
    }

    #[test]
    fn the_heading_follows_the_scroll() {
        // The report is long and its sections are tall, so by the time a
        // value is interesting the thing that says what KIND of value it is
        // has scrolled away.
        let h = harness(crate::uistate::UiState::default());

        // Against the geometry the window actually recorded, since the bug
        // this replaces was a coordinate-space mistake: an offset compared
        // against screen positions, which matched nothing anywhere.
        let spans = h.state().board.spans.borrow().clone();
        assert!(spans.len() > 3, "the report should have sections: {spans:?}");

        for (title, rect) in &spans {
            let inside = h.state().board.section_at(rect.min.y + 1.0);
            assert_eq!(
                inside.as_deref(),
                Some(title.as_str()),
                "a point just inside {title} should be in {title}"
            );
        }

        // And the top of the report is the first section, which is what the
        // heading says before anybody scrolls.
        let first = &spans[0];
        assert_eq!(
            h.state().board.section_at(first.1.min.y + 1.0).as_deref(),
            Some(first.0.as_str())
        );
    }

    #[test]
    fn a_warning_is_drawn_under_the_row_it_is_about() {
        // Facts collected their warnings and drew them all together at the
        // foot of the section, which is how "this one wins and the global file
        // below is not read" ended up with no "this one" to point at — and why
        // somebody had to say out loud that the orange note belonged up beside
        // the wine version.
        let row = Row::text("mangohud", "/home/you/.config/MangoHud/MangoHud.conf")
            .worrying(Some("MangoHud stops at the first configuration it finds."));
        let board = Board::new(Default::default(), None, Vec::new());
        let mut h = Harness::builder()
            .with_size(egui::vec2(700.0, 300.0))
            .build_ui(move |ui| {
                rows_section(ui, "Overlay", "", std::slice::from_ref(&row), true, true, &board);
            });
        h.run_steps(3);

        let placed: Vec<(String, egui::Rect)> = h
            .root()
            .children_recursive()
            .filter_map(|n| {
                let node = n.accesskit_node();
                node.label().or_else(|| node.value()).map(|l| (l.to_string(), n.rect()))
            })
            .collect();
        let find = |needle: &str| {
            placed
                .iter()
                .find(|(l, _)| l.contains(needle))
                .unwrap_or_else(|| panic!("{needle} should be on screen:\n{placed:?}"))
                .1
        };
        let value = find("MangoHud.conf");
        let warning = find("stops at the first");

        assert!(
            warning.min.y >= value.min.y,
            "the warning should be under its row, not above it"
        );
        // In the value column, so it lines up with what it is about rather
        // than starting at the label margin.
        assert!(
            warning.min.x >= value.min.x - 1.0,
            "the warning should line up with the value it explains: \
             warning at x {}, value at x {}",
            warning.min.x,
            value.min.x
        );
    }

    #[test]
    fn a_fact_that_is_a_path_can_be_opened_and_still_copies_the_scrubbed_form() {
        // The capability half of giving `Fact` a path. Which MangoHud config
        // wins is only half an answer without "so what is in it" — and the
        // menu has to reach the real file while the report still reads
        // `<home>/…`.
        let row = Row::path("mangohud", "<home>/.config/MangoHud/MangoHud.conf", "/tmp");
        let offered: Vec<String> = COMMANDS.iter().filter_map(|c| (c.label)(&row)).collect();
        assert!(
            offered.iter().any(|l| l.contains("folder")),
            "a path should offer its folder: {offered:?}"
        );

        let copy = COMMANDS.iter().find(|c| c.key == egui::Key::C).unwrap();
        let open = COMMANDS.iter().find(|c| c.key == egui::Key::F).unwrap();
        assert!(matches!((copy.act)(&row), Some(Act::Copy(s)) if s.starts_with("<home>")));
        assert!(matches!((open.act)(&row), Some(Act::Open(s)) if s == "/tmp"));
    }

    #[test]
    fn a_shut_section_still_offers_its_rows_as_buttons() {
        // A row recorded while drawing stops existing the moment its section
        // is shut — so a button made of one stopped working exactly when you
        // had tidied the report down to the few things you care about. Chain,
        // Storage and Logs each worked around this on their own.
        let rows = vec![Row::text("card1", "AMD Radeon"), Row::text("card2", "iGPU")];
        let board = Board::new(Default::default(), None, Vec::new());
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let out = std::rc::Rc::clone(&seen);
        let mut h = Harness::builder()
            .with_size(egui::vec2(700.0, 300.0))
            .build_ui(move |ui| {
                // `open: false` — shut, which is the whole point.
                rows_section(ui, "GPU", "", &rows, true, false, &board);
                *out.borrow_mut() =
                    board.take_seen().into_iter().map(|r| r.label).collect();
            });
        h.run_steps(3);

        assert_eq!(
            *seen.borrow(),
            ["card1", "card2"],
            "a shut section should still record what it holds"
        );
    }

    #[test]
    fn escape_cancels_even_after_touching_the_report() {
        // It used to do NOTHING whenever anything had the keyboard — which
        // after clicking any row is always — so Escape worked until you
        // touched the report and then silently stopped, and the next thing
        // anybody does is close the window, which continues. Reported as
        // "Escape continuing the run".
        //
        // Doing nothing is the worst of the three options. egui surrenders
        // focus on Escape itself, so in practice one press is enough — the
        // branch that backs out by hand is the safety net for anything that
        // holds focus through it, which a text field does.
        use egui_kittest::kittest::Queryable;
        let mut h = harness(crate::uistate::UiState::default());
        h.get_by_label_contains("CachyOS-11.0-100").focus();
        h.run_steps(2);
        assert!(h.ctx.memory(|m| m.focused().is_some()), "a focused row");

        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        assert_eq!(
            h.state().decision.get(),
            Outcome::Cancel,
            "Escape after touching the report must still cancel"
        );
    }

    #[test]
    fn there_are_three_answers_and_they_stay_three() {
        // **Run and go, run and stay, run without any of this.** An earlier
        // version collapsed the first two whenever the launch had a tool
        // queued to close with the game, on the grounds that they then did the
        // same thing — which they did, and which is why somebody reported
        // "continue is the same as continue and watch". Hiding a choice is not
        // the same as explaining it.
        let mut config = crate::config::Config::new();
        config.defaults.with_game = vec!["/usr/bin/oversteer".into()];
        let editing = Editing {
            path: std::path::PathBuf::from("/home/user/.config/stlx/config.toml"),
            config,
            tools: Vec::new(),
            steam_choice: None,
            resolve: None,
        };

        let h = harness_editing(crate::uistate::UiState::default(), Some(editing));
        let labels: Vec<String> = drawn(&h).into_iter().map(|(l, _)| l).collect();
        for expected in [
            iconic_wide(icon::PLAY, "Run"),
            iconic_wide(icon::EYE, "Run and watch"),
            iconic_wide(icon::STEAM_LOGO, "Run original"),
            iconic_wide(icon::X, "Cancel"),
        ] {
            assert!(
                labels.contains(&expected),
                "missing `{expected}` with a tool queued:\n{}",
                labels.join("\n")
            );
        }
    }

    #[test]
    fn every_section_that_drew_is_in_the_record_once_and_in_order() {
        // The sticky-heading bug, generalised. It was three sections that
        // build their own `CollapsingHeader` to carry a live count and so
        // never reached the one place that recorded spans — including
        // Environment, the longest section in the report and therefore the one
        // you are most often inside when the heading goes blank.
        //
        // Now there is one place: the loop in `body`, which cannot miss a
        // section because it IS the list of sections. This checks the shape
        // that follows from that, so a future section drawn some other way
        // fails here rather than in somebody's window.
        let h = harness(crate::uistate::UiState::default());
        let spans = h.state().board.spans.borrow().clone();
        let drew: Vec<&str> = spans.iter().map(|(t, _)| t.as_str()).collect();

        let order: Vec<&str> = SECTIONS.iter().map(|(t, _)| *t).collect();
        let mut at = 0;
        for title in &drew {
            let Some(found) = order[at..].iter().position(|t| t == title) else {
                panic!("{title} is drawn out of order, or is not in SECTIONS:\n{drew:?}");
            };
            at += found + 1;
        }

        // Twice would mean the pinned pass got into the record, which puts a
        // section in the jump menu pointing at a panel it is not in.
        for title in &drew {
            assert_eq!(
                drew.iter().filter(|t| *t == title).count(),
                1,
                "{title} recorded twice:\n{drew:?}"
            );
        }

        // The one that regressed, by name.
        assert!(drew.contains(&"Environment"), "Environment should record a span:\n{drew:?}");
    }

    #[test]
    fn a_tool_offers_what_it_does_to_the_launch() {
        // The wording is the safety feature. A button that quietly cancelled
        // a launch to open something else is the surprise that gets a
        // launch-path tool deleted, and the cardinal rule permits stopping
        // only when it was asked for — so it has to be asked for in words.
        let dir = std::env::temp_dir().join(format!("stlx-toolbtn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        use std::os::unix::fs::PermissionsExt;
        // Two tools, because only one of them makes sense to have open while
        // a game runs: installing components into a prefix a game is using is
        // the corruption people come to a tool like this to avoid.
        for name in ["winetricks", "oversteer"] {
            std::fs::write(dir.join(name), "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(dir.join(name), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }

        let mut probe = crate::engine::input::LaunchInput::from_process(Vec::new(), true);
        probe.env.insert("PATH".to_string(), dir.display().to_string());

        let mut app = Inspector::new(
            recorded(),
            Mode::Inspect,
            None,
            true,
            probe,
            &crate::uistate::UiState {
                collapsed: [("Tools".to_string(), true)].into_iter().collect(),
                ..Default::default()
            },
        );
        let mut h = Harness::builder()
            .with_size(egui::vec2(1100.0, 900.0))
            .build_eframe(move |_cc| {
                std::mem::replace(&mut app, inspector(Default::default()))
            });
        h.run_steps(4);

        // Three answers, because using it produced three: something you want
        // running while you play, something you want only for this session,
        // and something you are opening instead of playing.
        // Including the button that ends the window: a launch that owes
        // something a closing has to be watched, and the way to ask for that
        // cannot be a flag nobody has read about.
        let labels: Vec<String> = drawn(&h).into_iter().map(|(l, _)| l).collect();
        for expected in [
            "open winetricks".to_string(),
            "open oversteer".to_string(),
            // A toggle now, showing its state rather than its next action.
            "with the game".to_string(),
            "instead of the game".to_string(),
            iconic_wide(icon::EYE, "Run and watch"),
        ] {
            assert!(
                labels.contains(&expected),
                "missing `{expected}`:\n{}",
                labels.join("\n")
            );
        }

        // And exactly one of them offers it: winetricks does not belong open
        // while a game is running, and a button that makes no sense is worse
        // than one that is missing.
        assert_eq!(
            labels.iter().filter(|l| *l == "with the game").count(),
            1,
            "only the tool it makes sense for:\n{}",
            labels.join("\n")
        );
    }

    #[test]
    fn a_focused_row_copies_on_its_key() {
        use egui_kittest::kittest::Queryable;

        let mut h = harness(crate::uistate::UiState::default());
        // Focus a value the way Tab does, then press the key its menu
        // advertises.
        let row = h.get_by_label_contains("CachyOS-11.0-100");
        row.focus();
        h.run_steps(2);
        h.key_press(egui::Key::C);
        h.run_steps(2);

        assert_eq!(
            h.state().notice.as_ref().map(|(_, m)| m.as_str()),
            Some("copied"),
            "C on a focused row should copy it"
        );
    }

    #[test]
    fn the_keys_work_while_the_menu_they_are_advertised_in_is_open() {
        use egui_kittest::kittest::Queryable;

        // The order somebody actually uses: Tab to a row, space to see what
        // it offers, then the key it just showed you.
        let mut h = harness(crate::uistate::UiState::default());
        h.get_by_label_contains("CachyOS-11.0-100").focus();
        h.run_steps(2);
        h.key_press(egui::Key::Space);
        h.run_steps(2);
        h.key_press(egui::Key::C);
        h.run_steps(2);

        assert_eq!(
            h.state().notice.as_ref().map(|(_, m)| m.as_str()),
            Some("copied"),
            "C with the menu open should copy"
        );
        // And the menu goes away, because every menu anyone has used does.
        // Without this the key looks like it did nothing: the answer is on the
        // clipboard, and the thing you are looking at has not moved. Checked
        // by looking for the menu's own entries rather than for popup state,
        // since "can I still see it" is the actual complaint.
        let entries: Vec<String> = drawn(&h).into_iter().map(|(l, _)| l).collect();
        assert!(
            !entries.iter().any(|l| l.starts_with("copy value")),
            "the menu should close when a key runs one of its entries:\n{}",
            entries.join("\n")
        );
    }

    #[test]
    fn an_anonymous_view_does_not_leak_a_path_through_a_menu() {
        use egui_kittest::kittest::Queryable;

        // The row read `<home>/…` while the menu beside it offered to open
        // `/home/you/…`, and the notice afterwards named the real path too.
        // Anonymising that stops at the edge of the report is anonymising
        // that does not work.
        let state = crate::uistate::UiState { anonymous: true, ..Default::default() };
        let mut h = harness(state);
        h.get_by_label_contains("steam-1145360.log").focus();
        h.run_steps(2);
        h.key_press(egui::Key::Space);
        h.run_steps(2);

        let entries: Vec<String> = drawn(&h).into_iter().map(|(l, _)| l).collect();
        let joined = entries.join("\n");
        assert!(
            joined.contains("open") && joined.contains("<home>"),
            "the menu should offer the scrubbed path:\n{joined}"
        );
        assert!(
            !joined.contains("/home/user/"),
            "a real path reached the menu:\n{joined}"
        );
    }

    #[test]
    fn the_dlls_are_read_on_a_click_and_not_before() {
        use egui_kittest::kittest::Queryable;

        // A prefix with one recognisable DLL in it, so the click has something
        // truthful to find.
        let pfx = std::env::temp_dir().join(format!("stlx-lazy-{}", std::process::id()));
        let sys = pfx.join("drive_c/windows/system32");
        let _ = std::fs::remove_dir_all(&pfx);
        std::fs::create_dir_all(&sys).unwrap();
        std::fs::write(sys.join("d3d11.dll"), b"....DXVK_HUD....").unwrap();

        let mut snap = recorded();
        snap.prefix = Some(crate::snapshot::Prefix {
            compat_data_path: pfx.display().to_string(),
            pfx_path: pfx.display().to_string(),
            exists: true,
            made_by: None,
            wants: None,
        });

        let mut app = Inspector::new(
            snap,
            Mode::Inspect,
            None,
            true,
            crate::engine::input::LaunchInput::from_process(Vec::new(), true),
            &crate::uistate::UiState::default(),
        );
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1100.0, 900.0))
            .build_eframe(move |_cc| {
                std::mem::replace(&mut app, inspector(Default::default()))
            });
        harness.run_steps(4);

        // Asserted on the app rather than on the drawn labels: the
        // accessibility tree carries interactive nodes, and the answer here is
        // plain text. Learned the hard way — the first version of this test
        // could not see the result it was checking for.
        assert!(harness.state().dlls.is_none(), "nothing read before the click");

        harness.get_by_label("read the graphics DLLs").click();
        harness.run_steps(4);

        let found = harness.state().dlls.as_ref().expect("the click reads them");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "d3d11");
        assert_eq!(found[0].provider.as_deref(), Some("DXVK"));
    }

    #[test]
    fn a_tool_is_told_this_launch_and_a_documented_row_links_its_docs() {
        let app = inspector(crate::uistate::UiState::default());
        let ctx = app.tool_context();
        let get = |n: &str| ctx.iter().find(|(k, _)| *k == n).and_then(|(_, v)| v.clone());
        assert_eq!(get("appid").as_deref(), Some("1145360"));
        assert!(get("game_exe").is_some_and(|e| e.ends_with("Hades.exe")), "{ctx:?}");
        assert!(get("game_dir").is_some_and(|d| d.ends_with("x64")), "{ctx:?}");
        assert!(get("proton").is_some(), "{ctx:?}");

        let row = Row::path("config file", "/g/dxvk.conf", "/g/dxvk.conf")
            .documented(Some(crate::engine::dxvk::CONF_DOCS));
        assert_eq!(super::super::rows::docs_of(&row).as_deref(), Some(crate::engine::dxvk::CONF_DOCS));
    }

    #[test]
    fn gamemode_offered_then_taken_keeps_the_window() {
        use egui_kittest::kittest::Queryable;
        // Reported: choosing "run this launch through gamemoderun" launched
        // the game at once, and every launch after skipped the window.
        let state = crate::uistate::UiState::default();
        let dir = std::env::temp_dir().join(format!("stlx-gamemode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut editing = mid_experiment();
        editing.path = dir.join("config.toml");
        let mut snap = recorded();
        let mut fact = crate::snapshot::Fact::plain("gamemode", "installed, not in this launch");
        fact.wrapper = Some("gamemoderun".to_string());
        snap.power = vec![fact];
        let mut h = Harness::builder().with_size(egui::vec2(1100.0, 2400.0)).build_eframe(move |_| {
            Inspector::new(
                snap,
                Mode::Inspect,
                Some(editing),
                true,
                crate::engine::input::LaunchInput::from_process(Vec::new(), true),
                &state,
            )
        });
        h.run_steps(4);
        h.get_by_label("installed, not in this launch").click();
        h.run_steps(3);
        let exact = "run this launch through gamemoderun   K";
        assert_eq!(h.get_all_by_label(exact).count(), 1, "one menu, one entry");
        h.get_by_label(exact).click();
        h.run_steps(6);
        let config = &h.state().editing.as_ref().unwrap().config;
        assert_eq!(config.games["1145360"].wrappers, ["gamemoderun"]);
        assert!(!h.state().closing, "the window stays");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_launch_time_power_facts_sit_in_the_power_and_performance_section() {
        use egui_kittest::kittest::Queryable;
        let state = crate::uistate::UiState::default();
        let mut snap = recorded();
        snap.power = vec![crate::snapshot::Fact::plain("nvme0n1 (game)", "none  (solid state)")];
        let mut h = Harness::builder().with_size(egui::vec2(1100.0, 2400.0)).build_eframe(move |_| {
            Inspector::new(
                snap,
                Mode::Inspect,
                None,
                true,
                crate::engine::input::LaunchInput::from_process(Vec::new(), true),
                &state,
            )
        });
        h.run_steps(4);
        // The title is also a chip in the jump row at the top; the header is
        // the lower of the two.
        let section = h
            .get_all_by_label(super::super::POWER_AND_PERFORMANCE)
            .map(|n| n.rect())
            .max_by(|a, b| a.top().total_cmp(&b.top()))
            .unwrap();
        let began = h.get_by_label("when the launch began").rect();
        let row = h.get_by_label("nvme0n1 (game)").rect();
        assert!(section.top() < began.top() && began.top() < row.top(), "inside, under the live line");
        assert!(h.query_by_label("Power").is_none(), "no separate Power section any more");
    }

    #[test]
    fn the_cpu_help_opens_and_its_first_try_is_one_press() {
        use egui_kittest::kittest::Queryable;
        // Whatever machine runs this: two or more L3 groups give a first try
        // with a button, one group gives the reason not to pin. Either way
        // the help opens from the CPU line, in the Performance section.
        let dir = std::env::temp_dir().join(format!("stlx-cpuhelp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut editing = mid_experiment();
        editing.path = dir.join("config.toml");
        let mut h = harness_editing(crate::uistate::UiState::default(), Some(editing));

        // The launch-time power facts live in the same section now, under
        // the live line, when the recording has any.
        if !h.state().truth.power.is_empty() {
            h.get_by_label("when the launch began");
        }
        assert!(h.query_by_label("Power").is_none(), "no separate Power section any more");

        h.get_by_label(&iconic(icon::QUESTION, "how to choose")).click();
        h.run_steps(8);
        let topo = crate::engine::cpu_topology::read_topology(std::path::Path::new("/"));
        match topo.suggestion() {
            Ok((pick, _)) => {
                h.get_by_label_contains("A first try on this machine");
                h.get_by_label("use it").click();
                h.run_steps(3);
                let config = &h.state().editing.as_ref().unwrap().config;
                assert_eq!(
                    config.games["1145360"].cpus.as_deref(),
                    Some(crate::engine::cpu_topology::format_list(&pick.cpus).as_str())
                );
            }
            Err(_) => {
                h.get_by_label_contains("On this machine");
            }
        }
        if let Some(out) = std::env::var_os("STLX_SCREENSHOTS") {
            let path = std::path::PathBuf::from(out).join("performance.png");
            h.render().expect("a GPU").save(&path).expect("to write");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_labels_the_game_section_with_its_name() {
        use egui_kittest::kittest::Queryable;
        // `[games.1145360]` says nothing to somebody reading the file; the
        // first save from the window puts the game's name under it.
        let dir = std::env::temp_dir().join(format!("stlx-named-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut editing = mid_experiment();
        editing.path = dir.join("config.toml");
        let mut h = harness_editing(crate::uistate::UiState::default(), Some(editing));
        h.get_by_label("Proton log").click();
        h.run_steps(3);
        let text = std::fs::read_to_string(dir.join("config.toml")).unwrap();
        assert!(text.contains("[games.1145360]\nname = \"Hades\"\n"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_proton_log_switch_shows_what_this_game_gets_and_flips_it() {
        use egui_kittest::kittest::Queryable;
        // The experiment has every game's PROTON_LOG set aside, so the box
        // starts empty; a tick turns the log on for this game, the scope
        // picked by default, and the next takes it off again without leaving
        // a PROTON_LOG=0 behind. The "on for every game" case is the edit
        // test's, where it is one line rather than a window.
        let dir = std::env::temp_dir().join(format!("stlx-quick-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut editing = mid_experiment();
        editing.path = dir.join("config.toml");
        let mut h = harness_editing(crate::uistate::UiState::default(), Some(editing));

        h.get_by_label("Proton log").click();
        h.run_steps(3);
        let config = &h.state().editing.as_ref().unwrap().config;
        assert_eq!(config.games["1145360"].env["PROTON_LOG"], "1");

        h.get_by_label("Proton log").click();
        h.run_steps(3);
        let config = &h.state().editing.as_ref().unwrap().config;
        assert!(!config.games["1145360"].env.contains_key("PROTON_LOG"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_controller_row_takes_a_click_and_hides_the_controller() {
        use egui_kittest::kittest::Queryable;
        // The report from the field: clicks on a device, left or right, did
        // nothing. The section drew its rows as plain labels, which take no
        // click, and dropped whatever a row asked for besides. Both clicks go
        // through the same menu, so the left one stands for both.
        let dir = std::env::temp_dir().join(format!("stlx-hide-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut editing = mid_experiment();
        editing.path = dir.join("config.toml");

        let mut snap = recorded();
        snap.input_devices = vec![crate::engine::input_devices::InputDevice {
            name: "Thrustmaster TWCS Throttle".to_string(),
            kind: "joystick".to_string(),
            driver: Some("hid-generic".to_string()),
            usb_id: Some("0x044f/0xb687".to_string()),
        }];
        // Filtering opens a section, which is the short way past it being
        // shut by default.
        let state = crate::uistate::UiState { filter: "TWCS".to_string(), ..Default::default() };
        let mut app = Inspector::new(
            snap,
            Mode::Inspect,
            Some(editing),
            true,
            crate::engine::input::LaunchInput::from_process(Vec::new(), true),
            &state,
        );
        let mut h = Harness::builder()
            .with_size(egui::vec2(1100.0, 900.0))
            .build_eframe(move |_cc| std::mem::replace(&mut app, inspector(Default::default())));
        h.run_steps(4);

        h.get_by_label("Thrustmaster TWCS Throttle  [hid-generic]").click();
        h.run_steps(3);
        h.get_by_label("hide it from this game   H").click();
        h.run_steps(3);

        let config = &h.state().editing.as_ref().unwrap().config;
        assert_eq!(config.games["1145360"].hide_devices, ["0x044f/0xb687"]);

        // And the row says so, with the press that undoes it.
        h.get_by_label("Thrustmaster TWCS Throttle  [hid-generic]  — hidden from this game").click();
        h.run_steps(3);
        h.get_by_label("let this game see it again   H").click();
        h.run_steps(3);
        let config = &h.state().editing.as_ref().unwrap().config;
        assert!(config.games.get("1145360").is_none_or(|g| g.hide_devices.is_empty()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_edit_asks_what_the_launch_is_now() {
        use egui_kittest::kittest::Queryable;
        // The wrinkle a reader found: variables set aside were still listed in
        // the VR section, because every section reads a snapshot resolved
        // before the window opened — the press saved, and the page did not
        // move. What the recompute returns is the engine's business, so the
        // answer here is a marked one and only the asking is asserted.
        let dir = std::env::temp_dir().join(format!("stlx-edit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut editing = mid_experiment();
        editing.path = dir.join("config.toml");
        editing.resolve = Some(Box::new(|_cfg| {
            let mut snap = recorded();
            snap.env.push(crate::snapshot::EnvVar {
                origin: "config-game".to_string(),
                key: "STLX_RESOLVED_AGAIN".to_string(),
                value: "yes".to_string(),
                redacted: false,
            });
            snap
        }));

        let mut h = harness_editing(crate::uistate::UiState::default(), Some(editing));
        assert!(
            !h.state().truth.env.iter().any(|v| v.key == "STLX_RESOLVED_AGAIN"),
            "nothing has been edited yet",
        );

        h.get_by_label("Reset this game").click();
        h.run_steps(4);

        assert!(
            h.state().truth.env.iter().any(|v| v.key == "STLX_RESOLVED_AGAIN"),
            "an edit should leave the report describing the launch it just made",
        );
        // And the anonymised twin, which is the copy the sections actually
        // read. A view rebuilt from a stale truth is the exact bug the split
        // exists to prevent.
        assert!(
            h.state().anon.env.iter().any(|v| v.key == "STLX_RESOLVED_AGAIN"),
            "the view must be rebuilt with the truth",
        );

        // And the burst: the settings editor saves on every character typed,
        // and thirty milliseconds a character is a window that stutters under
        // your hands. An edit arriving while the last one is still warm waits
        // — the one thing it must never do is get dropped, because then the
        // report goes stale exactly when somebody stops typing and looks at it.
        h.state_mut().resolve_owed = true;
        h.run_steps(2);
        assert!(h.state().resolve_owed, "one was worked out a moment ago; this one waits");
        std::thread::sleep(std::time::Duration::from_millis(140));
        h.run_steps(2);
        assert!(!h.state().resolve_owed, "and it lands once the typing stops");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_button_survives_its_section_being_shut() {
        // The reason the sections build their rows before their headers. A
        // collapsed section never runs its body, so a row built inside one
        // does not exist — and a button would have stopped working at exactly
        // the moment it earned its place: when you had tidied the report away.
        let state = crate::uistate::UiState {
            buttons: vec![crate::uistate::Button {
                section: "logs".into(),
                label: "proton".into(),
            }],
            collapsed: [
                ("Logs".to_string(), false),
                ("Chain".to_string(), false),
                ("Storage".to_string(), false),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        let labels: Vec<String> = drawn(&harness(state)).into_iter().map(|(l, _)| l).collect();

        assert!(
            labels.iter().any(|l| l.starts_with("proton:")),
            "the button vanished with its section:\n{}",
            labels.join("\n")
        );
    }

    #[test]
    fn the_offer_to_make_a_button_names_what_it_would_do() {
        // "Keep as a button" alone left the reader to guess which of a row's
        // actions would be bound — and on a row affording none, it offered a
        // button that would never appear.
        let path = Row::path("proton", "/etc/hostname", "/etc/hostname");
        let mut path = path;
        path.section = "logs".to_string();
        let offer = COMMANDS
            .iter()
            .find(|c| c.key == egui::Key::B)
            .and_then(|c| (c.label)(&path))
            .expect("a row with an action can be a button");
        assert!(offer.contains("open"), "it should say what it binds: {offer}");

        // Text has nothing but copy, which is never a button.
        let mut text = Row::text("version", "1.2.3");
        text.section = "chain-version".to_string();
        assert!(
            COMMANDS
                .iter()
                .find(|c| c.key == egui::Key::B)
                .and_then(|c| (c.label)(&text))
                .is_none(),
            "a button that would do nothing should not be offered"
        );
    }

    #[test]
    fn a_setting_we_own_offers_its_other_value_as_a_button() {
        // The case the whole toggle exists for: one press to try the other
        // RUST_LOG, one to go back. The launch has to CONTAIN the variable for
        // there to be a row — config alone is not enough, which is why the
        // snapshot carries it here exactly as `apply` would have left it.
        let mut snap = recorded();
        snap.env.push(crate::snapshot::EnvVar {
            key: "RUST_LOG".to_string(),
            value: "warn".to_string(),
            origin: "config-game".to_string(),
            redacted: false,
        });

        let state = crate::uistate::UiState {
            buttons: vec![crate::uistate::Button {
                section: "env".into(),
                label: "RUST_LOG".into(),
            }],
            ..Default::default()
        };
        let mut app = Inspector::new(
            snap,
            Mode::Inspect,
            Some(mid_experiment()),
            true,
            crate::engine::input::LaunchInput::from_process(Vec::new(), true),
            &state,
        );
        let mut h = Harness::builder()
            .with_size(egui::vec2(1100.0, 900.0))
            .build_eframe(move |_cc| {
                std::mem::replace(&mut app, inspector(Default::default()))
            });
        h.run_steps(4);

        let labels: Vec<String> = drawn(&h).into_iter().map(|(l, _)| l).collect();
        assert!(
            labels
                .iter()
                .any(|l| l.starts_with("RUST_LOG:") && l.contains("xrizer=all,trace")),
            "the button should offer the value set aside, by name:\n{}",
            labels.join("\n")
        );
    }

    #[test]
    fn a_pinned_row_becomes_a_button_and_an_absent_one_does_not() {
        // `Overlay/mangohud` is pinned too and must NOT appear: this recording
        // has no MangoHud, and a button for something not in the launch would
        // be a promise the window cannot keep.
        let state = crate::uistate::UiState {
            buttons: vec![
                crate::uistate::Button { section: "logs".into(), label: "proton".into() },
                crate::uistate::Button {
                    section: "env".into(),
                    label: "PROTON_CRASH_REPORT_DIR".into(),
                },
                crate::uistate::Button { section: "Overlay".into(), label: "mangohud".into() },
            ],
            ..Default::default()
        };
        // With somewhere to write settings: a variable row offers nothing
        // when there is no config to keep it in, which is correct and would
        // make this test pass for the wrong reason.
        let h = harness_editing(state, Some(mid_experiment()));
        let labels: Vec<String> = drawn(&h).into_iter().map(|(l, _)| l).collect();
        let joined = labels.join("\n");

        assert!(
            labels.iter().any(|l| l.starts_with("proton:")),
            "no button for the proton log:\n{joined}"
        );
        // A variable somebody else set: the row offers to keep it, so the
        // button does. This is the shape a settings toggle takes.
        assert!(
            labels
                .iter()
                .any(|l| l.starts_with("PROTON_CRASH_REPORT_DIR") && l.contains("keep")),
            "no button for the variable:\n{joined}"
        );
        assert!(
            !labels.iter().any(|l| l.starts_with("mangohud")),
            "a button appeared for something not in this launch:\n{joined}"
        );
    }

    #[test]
    fn a_pinned_section_is_drawn_once_and_not_twice() {
        // The other half of the two-pass rule, from the outside this time:
        // the unit test proves `drawing` answers correctly, this proves the
        // window as a whole agrees with it.
        let state = crate::uistate::UiState {
            pinned: Some("Chain".to_string()),
            ..Default::default()
        };
        let headings = drawn(&harness(state)).into_iter().filter(|(l, _)| l == "Chain").count();
        assert_eq!(headings, 1, "pinned sections must not render in both passes");
    }
}

/// The tables and the board, asked directly.
mod pieces {
    use super::*;

    #[test]
    fn the_clock_stops_when_the_game_does() {
        // It did not, and a window whose heading said "has ended" sat beside a
        // number still climbing. WiVRn closing a game on a disconnect is how
        // somebody came to be watching that line.
        let started = std::time::Instant::now();
        let ended = started + std::time::Duration::from_secs(90);

        let ran = ran_for(started, Some(ended));
        assert_eq!(ran.as_secs(), 90);
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert_eq!(ran_for(started, Some(ended)), ran, "a finished run has one length");

        // Still going: the number is the point, so it moves.
        assert!(ran_for(started, None) < std::time::Duration::from_secs(90));
    }

    #[test]
    fn the_output_pane_grows_with_what_arrives_then_stops_at_the_edge() {
        // Measured against a roomy window: 400px left below the header, rows
        // 20px apart, a 520px window.
        let (pitch, room, window) = (20.0, 400.0, 520.0);
        let rows = |n: usize| log_height(n, room, pitch, window) / pitch;

        // One line — the command — and room for exactly that, not twenty.
        assert_eq!(rows(1), 1.5);
        // A row per line while there is room.
        assert_eq!(rows(2), 2.5);
        assert_eq!(rows(12), 12.5);
        // Then it stops at the edge and scrolls, which is what takes the
        // command off the top.
        let full = log_height(10_000, room, pitch, window);
        assert!(full <= room, "the pane ran past the window: {full} in {room}");
        assert!(room - full < pitch, "and stopped more than a row short: {full} in {room}");
        assert_eq!(log_height(500, room, pitch, window), full, "full is full");
        // Nothing arrived yet still leaves a line's room, not a zero-height pane.
        assert_eq!(rows(0), 1.5);
    }

    #[test]
    fn the_output_pane_never_sits_on_a_whole_number_of_rows() {
        // The boundary that made the last line blink in and out. Whatever the
        // room, the height is whole rows plus a half.
        for room in (0..900).map(|r| r as f32 * 0.7) {
            for n in [1, 5, 40, 400] {
                let r = log_height(n, room, 19.0, 520.0) / 19.0;
                assert!((r.fract() - 0.5).abs() < 1e-4, "{r} rows for {n} lines in {room}px");
            }
        }
    }

    #[test]
    fn a_crowded_window_still_gets_a_log_rather_than_a_sliver() {
        // The process and DLL lists above have taken the window: almost no
        // room left. The old fixed share is the floor, and the body scrolls.
        let (pitch, window) = (20.0, 520.0);
        let h = log_height(1_000, 15.0, pitch, window);
        assert!(h / pitch >= 8.0, "a log squeezed to {} rows", h / pitch);
        // But a short log stays short, crowded or not.
        assert_eq!(log_height(3, 15.0, pitch, window) / pitch, 3.5);
    }

    #[test]
    fn every_section_draws_in_exactly_one_pass() {
        // The whole safety property. Drawing in both would duplicate every
        // widget id in it — the "First use of widget ID" failure this window
        // has already hit three times — and drawing in neither would make a
        // section vanish the moment something else was pinned.
        let state = Board::new(Default::default(), Some("Chain".to_string()), Vec::new());

        // Over the table rather than four names picked by hand, so a section
        // added later is covered by having been added.
        for (title, _) in SECTIONS {
            let mut drawn = 0;
            for pass in [false, true] {
                state.pinning.set(pass);
                drawn += u32::from(state.drawing(title));
            }
            assert_eq!(drawn, 1, "{title} drew {drawn} times, not once");
        }
    }

    #[test]
    fn the_pinned_section_is_the_one_the_pinned_pass_draws() {
        let state = Board::new(Default::default(), Some("Storage".to_string()), Vec::new());

        state.pinning.set(true);
        assert!(state.drawing("Storage"), "the pinned pass draws the pinned one");
        assert!(!state.drawing("Chain"));

        state.pinning.set(false);
        assert!(!state.drawing("Storage"), "and the scroll below skips it");
        assert!(state.drawing("Chain"));
    }

    #[test]
    fn pinning_nothing_leaves_every_section_in_the_body() {
        // The ordinary case, and the one a first run gets.
        let state = Board::new(Default::default(), None, Vec::new());
        state.pinning.set(false);
        for (title, _) in SECTIONS {
            assert!(state.drawing(title), "{title} should draw in the body");
        }
        state.pinning.set(true);
        assert!(!state.drawing("Chain"), "nothing is pinned, so the panel is empty");
    }

    #[test]
    fn a_heading_that_carries_a_count_is_never_pinned() {
        // `Settings (0)` reaches egui, not `section_open`, so nothing can pin
        // it — and it must therefore fall out as body-only rather than
        // disappearing when something else is pinned.
        let state = Board::new(Default::default(), Some("Settings (0)".to_string()), Vec::new());
        state.pinning.set(false);
        assert!(state.drawing("Settings"), "still drawn where it always was");
    }

    fn row_text() -> Row {
        Row::text("label", "some text")
    }

    fn row_path(p: &str) -> Row {
        Row::path("label", p, p)
    }

    fn row_var(settable: Settable) -> Row {
        Row::var("PROTON_LOG", "1", "1", settable)
    }

    #[test]
    fn a_command_that_offers_itself_can_always_carry_itself_out() {
        // `label` returning Some IS the applicability test, so the two can
        // never disagree — but only if every command honours that. A command
        // that showed a button and then did nothing would be a dead entry in
        // a menu, which is worse than an absent one.
        let rows = [
            row_text(),
            row_path("/tmp"),
            row_path("/etc/hostname"),
            row_path("/nonexistent/thing"),
            row_var(Settable::No),
            row_var(Settable::Theirs),
            row_var(Settable::Ours(edit::Scope::Game, None)),
        ];
        for row in &rows {
            for cmd in COMMANDS {
                if (cmd.label)(row).is_some() {
                    assert!(
                        (cmd.act)(row).is_some(),
                        "{:?} offers itself on {:?} and then does nothing",
                        cmd.key,
                        row.display
                    );
                }
            }
        }
    }

    #[test]
    fn every_command_is_described_somewhere_for_the_help_menu() {
        // The help list is built from the same table, so a command added
        // without a description would appear there as a dash.
        for cmd in COMMANDS {
            let generic = generic_label(cmd);
            let on_plain = (cmd.label)(&row_text());
            assert!(
                generic != "—" || on_plain.is_some(),
                "{:?} has no name in the help list",
                cmd.key
            );
        }
    }

    #[test]
    fn no_two_commands_share_a_key() {
        // They are all live at once on a focused row, so a duplicate would
        // fire both and the later would win silently.
        let mut keys: Vec<String> = COMMANDS.iter().map(|c| format!("{:?}", c.key)).collect();
        let before = keys.len();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), before, "two commands bound to one key");
    }

    #[test]
    fn plain_text_offers_only_the_two_copies() {
        // Nothing to open, nothing to configure. The menu on an ordinary row
        // should not grow entries that cannot work.
        let row = row_text();
        let offered: Vec<String> =
            COMMANDS.iter().filter_map(|c| (c.label)(&row)).collect();
        assert_eq!(offered, ["copy value", "copy line"]);
    }

    #[test]
    fn a_path_that_is_not_there_offers_nothing_to_open() {
        // The old code checked a rendered string; this checks the value it was
        // given. Either way, offering to open something absent is worse than
        // offering nothing — and in anonymous mode the rendered string is
        // `<root1>/…`, which is never there.
        let row = row_path("/nonexistent/thing");
        let offered: Vec<String> =
            COMMANDS.iter().filter_map(|c| (c.label)(&row)).collect();
        assert_eq!(offered, ["copy value", "copy line"]);
    }

    #[test]
    fn copying_takes_the_display_and_opening_takes_the_truth() {
        // The anonymising split, pinned: a scrubbed report must stay scrubbed
        // on the clipboard, while `open` still has to reach a real directory.
        let row = Row::path("pfx", "<root1>/steam", "/tmp");
        let copy = COMMANDS.iter().find(|c| c.key == egui::Key::C).unwrap();
        let open = COMMANDS.iter().find(|c| c.key == egui::Key::F).unwrap();

        assert!(matches!((copy.act)(&row), Some(Act::Copy(s)) if s == "<root1>/steam"));
        assert!(matches!((open.act)(&row), Some(Act::Open(s)) if s == "/tmp"));
    }

    fn scratch(label: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("stlx-create-{}-{label}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_place_offers_to_be_made_and_a_file_does_not() {
        // The whole reason `Place` is its own variant. Offering "open this
        // file" for something that is not there gives you a dialog about a
        // missing file; offering "create it" for something that IS there is
        // how a configuration gets destroyed.
        let dir = scratch("offers");
        std::fs::create_dir_all(&dir).unwrap();
        let missing = dir.join("Game.conf");
        let real = dir.join("MangoHud.conf");
        std::fs::write(&real, "fps_limit=60\n").unwrap();

        let place = Row::place("per-game (none yet)", missing.display().to_string(), &missing, None);
        let offered: Vec<String> = COMMANDS.iter().filter_map(|c| (c.label)(&place)).collect();
        assert!(
            offered.iter().any(|l| l.starts_with("create it")),
            "a place should offer to be made: {offered:?}"
        );
        assert!(
            !offered.iter().any(|l| l.contains("open this file")),
            "and not to be opened, since there is nothing there: {offered:?}"
        );
        // The folder it names does exist, and going there is the other half.
        assert!(offered.iter().any(|l| l.contains("folder")), "{offered:?}");

        let there = Row::path("global", real.display().to_string(), &real);
        let offered: Vec<String> = COMMANDS.iter().filter_map(|c| (c.label)(&there)).collect();
        assert!(
            !offered.iter().any(|l| l.starts_with("create it")),
            "a file that exists must never be offered creation: {offered:?}"
        );
    }

    #[test]
    fn creating_copies_the_example_and_never_overwrites() {
        // The example is MangoHud's own four hundred annotated lines, which
        // beats anything written here — and the second press must not throw
        // away whatever was typed after the first.
        let dir = scratch("copies");
        std::fs::create_dir_all(&dir).unwrap();
        let example = dir.join("MangoHud.conf.example");
        std::fs::write(&example, "# every option\n# fps_limit=0\n").unwrap();
        // Deliberately two levels down, so the directory has to be made.
        let target = dir.join("config/MangoHud/Game.conf");

        let (ok, message) = create(&target, Some(&example));
        assert!(ok, "{message}");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "# every option\n# fps_limit=0\n");

        // Only the filesystem half is exercised here: `create_and_open` also
        // hands the path to xdg-open, and a test suite that opens a text
        // editor on somebody's desktop every run is a test suite nobody runs.

        // Now somebody edits it, and presses again.
        std::fs::write(&target, "fps_limit=144\n").unwrap();
        let (ok, message) = create(&target, Some(&example));
        assert!(ok, "an existing file is not a failure: {message}");
        assert!(message.contains("already exists"), "{message}");
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            "fps_limit=144\n",
            "what somebody wrote must survive a second press"
        );
    }

    #[test]
    fn with_no_example_the_file_still_says_what_it_is() {
        // An editor opening on an empty buffer says nothing at all.
        let dir = scratch("nostarter");
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("dxvk.conf");

        let (ok, message) = create(&target, None);
        assert!(ok, "{message}");
        let text = std::fs::read_to_string(&target).unwrap();
        assert!(text.contains("dxvk.conf"), "it names itself:\n{text}");
        assert!(
            text.lines().all(|l| l.is_empty() || l.starts_with('#')),
            "and changes nothing until something is uncommented:\n{text}"
        );
    }

    #[test]
    fn a_command_that_leaves_the_window_says_where_it_goes() {
        // "open documentation" is a fine label until you want to know WHICH
        // page — and the URL cannot go in the label without wrecking a pinned
        // button reading `openvr: open documentation https://…`. So it is a
        // hover, taken from the action itself rather than from a column, which
        // is what keeps the hint and the destination from disagreeing.
        let plain = Board::new(Default::default(), None, Vec::new());

        assert_eq!(
            reaches(&Act::Open("https://github.com/ValveSoftware/Proton".into()), &plain).as_deref(),
            Some("https://github.com/ValveSoftware/Proton")
        );
        assert_eq!(
            reaches(&Act::Run("wine cmd".into()), &plain).as_deref(),
            Some("wine cmd")
        );
        // Copy has already told you what it will copy: it is on screen.
        assert_eq!(reaches(&Act::Copy("anything".into()), &plain), None);
        assert_eq!(reaches(&Act::ReadDlls, &plain), None);
    }

    #[test]
    fn a_hover_that_names_a_path_is_scrubbed_like_everything_else() {
        // The recurring bug, in its newest possible home: this hint is built
        // from the TRUTH, because that is what the command has to act on, and
        // shown as-is it would put the real path on screen beside a row that
        // reads `<home>/…`.
        let board = Board::new(Default::default(), None, Vec::new());
        let snap = crate::anon::Scrubber::from_snapshot(&rendered::recorded());
        *board.scrub.borrow_mut() = Some(snap);

        let hint = reaches(&Act::Open("/home/user/.config/MangoHud".into()), &board)
            .expect("a path hint");
        assert!(!hint.contains("/home/user"), "the hover leaked a real path: {hint}");
    }

    #[test]
    fn an_empty_filter_matches_everything() {
        assert!(matches("", &["anything"]));
        assert!(matches("", &[]));
    }

    #[test]
    fn matching_is_case_insensitive_and_partial() {
        assert!(matches("dxv", &["DXVK_HUD"]));
        assert!(matches("PROTON", &["/path/to/proton"]));
    }

    #[test]
    fn nonsense_matches_nothing() {
        // The regression: a filter matching nothing left every section
        // heading on screen, which read as "the filter is broken".
        assert!(!matches("d.vjxasdlfk1", &["/usr/share/vulkan/icd.d/radeon_icd.json"]));
        assert!(!matches("zzz", &["container", "SteamLinuxRuntime_4"]));
    }
}
