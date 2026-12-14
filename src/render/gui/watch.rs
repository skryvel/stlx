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
    /// Start it again. The loop this window exists for — play, notice
    /// something, adjust — costs a trip through Steam otherwise.
    Restart,
    /// Start the whole launch again, inspector and all.
    ///
    /// The difference from `Restart` is where you come back to: this returns
    /// to the report with Continue on it, so a setting changed there applies
    /// to the run it was changed for. `Look at the report` could only ever
    /// show a launch that had already finished.
    Configure,
    /// The game ended by itself, or the window was closed and left to it.
    Ran,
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

/// What the window that stays open while the game runs needs to know.
///
/// A struct rather than five more parameters, because these are not five
/// decisions — they are one moment. Every field is read off the snapshot
/// inside the guarded block, and the window opens long afterwards.
#[derive(Default)]
pub struct Watching {
    /// How to reach into the game's container, if it has one.
    pub inside: Option<Inside>,
    /// What this launch is filed under, for the button back to the report.
    pub key: String,
    /// Which game — "the game is running" is true of every game.
    pub name: String,
    /// For the tools started alongside that read `WINEPREFIX`.
    pub prefix: Option<String>,
    /// The same choice the report was read with, from the file both windows
    /// share. Two windows from one program disagreeing about whether it is
    /// daytime reads as two programs.
    pub light: bool,
    /// Units to stop when the launch ends — the ones stlx itself brought up.
    ///
    /// Worked out by comparing what was active before the gate with what is
    /// active after it, so a unit somebody already had running is never in
    /// here, and one started by the gate's own button is.
    pub stop_after: Vec<String>,
    /// Where this launch's logs go, so the running window can offer them.
    ///
    /// The report already worked these out, and a window open after a game
    /// crashed is exactly when somebody wants the dxvk or wine log — with the
    /// game gone, "where was that written" is the whole question.
    pub logs: Vec<crate::snapshot::LogTarget>,
}

