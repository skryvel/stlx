//! The running window: what the game is doing, while it does it.

use super::*;

/// What starting a program does to the launch it was started from.
///
/// Three, because there are three real answers and they came from using it:
/// something you want RUNNING while you play (a VR server), something you
/// want only FOR this session (a wheel tool), and something you are opening
/// instead of playing at all (a mod manager, a prefix repair).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// Start it and carry on into the game.
    Alongside,
    /// Start it, play, and close it when the game exits. Needs `--watch`,
    /// because something has to outlive the game to do the closing.
    WithGame,
    /// Start it and end the launch.
    Instead,
}

/// How the watching ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Watched {
    /// The game ended by itself, or the window was closed and left to it.
    Ran,
    /// Asked to stop the game.
    Stop,
}

/// A small window beside a running game.
///
/// **Deliberately not the report.** The report describes a launch that is
/// about to happen; this is a launch that is happening, and the two answer
/// different questions. Putting the whole inspector here would invite editing
/// settings that cannot apply until next time, which is the confusion the
/// pipeline order was reordered to avoid (spec §3).
///
/// So it says what is running, for how long, and offers to stop it — and gets
/// out of the way. Everything else worth knowing about a running game reads
/// from `/proc`, which the CLI can do without holding a window open.
/// What is needed to run something inside the game's container.
#[derive(Clone)]
pub struct Inside {
    /// `steam-runtime-launch-client`, from the runtime this launch used.
    pub client: String,
    /// The bus name the service registers, which is the appid.
    pub appid: u64,
    /// The Proton that runs a Windows executable, from this launch's chain.
    pub proton: Option<String>,
}

