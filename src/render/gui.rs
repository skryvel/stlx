//! The inspector window.
//!
//! Mostly a function of a `Snapshot`: it renders, and in `inspect` mode it
//! answers one question — continue, or not.
//!
//! The one thing it may write is stlx's own config, and only when a button is
//! pressed. That was originally forbidden here, and the prohibition was worth
//! having for as long as this was an inspector; editing is the point at which
//! it stops paying for itself, because the alternative is a second window or a
//! round trip through `main` for every widget. So the rule is narrower now:
//! **the config file, on explicit action, and nothing else.** A failed write
//! is shown in the window rather than propagated — nothing about editing may
//! reach the launch path (spec §9).

use crate::snapshot::{EnvVar, Snapshot};
use eframe::egui;
use std::path::PathBuf;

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

/// What the window needs in order to edit settings, or `None` for a read-only
/// view.
pub struct Editing {
    pub path: PathBuf,
    pub config: crate::config::Config,
    /// What the Windows-layer picker can offer. Enumerated by the caller,
    /// because finding them is a filesystem walk and this module does not do
    /// those.
    pub tools: Vec<crate::engine::compat_tools::CompatTool>,
    /// The tool Steam itself put in the command, before any of our swapping.
    ///
    /// Must come from the ORIGINAL argv: the snapshot is built after `apply`,
    /// so reading it back from there would show our own choice labelled as
    /// Steam's — and the whole point of showing it is that "Steam's choice" is
    /// otherwise a name for something you cannot see.
    pub steam_choice: Option<crate::engine::compat_tools::CompatTool>,
}

/// What came back out of the window.
pub struct Decision {
    pub outcome: Outcome,
    /// The config as it stands on closing, but ONLY if something was edited.
    ///
    /// `None` therefore means "nothing to redo", which is what lets the caller
    /// skip recomputing the launch in the overwhelmingly common case where the
    /// window was only looked at.
    pub edited: Option<crate::config::Config>,
}

pub fn show(
    snap: Snapshot,
    mode: Mode,
    editing: Option<Editing>,
) -> Result<Decision, eframe::Error> {
    let title = match snap.game_name.as_deref() {
        Some(name) => format!("{name} — stlx"),
        None => format!("appid {} — stlx", snap.appid),
    };

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            // A starting guess only; `fit_to_monitor` corrects it on the first
            // frame, once there is a monitor to measure.
            .with_inner_size([1000.0, 760.0])
            .with_min_inner_size([480.0, 320.0])
            .with_title(&title),
        ..Default::default()
    };

    // The window runs on this thread; results come back through shared cells
    // rather than return values.
    let decision = std::rc::Rc::new(std::cell::Cell::new(Outcome::Continue));
    let edited: std::rc::Rc<std::cell::RefCell<Option<crate::config::Config>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));

    let editor = crate::render::edit::Editor::new(
        snap.appid,
        editing.as_ref().map(|e| e.path.clone()).unwrap_or_default(),
    );
    let app = Inspector {
        snap,
        mode,
        editing,
        editor,
        sized: false,
        notice: None,
        filter: String::new(),
        decision: std::rc::Rc::clone(&decision),
        edited: std::rc::Rc::clone(&edited),
    };
    eframe::run_native(&title, options, Box::new(move |_cc| Ok(Box::new(app))))?;

    Ok(Decision { outcome: decision.get(), edited: edited.borrow_mut().take() })
}

struct Inspector {
    snap: Snapshot,
    mode: Mode,
    editing: Option<Editing>,
    editor: crate::render::edit::Editor,
    /// Whether the one-off resize has happened.
    sized: bool,
    /// The result of the last edit, good or bad. Shown where the edit was
    /// made, because a silent save is indistinguishable from a broken button.
    notice: Option<(bool, String)>,
    filter: String,
    decision: std::rc::Rc<std::cell::Cell<Outcome>>,
    edited: std::rc::Rc<std::cell::RefCell<Option<crate::config::Config>>>,
}

