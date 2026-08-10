//! The inspector window.
//!
//! A pure function of a `Snapshot` — it renders, and in `inspect` mode it
//! answers one question: continue, or not. It holds no state the engine cares
//! about and never touches the filesystem.

use crate::snapshot::{EnvVar, Snapshot};
use eframe::egui;

/// What the window is for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// A game is waiting behind this window.
    Inspect,
    /// Nothing is waiting; this is a stored snapshot.
    Review,
}

/// What the user decided.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Continue,
    /// Do not launch. This is the ONE way stlx stops a game from starting, and
    /// it is not a violation of spec §9: that rule constrains *failures*, and
    /// this is an explicit instruction. Closing the window is deliberately
    /// NOT cancelling — a stray click must not silently eat a launch.
    Cancel,
}

pub fn show(snap: Snapshot, mode: Mode) -> Result<Outcome, eframe::Error> {
    let title = match snap.game_name.as_deref() {
        Some(name) => format!("{name} — stlx"),
        None => format!("appid {} — stlx", snap.appid),
    };

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([900.0, 700.0])
            .with_min_inner_size([520.0, 320.0])
            .with_title(&title),
        ..Default::default()
    };

    // The window runs on this thread; the decision comes back through a
    // shared cell rather than a return value.
    let decision = std::rc::Rc::new(std::cell::Cell::new(Outcome::Continue));

    let app = Inspector {
        snap,
        mode,
        filter: String::new(),
        decision: std::rc::Rc::clone(&decision),
    };
    eframe::run_native(&title, options, Box::new(move |_cc| Ok(Box::new(app))))?;

    Ok(decision.get())
}

struct Inspector {
    snap: Snapshot,
    mode: Mode,
    filter: String,
    decision: std::rc::Rc<std::cell::Cell<Outcome>>,
}

impl eframe::App for Inspector {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.mode == Mode::Inspect {
            egui::Panel::bottom("actions").show(ui, |ui| {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label("The game is waiting.");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("  Continue  ").clicked() {
                            self.decision.set(Outcome::Continue);
                            ui.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        if ui.button("  Cancel  ").clicked() {
                            self.decision.set(Outcome::Cancel);
                            ui.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                });
                ui.add_space(6.0);
            });
        }

        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| self.body(ui));
        });
    }
}

impl Inspector {
    fn body(&mut self, ui: &mut egui::Ui) {
        self.header(ui);

        ui.horizontal(|ui| {
            ui.label("filter");
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .hint_text("paths, variables, anything")
                    .desired_width(340.0),
            );
            if !self.filter.is_empty() && ui.button("clear").clicked() {
                self.filter.clear();
            }
            r
        });
        ui.separator();