pub fn watch(
    child: &mut std::process::Child,
    started: std::time::Instant,
    watching: &Watching,
    output: &std::sync::Arc<crate::engine::output::Tail>,
) -> (Watched, Option<i32>) {
    let Watching { inside, key, name, light, logs, stop_after, .. } = watching;
    let stop_after = stop_after.clone();
    let (inside, key, light) = (inside.clone(), key.clone(), *light);
    let pid = child.id();
    let title = if name.is_empty() {
        "stlx — running".to_string()
    } else {
        format!("{name} — stlx")
    };
    let name = name.to_string();
    let output = std::sync::Arc::clone(output);
    let logs = logs.clone();
    let outcome = std::rc::Rc::new(std::cell::Cell::new(Watched::Ran));
    let out = std::rc::Rc::clone(&outcome);
    // Shared because the closure outlives this call and the child does not
    // belong to it: the loop asks whether it has ended, the caller collects
    // the status afterwards.
    let ended: std::rc::Rc<std::cell::Cell<Option<Option<i32>>>> =
        std::rc::Rc::new(std::cell::Cell::new(None));
    let seen = std::rc::Rc::clone(&ended);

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
    // Which graphics driver the game is ACTUALLY on. Everything the report can
    // say before a launch is inference — several ICDs installed, a handful of
    // variables with a say, and the application choosing a device at the end
    // of it. A library that is mapped is none of those things.
    let mut drivers: Vec<(String, &'static str)> = Vec::new();
    let mut nice = String::new();
    let mut cpus = String::new();
    let mut applied: Option<(bool, String)> = None;
    // Grep. A game says more in a minute than anybody reads, and the line you
    // want is one you already know a word of.
    let mut find = String::new();
    // Once there has been output the pane stays, even on a frame that reads
    // none: a section appearing and vanishing under the cursor is the
    // "oscillating" somebody reported, and it moves everything below it.
    let mut ever_spoke = false;
    // The lines as of the last time anything arrived, rather than a fresh copy
    // every frame. See `Tail::version`.
    let mut lines: Vec<crate::engine::output::Line> = Vec::new();
    let mut lines_at = usize::MAX;
    // When the game ended, so the clock beside it stops there.
    let mut ended_at: Option<std::time::Instant> = None;
    // What the launch left running once it ended, read every two seconds
    // from then on. See `running::leftovers`.
    let prefix = watching.prefix.clone();
    let own = std::env::current_exe().ok();
    let mut left: Option<Vec<crate::engine::running::Leftover>> = None;
    let mut left_at: Option<std::time::Instant> = None;

    let collected = std::rc::Rc::clone(&ended);
    let opened = std::time::Instant::now();
    let _ = eframe::run_ui_native(&title, options, move |ui, _frame| {
        // Half a second is a clock's worth of impatience, and it is also how
        // often the game is asked whether it is still there.
        //
        // **And no faster, by rule.** Anything that animates for as long as the
        // game runs costs the game a steady stream of repaints from a window
        // it is not using. A background that drifted while the game ran was
        // tried here and removed for exactly that. Motion that plays once and
        // stops (egui's `animate_*`) asks for its own frames and is fine.
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));

        // **Nothing is clickable for the first moment.**
        //
        // The report closes and this opens in its place, under a pointer that
        // has just been pressed — and the click lands here too. Reported as
        // "the continue button is landing on the watch screen just as well",
        // which is a launch answering a question nobody asked it twice.
        //
        // A quarter of a second: longer than any click and shorter than
        // anyone reaching for a button deliberately. Input is swallowed rather
        // than the buttons disabled, so nothing flickers grey on the way in.
        if opened.elapsed() < std::time::Duration::from_millis(250) {
            ui.ctx().input_mut(|i| {
                i.events.retain(|e| !matches!(e, egui::Event::PointerButton { .. }));
                i.pointer = Default::default();
            });
        }
        // The same choice the report is being read with. Two windows from one
        // program disagreeing about whether it is daytime is the sort of
        // detail that reads as two programs.
        ui.ctx().set_theme(if light {
            egui::ThemePreference::Light
        } else {
            egui::ThemePreference::Dark
        });
        presentable(ui);

        // **The page, which nothing painted until now.** eframe hands this
        // `ui` over bare — "no margin or background color", in `App::ui`'s own
        // documentation — and the report and the gate each get theirs from a
        // CentralPanel this window never had. So what showed through was
        // eframe's clear colour, a near-black that ignores the theme: the one
        // detail this window was meant to share with the report, it did not.
        //
        // Painted first, on the root `ui`, so everything after draws on top.
        ui.painter().rect_filled(ui.max_rect(), 0.0, ui.visuals().panel_fill);

        // Asked here rather than waited on: a window that only notices the
        // game ended when somebody closes it is a window that says something
        // untrue for as long as it is open, which is what happened.
        // **Reaped here, with the code.** The old probe was `kill(pid, 0)`,
        // which can only say "gone" — so the window said "has ended" and could
        // not say how, and an exit code is most of what somebody wants from a
        // game that just disappeared.
        //
        // The caller is told what was collected, and falls back to its own
        // `wait` for every path that never opens a window.
        // The moment it ended, and the two things that follow from it.
        if seen.get().is_some() && ended_at.is_none() {
            ended_at = Some(std::time::Instant::now());
            // **Ask for the foreground.** This window is behind a game that
            // has just closed, and a window nobody notices is a window nobody
            // closes — which leaves Steam showing the game as still running.
            ui.send_viewport_cmd(egui::ViewportCommand::Focus);
            ui.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                egui::UserAttentionType::Informational,
            ));
        }

        if seen.get().is_none() {
            let mut status = 0;
            // SAFETY: our caller's own child, and WNOHANG never blocks.
            let done = unsafe { libc::waitpid(pid as i32, &mut status, libc::WNOHANG) };
            if done == pid as i32 {
                seen.set(Some(Some(exit_code(status))));
            } else if done < 0 {
                // Somebody else reaped it, or it was never ours. Still ended.
                seen.set(Some(None));
            }
        }

        // The body scrolls, now that nothing inside it asks to fill the
        // window. Three lists with definite heights add up to more than a
        // 520px window holds, and the answer to that is a scrollbar rather
        // than three lists squeezing each other.
        egui::ScrollArea::vertical()
            .id_salt("watch-body")
            .auto_shrink([false, false])
            .show(ui, |ui| {
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                let done = seen.get().is_some();
                // Named, because "the game" is true of every game. Somebody
                // watching two launches has two of these windows, and the
                // taskbar entry is the only thing telling them apart — which
                // is also why the name is in the title bar.
                // **It stays open.** It used to close itself a minute after the
                // game ended, because Steam counts the game as running while
                // stlx is. Taken out on request: a window that leaves on its
                // own is annoying, and closing it is one click. What really
                // keeps the library saying "Playing" after you close it is
                // something the launch left running, and that is now listed
                // below rather than guessed at.
                //
                // Read again every two seconds, so the list empties as things
                // exit, and only after the end: while the game runs, the game
                // itself would be the whole list.
                if done && left_at.is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(2)) {
                    left = Some(crate::engine::running::leftovers(
                        &crate::engine::running::real_root(),
                        &key,
                        prefix.as_deref(),
                        std::process::id(),
                        own.as_deref(),
                    ));
                    left_at = Some(std::time::Instant::now());
                }

                let who = if name.is_empty() { "The game" } else { &name };
                ui.heading(match (done, seen.get().flatten()) {
                    (false, _) => format!("{who} is running."),
                    (true, Some(0)) => format!("{who} has ended."),
                    // The number, because a game that vanished is a game
                    // somebody is about to go looking for a reason about, and
                    // "exited 1" against "was killed" is most of the answer.
                    (true, Some(code)) if code < 0 => {
                        format!("{who} was killed by signal {}.", -code)
                    }
                    (true, Some(code)) => format!("{who} exited with {code}."),
                    (true, None) => format!("{who} has ended."),
                });
                ui.add_space(6.0);
                grid(ui, "watching", 2, |ui| {
                    label_cell(ui, "pid");
                    ui.monospace(pid.to_string());
                    ui.end_row();
                    label_cell(ui, if done { "ran for" } else { "running for" });
                    ui.monospace(ago_secs(ran_for(started, ended_at).as_secs()));
                    ui.end_row();
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    if done {
                        // The loop this window exists for. Steam is the only
                        // other way back in, and it is four clicks away.
                        if ui
                            .button(iconic_wide(icon::ARROW_CLOCKWISE, "Start it again"))
                            .on_hover_text("the same command, the same settings, from the top")
                            .clicked()
                        {
                            out.set(Watched::Restart);
                            ui.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        // The loop, with the settings in it.
                        //
                        // `Look at the report` opens a REVIEW of a launch that
                        // has finished: you can edit from it, and then you are
                        // back at Steam to make the edit happen. This is the
                        // thing that was actually wanted — adjust, then go —
                        // and it works by starting the whole launch again from
                        // the top, inspector and all, so the edit applies to
                        // the run it was made for.
                        if ui
                            .button(iconic_wide(icon::SLIDERS_HORIZONTAL, "Adjust and start again"))
                            .on_hover_text(
                                "back to the report, with Continue on it — this launch \
                                 over again, so what you change applies to it",
                            )
                            .clicked()
                        {
                            out.set(Watched::Configure);
                            ui.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        // A read-only look, for when the answer is elsewhere
                        // and the game is not going to be run again now.
                        if ui.button(iconic_wide(icon::FILE_TEXT, "Look at the report")).clicked() {
                            let me = std::env::current_exe()
                                .map(|p| p.display().to_string())
                                .unwrap_or_else(|_| "stlx".to_string());
                            let _ = start_outside(&me, &["last", &key, "--gui"], &[]);
                        }
                        if ui.button(iconic_wide(icon::X, "Close")).clicked() {
                            ui.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        ui.weak("Steam counts the game as running until this window closes");
                    } else {
                        // **Stops the game and stays.**
                        //
                        // It used to end the window too, which threw away the
                        // exit code, the logs and the way to start again — at
                        // the exact moment somebody has decided the run is
                        // over and wants to look at it. The signal is all this
                        // button was ever for; the window already notices the
                        // game ending by itself and has somewhere to land.
                        if ui
                            .button(iconic_wide(icon::STOP_CIRCLE, "Stop the game"))
                            .on_hover_text(
                                "asks it to close, so it can save — this window stays, with \
                                 the log and a way to start again",
                            )
                            .clicked()
                        {
                            // SAFETY: our caller's own child, still running.
                            unsafe { libc::kill(pid as i32, libc::SIGTERM) };
                        }
                        ui.weak("closing this window leaves the game running");
                    }
                });

                // What outlived the launch, in warning colour: a helper still
                // attached to the prefix is a game Steam calls "Playing" after
                // every window is shut, which is how this was reported.
                if done && let Some(found) = &left {
                    ui.add_space(10.0);
                    if found.is_empty() {
                        ui.weak("Nothing else from this launch is still running.");
                    } else {
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            egui::RichText::new(format!(
                                "{} Still running from this launch ({})",
                                icon::WARNING,
                                found.len()
                            ))
                            .strong(),
                        );
                        ui.weak(if found.iter().any(|l| l.wine) {
                            "A process in the game's prefix keeps its wine server up, and Steam \
                             counts the game as running until that server exits."
                        } else {
                            "Steam may count the game as running until these exit."
                        });
                        grid(ui, "leftovers", 3, |ui| {
                            for l in found {
                                ui.monospace(l.process.pid.to_string());
                                ui.monospace(&l.process.name);
                                ui.weak(if l.wine {
                                    "runs in this game's prefix"
                                } else {
                                    "carries this game's Steam id"
                                });
                                ui.end_row();
                            }
                        });
                        if ui
                            .button(iconic_wide(icon::STOP_CIRCLE, "Stop them"))
                            .on_hover_text("asks each to close (SIGTERM), as Steam's Stop does")
                            .clicked()
                        {
                            // Read again at the moment of the press, so a pid
                            // reused in the two seconds since the list was
                            // drawn is not the one signalled.
                            let now = crate::engine::running::leftovers(
                                &crate::engine::running::real_root(),
                                &key,
                                prefix.as_deref(),
                                std::process::id(),
                                own.as_deref(),
                            );
                            for l in &now {
                                // SAFETY: a plain signal to a pid just read
                                // from /proc as belonging to this launch.
                                unsafe { libc::kill(l.process.pid as i32, libc::SIGTERM) };
                            }
                            left_at = None;
                        }
                    }
                }
                // Said while the game runs, not sprung at the end: a tool
                // vanishing off the desktop when a game exits is alarming if
                // nothing ever mentioned it would.
                if !stop_after.is_empty() {
                    ui.weak(format!(
                        "when this ends, stlx will stop what it started: {}",
                        stop_after.join(", ")
                    ));
                }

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
                            drivers = found
                                .iter()
                                .flat_map(|p| crate::engine::running::graphics(&root, p.pid))
                                .fold(Vec::new(), |mut acc, d| {
                                    if !acc.contains(&d) {
                                        acc.push(d);
                                    }
                                    acc
                                });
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

                    // Above the process list, because it is the answer to a
                    // question somebody actually has — "am I on RADV or
                    // AMDVLK, open or proprietary" — rather than a list to
                    // scan. Nothing is claimed when nothing matched: a driver
                    // not in the table is not a driver that is absent.
                    if !drivers.is_empty() {
                        ui.add_space(6.0);
                        ui.weak("graphics driver in use");
                        grid(ui, "drivers", 2, |ui| {
                            for (path, what) in &drivers {
                                label_cell(ui, what);
                                mono_wrapped(ui, path);
                                ui.end_row();
                            }
                        });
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

                // Where this launch's output was written, for after it has
                // gone. The report worked these out before the launch; a
                // window open over a game that just crashed is exactly when
                // "where was that written" is the whole question, and by then
                // the report is a separate program away.
                if done && !logs.is_empty() {
                    ui.add_space(10.0);
                    ui.separator();
                    ui.weak("logs from this launch");
                    grid(ui, "logtargets", 2, |ui| {
                        for log in &logs {
                            label_cell(ui, &log.what);
                            ui.horizontal(|ui| {
                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                                let there = std::path::Path::new(&log.path).is_file();
                                // Only what is there. A launch records where a
                                // log WOULD go whether or not it was switched
                                // on, and a button opening a file that was
                                // never written is a button that fails.
                                if there {
                                    if ui.button("open").clicked() {
                                        let _ = open_externally(&log.path);
                                    }
                                    if ui.button("folder").clicked()
                                        && let Some(dir) =
                                            std::path::Path::new(&log.path).parent()
                                    {
                                        let _ = open_externally(&dir.display().to_string());
                                    }
                                } else {
                                    ui.weak("(not written)");
                                }
                                ui.monospace(&log.path);
                            });
                            ui.end_row();
                        }
                    });
                }

                // What the game is saying, which is the one thing here that
                // arrives on its own rather than when somebody presses for it.
                let version = output.version();
                // Whether anything arrived THIS frame, which is the only
                // moment a tail should move.
                let arrived = version != lines_at;
                if arrived {
                    lines = output.lines();
                    lines_at = version;
                }
                ever_spoke |= !lines.is_empty();
                if ever_spoke {
                    let (out, err) = output.seen();
                    let needle = find.trim().to_lowercase();
                    let shown: Vec<&crate::engine::output::Line> = if needle.is_empty() {
                        lines.iter().collect()
                    } else {
                        lines
                            .iter()
                            .filter(|l| l.text.to_lowercase().contains(&needle))
                            .collect()
                    };

                    ui.add_space(10.0);
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        ui.weak(format!("output — {out} lines, {err} on stderr"));
                        if lines.len() < out + err {
                            // Said out loud: the last two hundred lines
                            // looking like the whole story is how somebody
                            // concludes a game printed nothing before it died.
                            ui.weak(format!("(the last {} kept)", lines.len()));
                        }
                        ui.label("find");
                        ui.add(
                            egui::TextEdit::singleline(&mut find)
                                .hint_text("a word you remember")
                                .desired_width(180.0),
                        );
                        if !needle.is_empty() {
                            ui.weak(format!("{} of {}", shown.len(), lines.len()));
                            if ui.button("clear").clicked() {
                                find.clear();
                            }
                        }
                        if ui
                            .button("copy")
                            .on_hover_text("what is on screen, both streams, in order")
                            .clicked()
                        {
                            let text: String =
                                shown.iter().map(|l| format!("{}\n", l.text)).collect();
                            ui.ctx().copy_text(text);
                        }
                    });
                    // Following only while unfiltered. A filter means you are
                    // reading rather than watching, and a list that jumps to
                    // the bottom under you is a list you cannot read.
                    //
                    // **A definite height, never "whatever is left".** Three
                    // lists in one column each asking to fill the remainder is
                    // three lists fighting over a 520px window, and the last
                    // one — this one — is the one that loses. Bounded by rows
                    // it can actually show, with the count beside it saying
                    // what is not on screen.
                    let row = ui.text_style_height(&egui::TextStyle::Monospace);
                    let pitch = row + ui.spacing().item_spacing.y;
                    // **The room is the window, not the content.** Inside the
                    // body's ScrollArea, egui sizes the content to the visible
                    // area ("try to fit the content without needing to
                    // scroll", scroll_area.rs), so what is available here is
                    // what is left down to the bottom edge. Less a spacing, so
                    // filling it can never tip the body into a scrollbar —
                    // which would narrow everything above, rewrap it, and move
                    // the room it was measured against.
                    let room = ui.available_height() - ui.spacing().item_spacing.y;
                    let height = log_height(
                        lines.len(),
                        room,
                        pitch,
                        ui.ctx().viewport_rect().height(),
                    );
                    // Follow only on the frame something arrived.
                    //
                    // **A tail that re-pins every frame never settles.**
                    // `stick_to_bottom` sets a scroll target, egui animates
                    // towards it and asks for another frame to do it in — and
                    // a virtualised table recomputes its height from the rows
                    // that offset selected, which moves the target again.
                    // Reported after a game had FINISHED, with the lines
                    // stable: thirty hertz of blinking, and a helicopter
                    // blade under a moving mouse. Nothing new means nothing
                    // to scroll to.
                    log_table(ui, &shown, arrived && needle.is_empty(), height);
                }
            });
            });
    });

    (outcome.get(), collected.get().flatten())
}