impl eframe::App for Inspector {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.fit_to_monitor(ui);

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
    /// Take the screen height that is actually there, once.
    ///
    /// The window is mostly a long list, so height is what it is short of. A
    /// fixed size cannot be right on both a 4K monitor and a Steam Deck's
    /// 1280x800, and the monitor size is not known until there is a window to
    /// ask — hence a first-frame correction rather than a constant.
    ///
    /// The margin is what leaves a Deck's window usable rather than jammed
    /// under its panels.
    fn fit_to_monitor(&mut self, ui: &mut egui::Ui) {
        if self.sized {
            return;
        }
        self.sized = true;

        let Some(monitor) = ui.ctx().input(|i| i.viewport().monitor_size) else { return };
        if monitor.x < 1.0 || monitor.y < 1.0 {
            return;
        }

        let size = egui::vec2(
            (monitor.x * 0.72).clamp(480.0, 1180.0),
            (monitor.y * 0.90).clamp(320.0, 1400.0),
        );
        ui.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
    }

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
        if let Some((ok, message)) = &self.notice {
            let colour =
                if *ok { ui.visuals().weak_text_color() } else { ui.visuals().error_fg_color };
            ui.colored_label(colour, message);
        }
        ui.separator();

        self.applied(ui);
        self.windows_layer(ui);
        self.settings(ui);
        self.runtime(ui);
        self.chain(ui);
        self.prefix(ui);
        self.storage(ui);
        self.vulkan(ui);
        self.input_devices(ui);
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