pub fn watch(
    child: &mut std::process::Child,
    started: std::time::Instant,
    inside: Option<Inside>,
    key: String,
    name: &str,
    output: &std::sync::Arc<crate::engine::output::Tail>,
    light: bool,
) -> Watched {
    let pid = child.id();
    let title = if name.is_empty() {
        "stlx — running".to_string()
    } else {
        format!("{name} — stlx")
    };
    let name = name.to_string();
    let output = std::sync::Arc::clone(output);
    let outcome = std::rc::Rc::new(std::cell::Cell::new(Watched::Ran));
    let out = std::rc::Rc::clone(&outcome);
    // Shared because the closure outlives this call and the child does not
    // belong to it: the loop asks whether it has ended, the caller collects
    // the status afterwards.
    let ended: std::rc::Rc<std::cell::Cell<Option<i32>>> =
        std::rc::Rc::new(std::cell::Cell::new(None));
    let seen = std::rc::Rc::clone(&ended);
    let watched_pid = pid;

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            // Room for the process list without a second scrollbar fighting
            // the first: it opened at a size that made a 114-entry list look
            // like a finished one.
            .with_inner_size([760.0, 520.0])
            .with_min_inner_size([420.0, 240.0])
            .with_title(title.clone()),
        ..Default::default()
    };

    let mut target = String::new();
    let mut said: Option<(bool, String)> = None;
    // Read on a press, then kept: walking every process and its maps is
    // cheap once and pointless sixty times a second. Refreshed by pressing
    // again, which is also how you ask "has it loaded that yet".
    let mut processes: Option<Vec<crate::engine::running::Process>> = None;
    let mut loaded: Option<Vec<String>> = None;
    // The same files the report read before the launch, read again now. That
    // pair IS the answer to "did gamemode do anything" — one reading alone
    // never is, because whatever it changed it also changes back.
    let mut power: Vec<(String, String)> = Vec::new();
    let mut nice = String::new();
    let mut cpus = String::new();
    let mut applied: Option<(bool, String)> = None;

    let _ = eframe::run_ui_native(&title, options, move |ui, _frame| {
        // Half a second is a clock's worth of impatience, and it is also how
        // often the game is asked whether it is still there.
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        // The same choice the report is being read with. Two windows from one
        // program disagreeing about whether it is daytime is the sort of
        // detail that reads as two programs.
        ui.ctx().set_theme(if light {
            egui::ThemePreference::Light
        } else {
            egui::ThemePreference::Dark
        });
        presentable(ui);

        // Asked here rather than waited on: a window that only notices the
        // game ended when somebody closes it is a window that says something
        // untrue for as long as it is open, which is what happened.
        if seen.get().is_none() && exited(watched_pid) {
            seen.set(Some(0));
        }

        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                let done = seen.get().is_some();
                // Named, because "the game" is true of every game. Somebody
                // watching two launches has two of these windows, and the
                // taskbar entry is the only thing telling them apart — which
                // is also why the name is in the title bar.
                ui.heading(match (done, name.is_empty()) {
                    (false, false) => format!("{name} is running."),
                    (true, false) => format!("{name} has ended."),
                    (false, true) => "The game is running.".to_string(),
                    (true, true) => "The game has ended.".to_string(),
                });
                ui.add_space(6.0);
                grid(ui, "watching", 2, |ui| {
                    label_cell(ui, "pid");
                    ui.monospace(pid.to_string());
                    ui.end_row();
                    label_cell(ui, if done { "ran for" } else { "running for" });
                    ui.monospace(ago_secs(started.elapsed().as_secs()));
                    ui.end_row();
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    if done {
                        // Straight back to the report, which is where the next
                        // change gets made — the whole point of staying open
                        // is the loop between playing and adjusting.
                        if ui.button("  Look at the report  ").clicked() {
                            let me = std::env::current_exe()
                                .map(|p| p.display().to_string())
                                .unwrap_or_else(|_| "stlx".to_string());
                            let _ = start_outside(&me, &["last", &key, "--gui"], &[]);
                        }
                        if ui.button("  Close  ").clicked() {
                            ui.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    } else {
                        if ui.button("  Stop the game  ").clicked() {
                            out.set(Watched::Stop);
                            ui.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        ui.weak("closing this window leaves the game running");
                    }
                });

                // The one thing that can only be done from HERE. A container
                // exists while the game does, and a program run inside it
                // shares the game's namespaces and its wineserver — which is
                // the difference between an injector that sees the game and
                // one that sees nothing at all.
                //
                // **Above the lists, not below them.** Everything below grows
                // to fill the window, so anything placed after it is pushed
                // past the bottom edge with no scrollbar to reach it — which
                // is where this box went the moment the process list opened.
                if let Some(inside) = &inside
                    && !done
                {
                    ui.add_space(10.0);
                    ui.separator();
                    ui.weak("run inside the game's container");
                    ui.horizontal(|ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        ui.add(
                            egui::TextEdit::singleline(&mut target)
                                .hint_text("a Windows .exe, or a Linux command")
                                .desired_width(240.0),
                        );
                        if ui.button("run").clicked() && !target.trim().is_empty() {
                            said = Some(launch_inside(inside, target.trim()));
                        }
                    });
                    if let Some((ok, message)) = &said {
                        let colour = if *ok {
                            ui.visuals().weak_text_color()
                        } else {
                            ui.visuals().error_fg_color
                        };
                        ui.colored_label(colour, message);
                    }
                }

                // What the game is actually doing, which is only answerable
                // while it does it. The report cannot hold this: a launch
                // that has not happened has no processes and no loaded
                // libraries.
                if !done {
                    ui.add_space(10.0);
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        if ui
                            .button(if processes.is_some() { "read again" } else { "what is running" })
                            .on_hover_text("its processes, their nice and CPUs, and the DLLs they have loaded")
                            .clicked()
                        {
                            let root = crate::engine::running::real_root();
                            let found = crate::engine::running::tree(&root, pid);
                            // The DLLs of every process in the tree, merged:
                            // wine spreads a game over several, and which one
                            // mapped d3d11 is not the question anybody asks.
                            let mut all: Vec<String> = found
                                .iter()
                                .flat_map(|p| crate::engine::running::dlls(&root, p.pid))
                                .collect();
                            all.sort();
                            all.dedup();
                            processes = Some(found);
                            loaded = Some(all);
                            power = crate::engine::power::live(&root);
                        }
                        if let Some(found) = &processes {
                            ui.weak(format!(
                                "{} processes, {} DLLs",
                                found.len(),
                                loaded.as_ref().map(Vec::len).unwrap_or(0)
                            ));
                        }
                    });

                    // Only once the list is on screen. These are the first
                    // things here that change a RUNNING process, so they are
                    // offered beside the thing they would change rather than
                    // as a control acting on something unseen — the same rule
                    // as showing what a prefix holds before offering to
                    // delete it.
                    if let Some(found) = &processes
                        && !found.is_empty()
                    {
                        ui.horizontal(|ui| {
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                            ui.weak("all of them:");
                            ui.label("nice");
                            ui.add(
                                egui::TextEdit::singleline(&mut nice)
                                    .hint_text(found[0].nice.to_string())
                                    .desired_width(60.0),
                            );
                            ui.label("cpus");
                            ui.add(
                                egui::TextEdit::singleline(&mut cpus)
                                    .hint_text(&found[0].cpus)
                                    .desired_width(180.0),
                            );
                            if ui
                                .button("apply")
                                .on_hover_text(
                                    "to every thread of every process listed, and nothing \
                                     else on the machine",
                                )
                                .clicked()
                            {
                                applied = Some(apply_to_tree(found, nice.trim(), cpus.trim()));
                            }
                        });
                        if let Some((ok, message)) = &applied {
                            let colour = if *ok {
                                ui.visuals().weak_text_color()
                            } else {
                                ui.visuals().error_fg_color
                            };
                            ui.colored_label(colour, message);
                        }
                    }

                    if !power.is_empty() {
                        ui.add_space(6.0);
                        ui.weak("while it runs");
                        grid(ui, "live-power", 2, |ui| {
                            for (what, value) in &power {
                                label_cell(ui, what);
                                ui.monospace(value);
                                ui.end_row();
                            }
                        });
                    }
                    if let Some(found) = &processes {
                        ui.add_space(6.0);
                        // A share each, so three lists in a short window are
                        // three short lists rather than one and two slivers.
                        let share = ui.ctx().viewport_rect().height() * 0.3;
                        process_table(ui, found, share);
                    }
                    if let Some(all) = &loaded
                        && !all.is_empty()
                    {
                        ui.add_space(10.0);
                        ui.weak(format!("{} DLLs loaded between them", all.len()));
                        // Capped once there is output below, for the reason
                        // the pinned section is capped: a list that fills the
                        // window leaves nothing to read beside it, and what
                        // the game is SAYING is the thing that keeps changing.
                        dll_table(ui, all, ui.ctx().viewport_rect().height() * 0.3);
                    }
                }

                // What the game is saying, which is the one thing here that
                // arrives on its own rather than when somebody presses for it.
                let lines = output.lines();
                if !lines.is_empty() {
                    let (out, err) = output.seen();
                    ui.add_space(10.0);
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        ui.weak(format!("output — {out} lines, {err} on stderr"));
                        if lines.len() < out + err {
                            // Said out loud: the last two hundred lines
                            // looking like the whole story is how somebody
                            // concludes a game printed nothing before it died.
                            ui.weak(format!("(showing the last {})", lines.len()));
                        }
                        if ui
                            .button("copy")
                            .on_hover_text("what is on screen, both streams, in order")
                            .clicked()
                        {
                            let text: String = lines
                                .iter()
                                .map(|l| format!("{}\n", l.text))
                                .collect();
                            ui.ctx().copy_text(text);
                        }
                    });
                    log_table(ui, &lines);
                }
            });
    });

    outcome.get()
}