        self.runtime(ui);
        self.chain(ui);
        self.prefix(ui);
        self.vulkan(ui);
        self.logs(ui);
        self.commands(ui);
        self.environment(ui);
        self.unresolved(ui);
    }

    fn header(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading(self.snap.game_name.as_deref().unwrap_or("(unknown game)"));
            ui.weak(format!("[{}]", self.snap.appid));
            if self.snap.is_shortcut {
                ui.weak("non-Steam shortcut");
            }
        });
        if self.snap.argv_lossy {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "command contained non-UTF-8 bytes; shown lossily",
            );
        }
    }

    fn runtime(&self, ui: &mut egui::Ui) {
        section(ui, "Runtime", |ui| {
            let rt = &self.snap.runtime;
            field(ui, "container", rt.container.as_deref().unwrap_or("none"));
            if let Some(shim) = &rt.container_shim {
                field(ui, "shim", shim);
            }
            match rt.windows_layer.as_deref() {
                Some(layer) => field(ui, "windows layer", layer),
                None => {
                    // Do not let an absence read as a fact: a wrapper in the
                    // chain means this is unknown, not "native".
                    let wrapped = self.snap.chain.iter().any(|l| l.role == "wrapper");
                    field(
                        ui,
                        "windows layer",
                        if wrapped {
                            "unknown — a wrapper chooses it later"
                        } else {
                            "none (native binary)"
                        },
                    );
                }
            }
            if rt.flatpak {
                field(ui, "flatpak", "yes");
            }
        });
    }

    fn chain(&self, ui: &mut egui::Ui) {
        section(ui, "Chain", |ui| {
            // A Grid, not horizontal+indent: a horizontal layout leaves the
            // available width unbounded so long paths never wrap, and an
            // indent gives a vertical layout that stacks each label above its
            // value. A grid is the only one of the three that gives aligned
            // columns AND wrapping.
            egui::Grid::new("chain")
                .num_columns(2)
                .spacing([12.0, 4.0])
                .min_col_width(140.0)
                .show(ui, |ui| {
                    for link in &self.snap.chain {
                        if !matches(&self.filter, &[&link.role, &link.path]) {
                            continue;
                        }
                        ui.label(egui::RichText::new(&link.role).strong());
                        // Args belong WITH the command, not below its version:
                        // `proton waitforexitandrun` is one thought, and
                        // splitting it across three rows made the reader
                        // reassemble it.
                        let mut line = link.path.clone();
                        if !link.args.is_empty() {
                            line.push(' ');
                            line.push_str(&link.args.join(" "));
                        }
                        mono_wrapped(ui, &line);
                        ui.end_row();

                        if let Some(v) = &link.version {
                            ui.label(egui::RichText::new("version").weak());
                            mono_wrapped(ui, v);
                            ui.end_row();
                        }
                    }
                });
        });
    }

    fn prefix(&self, ui: &mut egui::Ui) {
        section(ui, "Prefix", |ui| match &self.snap.prefix {
            Some(p) if p.exists => {
                field_mono(ui, "pfx", &p.pfx_path);
                if let Some(v) = &p.wine_version {
                    field(ui, "wine version", v);
                }
            }
            Some(p) => {
                field_mono(ui, "compatdata", &p.compat_data_path);
                ui.weak("no pfx inside — this launch has no wine prefix");
            }
            None => {
                ui.weak("none");
            }
        });
    }

    fn vulkan(&self, ui: &mut egui::Ui) {
        section(ui, "Vulkan", |ui| {
            match (&self.snap.vulkan.selected, &self.snap.vulkan.selected_via) {
                (Some(sel), via) => {
                    field_mono(ui, "selected", sel);
                    if let Some(v) = via {
                        field(ui, "via", v);
                    }
                }
                (None, _) => field(ui, "selected", "nothing (system default)"),
            }
            for icd in &self.snap.vulkan.available_icds {
                if !matches(&self.filter, &[icd]) {
                    continue;
                }
                indented(ui, |ui| {
                    ui.monospace(icd);
                });
            }
        });
    }

    fn logs(&self, ui: &mut egui::Ui) {
        section(ui, "Logs", |ui| {
            for log in &self.snap.logs {
                if !matches(&self.filter, &[&log.what, &log.path]) {
                    continue;
                }
                ui.horizontal(|ui| {
                    let (text, colour) = if log.enabled {
                        ("on", ui.visuals().text_color())
                    } else {
                        ("off", ui.visuals().weak_text_color())
                    };
                    ui.add_sized([32.0, 18.0], egui::Label::new(egui::RichText::new(text).color(colour)));
                    ui.add_sized([70.0, 18.0], egui::Label::new(&log.what));
                    ui.monospace(&log.path);
                });
            }
        });
    }

    fn commands(&self, ui: &mut egui::Ui) {
        section(ui, "Commands", |ui| {
            copyable(ui, "original", &self.snap.commands.original.join(" "));

            if let Some(sp) = &self.snap.commands.straight_proton {
                let label = if self.snap.commands.approximate {
                    "outside steam (unverified)"
                } else {
                    "outside steam"
                };
                copyable(ui, label, sp);
            }
            if let Some(sh) = &self.snap.commands.shell_into_prefix {
                copyable(ui, "into the prefix", sh);
            }
        });
    }

    fn environment(&mut self, ui: &mut egui::Ui) {
        let total = self.snap.env.len();
        egui::CollapsingHeader::new(format!("Environment ({total})"))
            .default_open(true)
            .show(ui, |ui| {
                let needle = self.filter.to_ascii_lowercase();
                for origin in ["launch-options", "steam", "inherited", "unknown"] {
                    let group: Vec<&EnvVar> = self
                        .snap
                        .env
                        .iter()
                        .filter(|v| v.origin == origin)
                        .filter(|v| {
                            needle.is_empty()
                                || v.key.to_ascii_lowercase().contains(&needle)
                                || v.value.to_ascii_lowercase().contains(&needle)
                        })
                        .collect();
                    if group.is_empty() {
                        continue;
                    }

                    // The provenance answer to "am I setting this just for
                    // this game?" — the whole reason §7.1 reads localconfig.
                    let open = matches!(origin, "launch-options" | "steam")
                        || !self.filter.is_empty();
                    egui::CollapsingHeader::new(format!("{origin} ({})", group.len()))
                        .id_salt(origin)
                        .default_open(open)
                        .show(ui, |ui| {
                            egui::Grid::new(format!("env-{origin}"))
                                .num_columns(2)
                                .striped(true)
                                .show(ui, |ui| {
                                    for v in group {
                                        ui.monospace(&v.key);
                                        if v.redacted {
                                            ui.weak("REDACTED");
                                        } else {
                                            mono_wrapped(ui, &v.value);
                                        }
                                        ui.end_row();
                                    }
                                });
                        });
                }
            });
    }

    fn unresolved(&self, ui: &mut egui::Ui) {
        if self.snap.errors.is_empty() {
            return;
        }
        section(ui, "Unresolved", |ui| {
            for e in &self.snap.errors {
                ui.horizontal_wrapped(|ui| {
                    ui.add_sized([90.0, 18.0], egui::Label::new(egui::RichText::new(&e.stage).weak()));
                    ui.label(&e.message);
                });
            }
        });
    }
}