    /// What stlx is doing to this launch, and the way to undo it.
    ///
    /// Computed live from config rather than read off the snapshot. The
    /// snapshot describes the launch as it was resolved *before* this window
    /// opened, so a variable added thirty seconds ago is not in it — and a
    /// list headed "Changed by stlx (0)" sitting directly above the change you
    /// just made reads as a broken tool. `describe` is the intention;
    /// `main` recomputes the launch itself when the window closes.
    fn applied(&mut self, ui: &mut egui::Ui) {
        let key = self.snap.appid.to_string();
        let (changes, has_game_settings) = match &self.editing {
            Some(e) => (
                crate::engine::apply::describe(
                    &e.config.resolve(self.snap.appid),
                    e.steam_choice.as_ref().map(|t| t.name.as_str()),
                ),
                e.config.games.contains_key(&key),
            ),
            // No config in play: the snapshot is the only account there is,
            // and it is a complete one.
            None => (self.snap.applied.clone(), false),
        };

        let kept: Vec<(String, String, String)> = changes
            .iter()
            .filter(|c| matches(&self.filter, &[&c.what, &c.scope, &c.detail]))
            .map(|c| {
                (
                    c.what.clone(),
                    c.scope.strip_prefix("config-").unwrap_or(&c.scope).to_string(),
                    c.detail.clone(),
                )
            })
            .collect();

        // Nothing changed and nothing to undo: a pure inspection says so by
        // saying nothing.
        if kept.is_empty() && !has_game_settings {
            return;
        }
        if kept.is_empty() && !self.filter.is_empty() {
            return;
        }

        let mut reset = false;
        egui::CollapsingHeader::new(format!("Changed by stlx ({})", changes.len()))
            .default_open(true)
            .show(ui, |ui| {
                grid(ui, "applied", 3, |ui| {
                    for (what, scope, detail) in &kept {
                        label_cell(ui, what);
                        // "game" versus "default" is the question that started
                        // this whole project. It gets a colour.
                        let colour = if scope == "game" {
                            ui.visuals().warn_fg_color
                        } else {
                            ui.visuals().weak_text_color()
                        };
                        ui.label(egui::RichText::new(scope).color(colour));
                        mono_wrapped(ui, detail);
                        ui.end_row();
                    }
                });

                if has_game_settings {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.button("Reset this game").clicked() {
                            reset = true;
                        }
                        ui.weak("discards this game's own settings; defaults are untouched");
                    });
                }
            });

        if reset {
            self.reset_game(&key);
        }
    }

    fn reset_game(&mut self, key: &str) {
        if let Some(editing) = self.editing.as_mut() {
            editing.config.games.remove(key);
        }
        self.save();
    }

    /// Persist, and hand the config back so the caller can recompute.
    ///
    /// Both halves matter. Writing alone would mean the edit took effect at
    /// the *next* launch while this window sat in front of the launch it
    /// describes; returning it alone would mean the setting evaporated on
    /// close. Spec §3's pipeline order — `show → edit → snapshot → write →
    /// exec` — is what the second half is for.
    fn save(&mut self) {
        let Some(editing) = self.editing.as_ref() else { return };
        let result = crate::config::save(&editing.path, &editing.config);

        self.notice = Some(match (&result, self.mode) {
            (Ok(()), Mode::Inspect) => (true, "saved, and applied to this launch".to_string()),
            (Ok(()), Mode::Review) => (true, "saved".to_string()),
            (Err(e), _) => (false, format!("could not write {}: {e}", editing.path.display())),
        });

        if result.is_ok() {
            *self.edited.borrow_mut() = Some(editing.config.clone());
        }
    }

    /// Pick which Proton runs this game.
    ///
    /// The reason this has to exist: once stlx is what Steam's "force a
    /// specific compatibility tool" dropdown is set to, that dropdown can no
    /// longer say *which* Proton. The choice does not disappear, it just stops
    /// having anywhere to live — so it lives here (spec §15).
    fn windows_layer(&mut self, ui: &mut egui::Ui) {
        let Some(editing) = &self.editing else { return };

        // Grouped by whether the tool wants the runtime Steam already set up.
        let offered =
            crate::engine::compat_tools::choices(&editing.tools, editing.steam_choice.as_ref());
        if offered.is_empty() {
            return;
        }
        let usable: Vec<(String, String, bool)> = offered
            .iter()
            .map(|(t, fits)| (t.name.clone(), t.display_name.clone(), *fits))
            .collect();

        // "Steam's choice" names something you otherwise cannot see, and
        // silently getting Proton 5.0 is exactly the surprise this exists to
        // prevent. So it says which one.
        let steams = match &editing.steam_choice {
            Some(t) => format!("Steam's choice — {}", t.display_name),
            None => "Steam's choice".to_string(),
        };

        let key = self.snap.appid.to_string();
        let current: Option<String> = editing
            .config
            .games
            .get(&key)
            .and_then(|g| g.compat_tool.clone())
            .or_else(|| editing.config.defaults.compat_tool.clone());

        let label = current
            .as_deref()
            .map(|name| {
                usable
                    .iter()
                    .find(|(n, _, _)| n == name)
                    .map(|(_, d, _)| d.clone())
                    // Configured but not installed. Saying so beats silently
                    // showing Steam's choice as though nothing were set.
                    .unwrap_or_else(|| format!("{name} — not installed"))
            })
            .unwrap_or_else(|| steams.clone());

        if !matches(&self.filter, &["windows layer", "proton", &label]) {
            return;
        }

        let mut picked: Option<Option<String>> = None;
        section(ui, "Windows layer", |ui| {
            grid(ui, "windows-layer", 2, |ui| {
                label_cell(ui, "run with");
                egui::ComboBox::from_id_salt("compat-tool")
                    .selected_text(&label)
                    .width(420.0)
                    .show_ui(ui, |ui| {
                        // Unset is a first-class option, not an empty row:
                        // "let Steam decide" is the right answer most of the
                        // time and must be reachable again after choosing.
                        if ui.selectable_label(current.is_none(), &steams).clicked() {
                            picked = Some(None);
                        }
                        let mut separated = false;
                        for (name, display, fits) in &usable {
                            // The boundary is labelled rather than left as a
                            // silently reordered list: a reader is owed the
                            // reason an option sank to the bottom.
                            if !fits && !separated {
                                separated = true;
                                ui.separator();
                                ui.weak("needs a different runtime than this launch has");
                            }
                            let selected = current.as_deref() == Some(name.as_str());
                            if ui.selectable_label(selected, display).clicked() {
                                picked = Some(Some(name.clone()));
                            }
                        }
                    });
                ui.end_row();

                // The caveat again, in place, for the choice actually made —
                // the dropdown is shut by the time it matters.
                if let Some(chosen) = &current
                    && usable.iter().any(|(n, _, fits)| n == chosen && !*fits)
                {
                    label_cell(ui, "");
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        "this wants a different runtime than Steam set up for this launch; \
                         it often works anyway",
                    );
                    ui.end_row();
                }
            });
        });

        if let Some(choice) = picked {
            self.set_compat_tool(&key, choice);
        }
    }

    fn set_compat_tool(&mut self, key: &str, choice: Option<String>) {
        if let Some(editing) = self.editing.as_mut() {
            // Per game, always. A default Proton for every title is a thing
            // somebody might want and a thing nobody would expect from a
            // dropdown sitting under one game's name.
            editing.config.games.entry(key.to_string()).or_default().compat_tool = choice;
        }
        self.save();
    }

    /// stlx's own settings, editable.
    fn settings(&mut self, ui: &mut egui::Ui) {
        // Taken out and put back: the editor needs `&mut Config` while the
        // window needs `&mut self` for the save that follows.
        let Some(mut editing) = self.editing.take() else { return };
        let changed = self.editor.show(ui, &mut editing.config, &self.filter);
        self.editing = Some(editing);

        if changed {
            self.save();
        }
    }

    fn runtime(&self, ui: &mut egui::Ui) {
        let rt = &self.snap.runtime;
        let mut rows = vec![(
            "container".to_string(),
            rt.container.clone().unwrap_or_else(|| "none".to_string()),
        )];
        if let Some(shim) = &rt.container_shim {
            rows.push(("shim".to_string(), shim.clone()));
        }
        rows.push((
            "windows layer".to_string(),
            match rt.windows_layer.as_deref() {
                Some(layer) => layer.to_string(),
                // Do not let an absence read as a fact: a wrapper in the chain
                // means this is unknown, not "native".
                None if self.snap.chain.iter().any(|l| l.role == "wrapper") => {
                    "unknown — a wrapper chooses it later".to_string()
                }
                None => "none (native binary)".to_string(),
            },
        ));
        if rt.flatpak {
            rows.push(("flatpak".to_string(), "yes".to_string()));
        }
        rows_section(ui, "Runtime", &self.filter, &rows, false);
    }

    fn chain(&self, ui: &mut egui::Ui) {
        // Decide what survives before opening the section, or the heading
        // renders over nothing — which reads as a broken filter.
        let kept: Vec<&crate::snapshot::ChainLink> = self
            .snap
            .chain
            .iter()
            .filter(|l| matches(&self.filter, &[&l.role, &l.path, &l.args.join(" ")]))
            .collect();
        if kept.is_empty() {
            return;
        }
        section(ui, "Chain", |ui| {
            // A Grid, not horizontal+indent: a horizontal layout leaves the
            // available width unbounded so long paths never wrap, and an
            // indent gives a vertical layout that stacks each label above its
            // value. A grid is the only one of the three that gives aligned
            // columns AND wrapping.
            grid(ui, "chain", 2, |ui| {
                for link in kept {
                    ui.label(egui::RichText::new(&link.role).strong());
                    // Args belong WITH the command, not below its version:
                    // `proton waitforexitandrun` is one thought, and splitting
                    // it across three rows made the reader reassemble it.
                    let mut line = link.path.clone();
                    if !link.args.is_empty() {
                        line.push(' ');
                        line.push_str(&link.args.join(" "));
                    }
                    mono_wrapped(ui, &line);
                    ui.end_row();

                    if let Some(v) = &link.version {
                        label_cell(ui, "version");
                        mono_wrapped(ui, v);
                        ui.end_row();
                    }
                }
            });
        });
    }

    fn prefix(&self, ui: &mut egui::Ui) {
        let rows = match &self.snap.prefix {
            Some(p) if p.exists => {
                let mut r = vec![("pfx".to_string(), p.pfx_path.clone())];
                if let Some(v) = &p.wine_version {
                    r.push(("wine version".to_string(), v.clone()));
                }
                r
            }
            Some(p) => vec![
                ("compatdata".to_string(), p.compat_data_path.clone()),
                ("note".to_string(), "no pfx inside — this launch has no wine prefix".to_string()),
            ],
            None => vec![("prefix".to_string(), "none".to_string())],
        };
        rows_section(ui, "Prefix", &self.filter, &rows, true);
    }

    fn storage(&self, ui: &mut egui::Ui) {
        let kept: Vec<&crate::snapshot::Filesystem> = self
            .snap
            .filesystems
            .iter()
            .filter(|f| {
                matches(
                    &self.filter,
                    &[&f.what, &f.fstype, &f.mount_point, f.concern.as_deref().unwrap_or("")],
                )
            })
            .collect();
        if kept.is_empty() {
            return;
        }
        section(ui, "Storage", |ui| {
            grid(ui, "storage", 2, |ui| {
                for fs in kept {
                    label_cell(ui, &fs.what);
                    mono_wrapped(ui, &format!("{} on {}", fs.fstype, fs.mount_point));
                    ui.end_row();
                    // The concern is the reason the section exists, so it is
                    // not hidden behind a hover or an expander.
                    if let Some(c) = &fs.concern {
                        ui.label("");
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(c).color(ui.visuals().warn_fg_color),
                            )
                            .wrap(),
                        );
                        ui.end_row();
                    }
                }
            });
        });
    }

    fn vulkan(&self, ui: &mut egui::Ui) {
        let mut rows = vec![match (&self.snap.vulkan.selected, &self.snap.vulkan.selected_via) {
            (Some(sel), Some(via)) => ("selected".to_string(), format!("{sel}  (via {via})")),
            (Some(sel), None) => ("selected".to_string(), sel.clone()),
            (None, _) => ("selected".to_string(), "nothing (system default)".to_string()),
        }];
        for icd in &self.snap.vulkan.available_icds {
            rows.push(("available".to_string(), icd.clone()));
        }
        rows_section(ui, "Vulkan", &self.filter, &rows, true);
    }

    fn input_devices(&self, ui: &mut egui::Ui) {
        let rows: Vec<(String, String)> = self
            .snap
            .input_devices
            .iter()
            .map(|d| (d.kind.clone(), d.name.clone()))
            .collect();
        rows_section(ui, "Input devices", &self.filter, &rows, false);
    }

    fn logs(&self, ui: &mut egui::Ui) {
        let kept: Vec<&crate::snapshot::LogTarget> = self
            .snap
            .logs
            .iter()
            .filter(|l| matches(&self.filter, &[&l.what, &l.path]))
            .collect();
        if kept.is_empty() {
            return;
        }
        section(ui, "Logs", |ui| {
            for log in kept {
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
        let mut rows: Vec<(String, String)> =
            vec![("original".to_string(), self.snap.commands.original.join(" "))];

        if let Some(sp) = &self.snap.commands.straight_proton {
            let label = if self.snap.commands.approximate {
                "outside steam (approximate)"
            } else {
                "outside steam"
            };
            rows.push((label.to_string(), sp.clone()));
        }
        if let Some(sh) = &self.snap.commands.shell_into_prefix {
            rows.push(("into the prefix".to_string(), sh.clone()));
        }

        let kept: Vec<&(String, String)> =
            rows.iter().filter(|(l, v)| matches(&self.filter, &[l, v])).collect();
        if kept.is_empty() {
            return;
        }

        section(ui, "Commands", |ui| {
            for (label, value) in kept {
                copyable(ui, label, value);
            }
        });
    }

    fn environment(&mut self, ui: &mut egui::Ui) {
        let needle_empty = self.filter.is_empty();
        let any = needle_empty
            || self.snap.env.iter().any(|v| matches(&self.filter, &[&v.key, &v.value]));
        if !any {
            return;
        }
        let total = self.snap.env.len();
        let editable = self.editing.is_some();
        // Applied after the closure: the grid borrows `self.snap`, and taking
        // config while iterating it would be borrowing it twice.
        let mut promote: Option<(String, String)> = None;

        egui::CollapsingHeader::new(format!("Environment ({total})"))
            .default_open(true)
            .show(ui, |ui| {
                let needle = self.filter.to_ascii_lowercase();
                for origin in crate::snapshot::ENV_ORIGINS {
                    let origin = *origin;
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
                    let open = !matches!(origin, "inherited" | "unknown")
                        || !self.filter.is_empty();
                    // Ours are marked, so the two questions "who set this"
                    // and "did I set this" have different answers on screen.
                    let heading = egui::RichText::new(format!("{origin} ({})", group.len()));
                    let heading = if origin.starts_with("config-") {
                        heading.color(ui.visuals().warn_fg_color)
                    } else {
                        heading
                    };
                    egui::CollapsingHeader::new(heading)
                        .id_salt(origin)
                        .default_open(open)
                        .show(ui, |ui| {
                            grid(ui, &format!("env-{origin}"), 3, |ui| {
                                for v in group {
                                    ui.monospace(&v.key);
                                    if v.redacted {
                                        ui.weak("REDACTED");
                                    } else {
                                        mono_wrapped(ui, &v.value);
                                    }
                                    // Promote-from-snapshot (spec §3): editing
                                    // the value in front of you, rather than
                                    // typing a variable name into an empty
                                    // form — and without storing the other 169.
                                    //
                                    // A secret must not be promoted: the value
                                    // here is the word REDACTED, and writing
                                    // that into config would set the variable
                                    // to it.
                                    if editable
                                        && !v.redacted
                                        && !origin.starts_with("config-")
                                        && ui
                                            .add_sized(
                                                [52.0, 18.0],
                                                egui::Button::new("keep").small(),
                                            )
                                            .on_hover_text("copy this into stlx's settings")
                                            .clicked()
                                    {
                                        promote = Some((v.key.clone(), v.value.clone()));
                                    }
                                    ui.end_row();
                                }
                            });
                        });
                }
            });

        if let Some((key, value)) = promote {
            let scope = self.editor.scope;
            if let Some(editing) = self.editing.as_mut() {
                crate::render::edit::set_env(
                    &mut editing.config,
                    self.snap.appid,
                    scope,
                    &key,
                    &value,
                );
            }
            self.save();
        }
    }

    fn unresolved(&self, ui: &mut egui::Ui) {
        let kept: Vec<&crate::snapshot::EngineError> = self
            .snap
            .errors
            .iter()
            .filter(|e| matches(&self.filter, &[&e.stage, &e.message]))
            .collect();
        if kept.is_empty() {
            return;
        }
        section(ui, "Unresolved", |ui| {
            for e in kept {
                ui.horizontal_wrapped(|ui| {
                    ui.add_sized([90.0, 18.0], egui::Label::new(egui::RichText::new(&e.stage).weak()));
                    ui.label(&e.message);
                });
            }
        });
    }
}

pub(crate) fn section(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    egui::CollapsingHeader::new(title).default_open(true).show(ui, body);
}

/// A section of label/value rows that disappears entirely when the filter
/// excludes all of them.
///
/// Rendering an empty section is worse than useless: a filter matching nothing
/// left every heading on screen, which read as "the filter did not work".
fn rows_section(ui: &mut egui::Ui, title: &str, filter: &str, rows: &[(String, String)], mono: bool) {
    let kept: Vec<&(String, String)> = rows
        .iter()
        .filter(|(l, v)| matches(filter, &[l, v]))
        .collect();
    if kept.is_empty() {
        return;
    }
    section(ui, title, |ui| {
        grid(ui, title, 2, |ui| {
            for (label, value) in kept {
                label_cell(ui, label);
                if mono {
                    mono_wrapped(ui, value);
                } else {
                    ui.add(egui::Label::new(value).wrap());
                }
                ui.end_row();
            }
        });
    });
}

/// Does any of `hay` match the filter? An empty filter matches everything, so
/// the unfiltered view is the normal path rather than a special case.
pub(crate) fn matches(filter: &str, hay: &[&str]) -> bool {
    if filter.is_empty() {
        return true;
    }
    let needle = filter.to_lowercase();
    hay.iter().any(|h| h.to_lowercase().contains(&needle))
}

const LABEL_WIDTH: f32 = 140.0;
const GAP: f32 = 12.0;

/// The aligned grid every section is laid out in.
///
/// **One grid per section, never one per row.** Keying a grid on the row
/// label meant four attached joysticks produced four grids all called
/// "joystick", and egui reports a duplicate id by painting "First use of Grid
/// ID …" in red OVER the data — an error louder than the thing it is about.
///
/// **`max_col_width` is not optional.** It defaults to infinity, so without it
/// a cell never learns a wrapping width and long paths — `steamtinkerlaunch
/// waitforexitandrun …`, `STEAM_RUNTIME_LIBRARY_PATH` — run off the right
/// edge, where there is no horizontal scrollbar to reach them.
pub(crate) fn grid(ui: &mut egui::Ui, id: &str, columns: usize, body: impl FnOnce(&mut egui::Ui)) {
    let fixed = LABEL_WIDTH * (columns.saturating_sub(1)) as f32 + GAP * columns as f32;
    let value_width = (ui.available_width() - fixed).max(160.0);
    egui::Grid::new(("section", id))
        .num_columns(columns)
        .spacing([GAP, 4.0])
        .min_col_width(LABEL_WIDTH)
        .max_col_width(value_width)
        .show(ui, body);
}

/// The left-hand cell: a weak label, in the column everything else aligns to.
pub(crate) fn label_cell(ui: &mut egui::Ui, label: &str) {
    ui.label(egui::RichText::new(label).weak());
}

/// Monospace text that WRAPS.
///
/// Without this, long values — commands, `STEAM_RUNTIME_LIBRARY_PATH`,
/// `SteamGenericControllers` — run off the right edge and are simply
/// unreadable, since there is no horizontal scrollbar.
pub(crate) fn mono_wrapped(ui: &mut egui::Ui, text: &str) {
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

#[cfg(test)]
mod tests {
    use super::matches;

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