/// The game's processes: one row each, in columns with names at the top.
///
/// **A table, not the report's `grid`.** Every row here holds the same four
/// short facts, which is the one shape a `Grid` reads worst: it has no header,
/// so `nice` and `cpus` had to be spelled out in every single cell, and a
/// column of `nice 0 / nice 0 / nice 0` is a column that says nothing four
/// times. A header says it once and the rows become numbers you can compare
/// down the column, which is the entire reason to look at this list.
///
/// **It does not scroll.** The tree is a handful of processes and it is the
/// context for the DLL list underneath — which pid loaded what. Context that
/// scrolls away with the thing it explains is not context.
#[cfg(feature = "gui")]
pub(crate) fn process_table(ui: &mut egui::Ui, found: &[crate::engine::running::Process], max_height: f32) {
    use egui_extras::{Column, TableBuilder};

    // Measured, never a constant: the font size is the user's setting, and a
    // row height guessed at 18px clips its own text the moment they enlarge it.
    let row = ui.text_style_height(&egui::TextStyle::Monospace);
    TableBuilder::new(ui)
        .id_salt("processes")
        .striped(true)
        // It scrolls after all, and the reason is the window rather than the
        // list: sixteen wine processes in a small window left nothing for the
        // DLLs or the log below them. Capped rather than fixed, so a tall
        // window still shows the whole tree without a scrollbar it does not
        // need.
        .max_scroll_height(max_height)
        .column(Column::auto().at_least(56.0))
        .column(Column::remainder().at_least(120.0).clip(true))
        .column(Column::auto().at_least(44.0))
        .column(Column::auto().at_least(90.0))
        .header(row + 4.0, |mut header| {
            for title in ["pid", "process", "nice", "cpus"] {
                header.col(|ui| {
                    ui.label(egui::RichText::new(title).weak());
                });
            }
        })
        .body(|body| {
            body.rows(row, found.len(), |mut r| {
                let p = &found[r.index()];
                r.col(|ui| {
                    ui.monospace(p.pid.to_string());
                });
                r.col(|ui| {
                    ui.monospace(&p.name).on_hover_text(&p.name);
                });
                r.col(|ui| {
                    ui.monospace(p.nice.to_string());
                });
                r.col(|ui| {
                    ui.monospace(&p.cpus);
                });
            });
        });
}