/// The exit code out of a raw wait status, in the terms a person reads.
///
/// A signalled process has no exit code; reporting the signal as a negative
/// number is what every shell does, and saying nothing would lose the one
/// fact that distinguishes "quit" from "was killed".
fn exit_code(status: i32) -> i32 {
    if libc::WIFEXITED(status) {
        libc::WEXITSTATUS(status)
    } else if libc::WIFSIGNALED(status) {
        -libc::WTERMSIG(status)
    } else {
        -1
    }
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
fn log_table(
    ui: &mut egui::Ui,
    lines: &[&crate::engine::output::Line],
    follow: bool,
    height: f32,
) {
    use egui_extras::{Column, TableBuilder};

    let row = ui.text_style_height(&egui::TextStyle::Monospace);
    let warn = ui.visuals().warn_fg_color;
    TableBuilder::new(ui)
        .id_salt("output")
        .striped(true)
        .auto_shrink([false, false])
        .min_scrolled_height(height)
        .max_scroll_height(height)
        // **Always there, never appearing.** A bar that comes and goes with
        // the content changes the width under the content that decides
        // whether it is needed, and a log is one row from that boundary at
        // all times. One fewer thing that can disagree with itself.
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
        .stick_to_bottom(follow)
        // **Not animated, and that is the flicker.** A live log grows every
        // frame, so sticking to the bottom sets a new scroll target every
        // frame and the animation is always chasing one — while `rows` works
        // out which rows to build from an offset that is mid-glide. Land past
        // the end for a frame and the visible range is empty, which is the
        // list "oscillating, sometimes empty" that somebody reported over a
        // log of only 384 lines. Pinned rather than gliding is also what a
        // tail should do.
        .animate_scrolling(false)
        .column(Column::remainder())
        .body(|body| {
            body.rows(row, lines.len(), |mut r| {
                let line = lines[r.index()];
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
    fn the_command_is_the_first_line_until_the_log_fills_the_window() {
        // The pane opens holding the command stlx started, grows with the
        // lines, and scrolls once it meets the bottom edge — which is what
        // takes the command away. Sized here exactly as `watch` sizes it.
        use crate::engine::output::Line;
        let command = Line { err: true, text: "stlx: starting the game to watch it: ./game".into() };
        for (arrived, command_on_screen) in [(3, true), (120, false)] {
            let lines: Vec<Line> = std::iter::once(command.clone())
                .chain((1..arrived).map(|i| Line { err: false, text: format!("frame {i}") }))
                .collect();
            let mut h = Harness::builder()
                .with_size(egui::vec2(600.0, 300.0))
                .build_ui(move |ui| {
                    let shown: Vec<&Line> = lines.iter().collect();
                    let row = ui.text_style_height(&egui::TextStyle::Monospace);
                    let pitch = row + ui.spacing().item_spacing.y;
                    let room = ui.available_height() - ui.spacing().item_spacing.y;
                    let height =
                        log_height(shown.len(), room, pitch, ui.ctx().viewport_rect().height());
                    log_table(ui, &shown, true, height);
                });
            h.run_steps(4);

            let seen = labels(&h);
            assert_eq!(
                seen.iter().any(|l| l.starts_with("stlx: starting")),
                command_on_screen,
                "{arrived} lines arrived:\n{}",
                seen.join("\n")
            );
            if !command_on_screen {
                // Gone because it scrolled, not because the pane is empty:
                // the newest line is what a tail shows.
                let last = format!("frame {}", arrived - 1);
                assert!(seen.contains(&last), "the tail should show {last}:\n{}", seen.join("\n"));
            }
        }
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

    // Read back off the builder, so the line is what is actually spawned
    // rather than a second guess at how it was assembled.
    let whole: Vec<&std::ffi::OsStr> =
        std::iter::once(command.get_program()).chain(command.get_args()).collect();
    crate::trace::command("running inside the container", &whole);

    match command.spawn() {
        Ok(child) => (true, format!("asked the container to run it ({})", child.id())),
        Err(e) => (false, format!("could not reach the container: {e}")),
    }
}

/// How tall the output pane is: as tall as what has arrived, then as tall as
/// the window lets it be.
///
/// It opens holding one line — the command stlx started, see `trace` — in a
/// pane with room for that and no more, grows a row per line, and once it
/// reaches the bottom edge it stops growing and scrolls. Which is what carries
/// that first line off the top: by then the game is saying things worth more
/// of the room. It used to be a fixed share of the window from the first frame,
/// and one line in a box sized for twenty reads as nineteen that failed to
/// arrive.
///
/// `arrived` is every line kept, not the ones the find box lets through, so
/// typing a filter never moves the bottom edge while somebody is reading it.
/// `room` is what is left down to the bottom edge, `window` the whole height.
///
/// **Half a row over a whole number of them**, always. An exact multiple is the
/// boundary case: the last row either just fits or just does not, and "the last
/// log line keeps popping in and out of existence" is what that looked like.
/// So whole rows that fit WITH the half added back.
///
/// When the lists above have taken the window, the old fixed share is the
/// floor: the body scrolls instead, and the log stays a log rather than a
/// sliver under three tables.
pub(crate) fn log_height(arrived: usize, room: f32, pitch: f32, window: f32) -> f32 {
    let fits = (room / pitch - 0.5).floor();
    let crowded = (window * 0.45 / pitch).floor().max(8.0);
    let rows = (arrived as f32).clamp(1.0, fits.max(crowded));
    pitch * (rows + 0.5)
}

/// How long the run lasted, or has lasted so far.
///
/// **It stops when the game does.** A `ran for` that keeps climbing is a clock
/// saying the game is still going, on a window whose heading has just said it
/// is not — and what somebody wants from a run that has finished is how long
/// it lasted, not how long ago it started. Reported after a session where
/// WiVRn closed the game on a disconnect: the window noticed, and the number
/// beside it did not.
///
/// The end is when this window SAW the end, which is up to half a second after
/// it happened — the poll interval. Nothing closer is available without asking
/// the kernel for a time it does not keep.
pub(crate) fn ran_for(
    started: std::time::Instant,
    ended_at: Option<std::time::Instant>,
) -> std::time::Duration {
    match ended_at {
        Some(at) => at.duration_since(started),
        None => started.elapsed(),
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

/// The log pane, driven the way a live game drives it.
///
/// **Written to reproduce a report, not to confirm a fix.** "The log still
/// blips" arrived after one attempt that turned out to be a wrong diagnosis,
/// so this grows the list frame by frame the way a talking game does and asks
/// the only question that matters: was anything on screen, every single frame?
#[cfg(all(test, feature = "gui"))]
mod log_pane {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::NodeT;

    fn drawn(h: &Harness<'_>) -> usize {
        h.root()
            .children_recursive()
            .filter(|n| n.accesskit_node().role() != egui::accesskit::Role::TextRun)
            .filter_map(|n| {
                let node = n.accesskit_node();
                node.label().or_else(|| node.value()).map(|l| l.to_string())
            })
            .filter(|l| l.starts_with("line "))
            .count()
    }

    /// Three lists in one column, which is what the real window is.
    ///
    /// The isolated table never blipped, so the cause was never the table. In
    /// the window the log is the LAST of three things that each say "fill
    /// whatever height is left", in a window that is often 520px tall — and
    /// what is left, after two capped lists and their headings, can be
    /// nothing at all.
    #[test]
    fn the_log_still_has_room_under_two_other_lists() {
        let tail = crate::engine::output::Tail::new(200);
        for i in 0..60 {
            tail.push(crate::engine::output::Line { err: false, text: format!("line {i}") });
        }
        let feed = std::sync::Arc::clone(&tail);
        let dlls: Vec<String> = (0..114).map(|i| format!("C:\\lib{i}.dll")).collect();
        let procs: Vec<crate::engine::running::Process> = (0..16)
            .map(|i| crate::engine::running::Process {
                pid: 100 + i,
                name: format!("proc{i}"),
                nice: 0,
                threads: 1,
                cpus: "0-15".into(),
            })
            .collect();

        // The size the window actually opens at.
        let mut h = Harness::builder()
            .with_size(egui::vec2(760.0, 520.0))
            .build_ui(move |ui| {
                let share = 520.0 * 0.3;
                process_table(ui, &procs, share);
                ui.weak("114 DLLs loaded between them");
                dll_table(ui, &dlls, share);
                ui.weak("output");
                let lines = feed.lines();
                let shown: Vec<&crate::engine::output::Line> = lines.iter().collect();
                log_table(ui, &shown, true, 200.0);
            });
        h.run_steps(4);

        assert!(
            drawn(&h) > 0,
            "the log had no room left under the other two, which is the blip"
        );
    }

    /// A wine log line is not short, and `rows` gives every row one height.
    #[test]
    fn a_long_line_stays_inside_its_row() {
        let tail = crate::engine::output::Tail::new(200);
        for i in 0..20 {
            tail.push(crate::engine::output::Line {
                err: false,
                // The shape of a real one: dxvk and wine print paths and
                // stack frames, and they are far wider than any window.
                text: format!(
                    "line {i} warn:  wine: Call to unimplemented function                      KERNEL32.dll.SetThreadDescription, aborting at                      0x00007fffdeadbeef in module Z:\\mnt\\games\\steam\\                     steamapps\\common\\Some Game\\bin\\x64\\Game.exe"
                ),
            });
        }
        let feed = std::sync::Arc::clone(&tail);
        let mut h = Harness::builder()
            .with_size(egui::vec2(700.0, 300.0))
            .build_ui(move |ui| {
                let lines = feed.lines();
                let shown: Vec<&crate::engine::output::Line> = lines.iter().collect();
                log_table(ui, &shown, true, 200.0);
            });
        h.run_steps(3);

        let row = h.ctx.style_of(egui::Theme::Dark).text_styles[&egui::TextStyle::Monospace].size;
        let tall: Vec<f32> = h
            .root()
            .children_recursive()
            .filter(|n| n.accesskit_node().role() != egui::accesskit::Role::TextRun)
            .filter(|n| {
                n.accesskit_node()
                    .value()
                    .is_some_and(|v| v.starts_with("line "))
            })
            .map(|n| n.rect().height())
            .filter(|h| *h > row * 2.0)
            .collect();

        assert!(
            tall.is_empty(),
            "{} lines wrapped past their row, which makes the list fight itself \
             every frame: heights {tall:?} against a row of {row}",
            tall.len()
        );
    }

    /// A log that has stopped moving must stop changing.
    ///
    /// **The reproduction the other three missed**, because all of them grew
    /// the list. Reported after a game had FINISHED, with the lines stable:
    /// blinking at about thirty hertz, the last line popping in and out, and
    /// maximising the window stopping it — which is the signature of a layout
    /// that has two answers and alternates between them rather than settling.
    #[test]
    fn a_finished_log_settles() {
        let tail = crate::engine::output::Tail::new(200);
        for i in 0..60 {
            tail.push(crate::engine::output::Line { err: false, text: format!("line {i}") });
        }
        let lines: Vec<crate::engine::output::Line> = tail.lines();

        // The height the window actually uses — half a row over a whole
        // number of them, so the last one is never exactly on the boundary.
        let mut h = Harness::builder()
            .with_size(egui::vec2(700.0, 300.0))
            .build_ui(move |ui| {
                let row = ui.text_style_height(&egui::TextStyle::Monospace);
                let height = (row + ui.spacing().item_spacing.y) * 14.5;
                let shown: Vec<&crate::engine::output::Line> = lines.iter().collect();
                log_table(ui, &shown, true, height);
            });

        h.run_steps(4);
        let settled = drawn(&h);
        let mut seen = vec![settled];
        for _ in 0..20 {
            h.run_steps(1);
            seen.push(drawn(&h));
        }
        assert!(
            seen.iter().all(|n| *n == settled),
            "a log nobody is adding to drew {settled} rows and then {seen:?} — \
             which is the blinking"
        );
    }

    /// A settled window must stop asking for frames.
    ///
    /// **The signature the other tests could not see.** Counting rows only
    /// catches a frame that drew nothing; this catches the loop itself —
    /// "hovering rerenders so fast the helicopter blade effect shows" is egui
    /// being asked for another frame, immediately, forever, because a scroll
    /// target keeps moving. `stick_to_bottom` sets that target, the animation
    /// asks for a frame to reach it, and a virtualised table recomputes its
    /// height from the rows the new offset selected — which moves the target.
    #[test]
    fn a_finished_log_stops_asking_for_frames() {
        let tail = crate::engine::output::Tail::new(200);
        for i in 0..60 {
            tail.push(crate::engine::output::Line { err: false, text: format!("line {i}") });
        }
        let lines: Vec<crate::engine::output::Line> = tail.lines();

        let mut h = Harness::builder()
            .with_size(egui::vec2(700.0, 300.0))
            .build_ui(move |ui| {
                let row = ui.text_style_height(&egui::TextStyle::Monospace);
                let height = (row + ui.spacing().item_spacing.y) * 14.5;
                let shown: Vec<&crate::engine::output::Line> = lines.iter().collect();
                // `true`, which is what the window did every frame before
                // this: re-pin the tail whether or not anything arrived.
                log_table(ui, &shown, true, height);
            });

        // Generous: an animation is allowed to finish.
        h.run_steps(30);
        assert!(
            !h.ctx.has_requested_repaint(),
            "a log nobody is adding to still wants another frame, which is the \
             loop that shows up as blinking"
        );
    }

    #[test]
    fn a_growing_log_is_never_blank() {
        let tail = crate::engine::output::Tail::new(200);
        for i in 0..40 {
            tail.push(crate::engine::output::Line {
                err: false,
                text: format!("line {i}"),
            });
        }
        let feed = std::sync::Arc::clone(&tail);
        let mut next = 40;

        let mut h = Harness::builder()
            .with_size(egui::vec2(700.0, 300.0))
            .build_ui(move |ui| {
                // A line per frame, which is a quiet game rather than a loud
                // one — and enough for the row count to change under the
                // table on every single pass.
                feed.push(crate::engine::output::Line {
                    err: next % 7 == 0,
                    text: format!("line {next}"),
                });
                next += 1;
                let lines = feed.lines();
                let shown: Vec<&crate::engine::output::Line> = lines.iter().collect();
                log_table(ui, &shown, true, 200.0);
            });

        let mut blank = Vec::new();
        for frame in 0..30 {
            h.run_steps(1);
            if drawn(&h) == 0 {
                blank.push(frame);
            }
        }
        assert!(
            blank.is_empty(),
            "the log drew nothing on {} of 30 frames: {blank:?}",
            blank.len()
        );
    }
}