fn section(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    egui::CollapsingHeader::new(title).default_open(true).show(ui, body);
}

/// Does any of `hay` match the filter? An empty filter matches everything, so
/// the unfiltered view is the normal path rather than a special case.
fn matches(filter: &str, hay: &[&str]) -> bool {
    if filter.is_empty() {
        return true;
    }
    let needle = filter.to_lowercase();
    hay.iter().any(|h| h.to_lowercase().contains(&needle))
}

fn field(ui: &mut egui::Ui, label: &str, value: &str) {
    two_column(ui, label, |ui| {
        ui.add(egui::Label::new(value).wrap());
    });
}

fn field_mono(ui: &mut egui::Ui, label: &str, value: &str) {
    two_column(ui, label, |ui| mono_wrapped(ui, value));
}

/// A weak label beside a value that wraps, aligned with its neighbours.
fn two_column(ui: &mut egui::Ui, label: &str, value: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(("field", label))
        .num_columns(2)
        .spacing([12.0, 4.0])
        .min_col_width(140.0)
        .show(ui, |ui| {
            ui.label(egui::RichText::new(label).weak());
            value(ui);
            ui.end_row();
        });
}

/// Monospace text that WRAPS.
///
/// Without this, long values — commands, `STEAM_RUNTIME_LIBRARY_PATH`,
/// `SteamGenericControllers` — run off the right edge and are simply
/// unreadable, since there is no horizontal scrollbar.
fn mono_wrapped(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).monospace()).wrap());
}

/// Indent a block, keeping the available width correct.
///
/// `horizontal` + `add_space` does NOT do this: inside a horizontal layout the
/// available width is effectively unbounded, so `wrap()` never engages and long
/// values run off the right edge with no scrollbar. `ui.indent` constrains the
/// child's width, which is what makes wrapping work.
fn indented(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    ui.indent("indent", |ui| {
        ui.add_space(0.0);
        body(ui);
    });
}