/// Every library the tree has mapped, one per line.
///
/// **Virtualised, which is the point of a table here rather than striping.**
/// `body.rows` builds only the rows on screen, so this stays the same cost at
/// a hundred DLLs and at a thousand — and a game past its loading screen has
/// hundreds. The stripes are what make a wall of near-identical paths
/// readable across, which a plain column of monospace lines was not.
///
/// It takes whatever height is left, because a list cut off at a round number
/// looks like a list that ended.
#[cfg(feature = "gui")]
pub(crate) fn dll_table(ui: &mut egui::Ui, all: &[String], max_height: f32) {
    use egui_extras::{Column, TableBuilder};

    let row = ui.text_style_height(&egui::TextStyle::Monospace);
    TableBuilder::new(ui)
        .id_salt("dlls")
        .striped(true)
        .auto_shrink([false, false])
        .max_scroll_height(max_height)
        .column(Column::remainder())
        .body(|body| {
            body.rows(row, all.len(), |mut r| {
                let path = &all[r.index()];
                r.col(|ui| {
                    ui.monospace(path);
                });
            });
        });
}

/// What the game has said, newest at the bottom.
///
/// **Stuck to the bottom**, because a log you have to chase downwards is a log
/// nobody reads — and scrolling up stops it following, which is what somebody
/// reading an error a minute old actually wants.
///
/// stderr in the warning colour rather than a column of its own: which stream
/// a line came from is a property of the line, and a second column would spend
/// width on a distinction that a colour makes at a glance.
#[cfg(feature = "gui")]
fn log_table(ui: &mut egui::Ui, lines: &[crate::engine::output::Line]) {
    use egui_extras::{Column, TableBuilder};

    let row = ui.text_style_height(&egui::TextStyle::Monospace);
    let warn = ui.visuals().warn_fg_color;
    TableBuilder::new(ui)
        .id_salt("output")
        .striped(true)
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .column(Column::remainder())
        .body(|body| {
            body.rows(row, lines.len(), |mut r| {
                let line = &lines[r.index()];
                r.col(|ui| {
                    let text = egui::RichText::new(&line.text).monospace();
                    ui.label(if line.err { text.color(warn) } else { text });
                });
            });
        });
}

/// The two lists in the running window, which the report harness cannot reach.
///
/// `watch` owns an eframe run of its own around a live child process, so
/// nothing above the two table functions is testable from here. They take a
/// bare `&mut Ui` precisely so this much is.
#[cfg(all(test, feature = "gui"))]
mod running_window {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::NodeT;

    /// Every piece of text on screen.
    ///
    /// `label()` alone is not enough here, and the difference is worth writing
    /// down: egui gives an interactive widget an accesskit *label* but plain
    /// text a *value*, and these two tables are made entirely of plain text —
    /// so the first version of this collected nothing and read exactly like
    /// "the table drew nothing at all".
    ///
    /// The `TextRun` skip matters too. Every piece of text is in the tree
    /// twice, once as the widget and once as the run of glyphs inside it, so
    /// counting without this says everything appears two times.
    fn labels(h: &Harness<'_>) -> Vec<String> {
        h.root()
            .children_recursive()
            .filter(|n| n.accesskit_node().role() != egui::accesskit::Role::TextRun)
            .filter_map(|n| {
                let node = n.accesskit_node();
                node.label().or_else(|| node.value()).map(|l| l.to_string())
            })
            .collect()
    }

    fn process(pid: u32, name: &str, nice: i64) -> crate::engine::running::Process {
        crate::engine::running::Process {
            pid,
            name: name.to_string(),
            nice,
            threads: 1,
            cpus: "0-15".to_string(),
        }
    }

    #[test]
    fn the_column_names_are_said_once_and_the_values_stand_alone() {
        // The grid it replaced had no header, so every cell carried its own
        // caption: `nice 0` beside `nice 0` beside `nice 0`. The regression to
        // guard is a value re-acquiring its label.
        let found = vec![process(4242, "Hades.exe", 0), process(4243, "wineserver", 5)];
        let mut h = Harness::builder()
            .with_size(egui::vec2(600.0, 300.0))
            .build_ui(move |ui| process_table(ui, &found, f32::INFINITY));
        h.run_steps(2);

        let seen = labels(&h);
        for column in ["pid", "process", "nice", "cpus"] {
            assert_eq!(
                seen.iter().filter(|l| l.as_str() == column).count(),
                1,
                "`{column}` should be named once, in the header:\n{}",
                seen.join("\n")
            );
        }
        assert!(seen.iter().any(|l| l == "4242"), "the pids are there:\n{}", seen.join("\n"));
        assert!(
            !seen.iter().any(|l| l.starts_with("nice ")),
            "no cell should repeat its own column name:\n{}",
            seen.join("\n")
        );
    }

    #[test]
    fn a_long_dll_list_only_builds_the_rows_that_are_on_screen() {
        // Why this is a table and not a striped column: a game past its
        // loading screen maps hundreds of libraries, and the old code laid out
        // every one of them every frame. `body.rows` builds the visible ones.
        let all: Vec<String> =
            (0..4000).map(|i| format!("C:\\windows\\system32\\lib{i:04}.dll")).collect();
        let mut h = Harness::builder()
            .with_size(egui::vec2(600.0, 300.0))
            .build_ui(move |ui| dll_table(ui, &all, f32::INFINITY));
        h.run_steps(2);

        let seen = labels(&h);
        let rows = seen.iter().filter(|l| l.ends_with(".dll")).count();
        assert!(rows > 0, "the top of the list should be drawn");
        assert!(
            rows < 200,
            "a 300px window built {rows} of 4000 rows — the list is not virtualised"
        );
        assert!(
            seen.iter().any(|l| l.ends_with("lib0000.dll")),
            "and it starts at the start:\n{}",
            seen.iter().take(5).cloned().collect::<Vec<_>>().join("\n")
        );
    }
}