/// A command with a copy button.
///
/// Note the clipboard caveat in spec §10.5: X11 and Wayland clipboards are
/// ownership-based, so in `inspect` mode this process exits into the game and
/// the copied text can evaporate unless a clipboard manager took it. The
/// snapshot on disk is always the durable route.
fn copyable(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.add_sized([150.0, 18.0], egui::Label::new(egui::RichText::new(label).weak()));
        if ui.button("copy").clicked() {
            ui.ctx().copy_text(value.to_string());
        }
    });
    indented(ui, |ui| {
        mono_wrapped(ui, value);
    });
}

// ------------------------------------------------------------ precondition gate

/// How a wait ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WaitOutcome {
    /// The condition became true.
    Ready,
    /// The deadline passed. Spec §11.3: bounded, and expiry launches.
    TimedOut,
    /// The user chose not to wait.
    ContinueAnyway,
    Cancel,
}

/// Hold the launch until an OpenXR runtime appears, or the deadline passes.
///
/// Spec §11.3's constraints are all structural here: bounded by `deadline`,
/// visible because it IS a window, skippable from the first frame, opt-in
/// because the caller only reaches this behind a flag — and fail-open because
/// a window that cannot open returns an error, and the caller launches.
pub fn wait_for(
    input: &crate::engine::input::LaunchInput,
    conditions: Vec<crate::engine::gate::Condition>,
    deadline: std::time::Duration,
) -> Result<WaitOutcome, eframe::Error> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([440.0, 170.0])
            .with_resizable(false)
            .with_title("Waiting — stlx"),
        ..Default::default()
    };

    let outcome = std::rc::Rc::new(std::cell::Cell::new(WaitOutcome::TimedOut));
    let app = Gate {
        env_snapshot: input.clone_for_polling(),
        conditions,
        pending: None,
        deadline,
        started: std::time::Instant::now(),
        last_poll: None,
        outcome: std::rc::Rc::clone(&outcome),
    };

    eframe::run_native("stlx-gate", options, Box::new(move |_cc| Ok(Box::new(app))))?;
    Ok(outcome.get())
}

struct Gate {
    env_snapshot: crate::engine::input::LaunchInput,
    conditions: Vec<crate::engine::gate::Condition>,
    pending: Option<crate::engine::gate::Condition>,
    deadline: std::time::Duration,
    started: std::time::Instant,
    last_poll: Option<std::time::Instant>,
    outcome: std::rc::Rc<std::cell::Cell<WaitOutcome>>,
}

impl eframe::App for Gate {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Poll twice a second; a filesystem stat is cheap but not free, and
        // this runs while someone is waiting to play.
        let now = std::time::Instant::now();
        if self.last_poll.is_none_or(|t| now.duration_since(t).as_millis() >= 500) {
            self.pending =
                crate::engine::gate::first_unmet(&self.conditions, &self.env_snapshot);
            self.last_poll = Some(now);
        }

        if self.last_poll.is_some() && self.pending.is_none() {
            self.outcome.set(WaitOutcome::Ready);
            ui.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        let elapsed = now.duration_since(self.started);
        if elapsed >= self.deadline {
            self.outcome.set(WaitOutcome::TimedOut);
            ui.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        let remaining = self.deadline.saturating_sub(elapsed).as_secs();

        egui::CentralPanel::default().show(ui, |ui| {
            ui.add_space(8.0);
            let (title, detail) = match &self.pending {
                Some(c) => (c.describe(), c.detail()),
                None => ("Ready".to_string(), ""),
            };
            ui.heading(title);
            ui.add_space(4.0);
            ui.label(detail);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("continuing anyway in {remaining}s"));
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("  Continue anyway  ").clicked() {
                    self.outcome.set(WaitOutcome::ContinueAnyway);
                    ui.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if ui.button("  Cancel  ").clicked() {
                    self.outcome.set(WaitOutcome::Cancel);
                    ui.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });

        // Nothing here is event-driven, so ask for the next frame explicitly.
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    }
}