/// Apply nice and CPUs to every process in the tree, and say what happened.
///
/// **Only the tree.** Nothing here can name a pid that was not read out of
/// the game's own descendants a moment ago, which is what keeps a control
/// that changes running processes from being a control that changes any
/// running process.
pub(crate) fn apply_to_tree(
    processes: &[crate::engine::running::Process],
    nice: &str,
    cpus: &str,
) -> (bool, String) {
    use crate::engine::running as run;

    let root = run::real_root();
    let mut done: Vec<String> = Vec::new();
    let mut refused: Vec<String> = Vec::new();

    if !nice.is_empty() {
        match nice.parse::<i32>() {
            Ok(value) => {
                let mut threads = 0;
                for p in processes {
                    let changed = run::set_nice(&root, p.pid, value);
                    threads += changed.threads;
                    if let Some(why) = changed.refused
                        && !refused.contains(&why)
                    {
                        refused.push(why);
                    }
                }
                done.push(format!("nice {value} on {threads} threads"));
            }
            Err(_) => refused.push(format!("`{nice}` is not a nice value")),
        }
    }

    if !cpus.is_empty() {
        let mut threads = 0;
        for p in processes {
            let changed = run::set_cpus(&root, p.pid, cpus);
            threads += changed.threads;
            if let Some(why) = changed.refused
                && !refused.contains(&why)
            {
                refused.push(why);
            }
        }
        done.push(format!("cpus {cpus} on {threads} threads"));
    }

    if done.is_empty() && refused.is_empty() {
        return (false, "nothing to apply — fill in a nice or some CPUs".to_string());
    }
    // Both halves reported: a change that partly worked is not a success and
    // not a failure, and saying only one of them would be a lie either way.
    let mut message = done.join(", ");
    if !refused.is_empty() {
        if !message.is_empty() {
            message.push_str("; ");
        }
        message.push_str(&refused.join("; "));
    }
    (refused.is_empty(), message)
}

/// Has this process gone?
///
/// `kill(pid, 0)` asks the kernel whether the process is still there without
/// touching it. Used rather than `try_wait`, because the child belongs to the
/// caller — which is what collects the exit status, and must be the only
/// thing that reaps it.
pub(crate) fn exited(pid: u32) -> bool {
    // SAFETY: signal 0 delivers nothing; it only reports whether the process
    // exists and is signallable.
    unsafe { libc::kill(pid as i32, 0) != 0 }
}

/// Hand a command to the launcher service running beside the game.
///
/// A `.exe` goes through the same Proton this launch used, because inside the
/// container that is what runs Windows programs — and it is the same prefix,
/// so an injector finds the game's wineserver rather than a fresh one.
pub(crate) fn launch_inside(inside: &Inside, target: &str) -> (bool, String) {
    let mut command = std::process::Command::new(&inside.client);
    command.arg(format!("--bus-name=com.steampowered.App{}", inside.appid));
    command.arg("--");

    if target.to_ascii_lowercase().ends_with(".exe") {
        let Some(proton) = &inside.proton else {
            return (false, "no Proton in this launch to run an .exe with".to_string());
        };
        command.arg(proton).arg("run").arg(target);
    } else {
        command.arg("sh").arg("-c").arg(target);
    }
    detach(&mut command);

    match command.spawn() {
        Ok(child) => (true, format!("asked the container to run it ({})", child.id())),
        Err(e) => (false, format!("could not reach the container: {e}")),
    }
}

/// Seconds as something a person reads at a glance.
pub(crate) fn ago_secs(secs: u64) -> String {
    match secs {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m {}s", s / 60, s % 60),
        s => format!("{}h {}m", s / 3600, (s % 3600) / 60),
    }
}
