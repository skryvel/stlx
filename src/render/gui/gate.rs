//! The precondition gate — a window that asks before a launch, not after.

use super::*;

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
    settle: std::time::Duration,
) -> Result<WaitOutcome, eframe::Error> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            // Room for the buttons that fix what it is waiting for.
            //
            // **Resizable, and a minimum rather than a fixed size.** This
            // window used to hold one heading and two buttons and could be
            // pinned to the pixel; it now holds however many remedies are
            // installed, a result line, and a command to copy. Content that
            // outgrows a window nobody can resize is content nobody can reach
            // — and the one thing you cannot do here is scroll to it, because
            // the launch is waiting.
            .with_inner_size([520.0, 340.0])
            .with_min_inner_size([420.0, 220.0])
            .with_title("Waiting — stlx"),
        ..Default::default()
    };

    // **Closing this window cancels the launch, and it says so.**
    //
    // The opposite of the report window, deliberately. There, closing
    // continues — you have read it, and a stray click must not eat a launch.
    // Here the window exists BECAUSE something is not ready, so closing it
    // most naturally reads as "stop this", and letting it mean "launch into
    // the broken session anyway" is the exact failure the gate was built to
    // prevent. Reported from a real launch: closed it, the game started.
    //
    // Both other answers are on screen as buttons, which is what makes this
    // safe: nothing is implied by a gesture that cannot also be said outright.
    let outcome = std::rc::Rc::new(std::cell::Cell::new(WaitOutcome::Cancel));
    let app = Gate {
        env_snapshot: input.clone_for_polling(),
        conditions,
        pending: None,
        said: None,
        started_here: Vec::new(),
        deadline,
        started: std::time::Instant::now(),
        last_poll: None,
        settle,
        ready_at: None,
        outcome: std::rc::Rc::clone(&outcome),
    };

    eframe::run_native("stlx-gate", options, Box::new(move |_cc| Ok(Box::new(app))))?;
    Ok(outcome.get())
}

pub(crate) struct Gate {
    env_snapshot: crate::engine::input::LaunchInput,
    conditions: Vec<crate::engine::gate::Condition>,
    pending: Option<crate::engine::gate::Condition>,
    deadline: std::time::Duration,
    started: std::time::Instant,
    last_poll: Option<std::time::Instant>,
    /// How long to let a runtime finish getting up after it says it is there.
    settle: std::time::Duration,
    /// When the condition first became true, or `None` while it is not.
    ready_at: Option<std::time::Instant>,
    outcome: std::rc::Rc<std::cell::Cell<WaitOutcome>>,
    /// What the last press did, said where the press was.
    said: Option<(bool, String)>,
    /// Units already asked for, so a second press does not ask again while
    /// the first is still starting. A service manager would cope; a button
    /// that can be mashed into a queue of identical requests looks broken.
    started_here: Vec<String>,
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

        // Met — but not launched yet.
        //
        // **"The file is there" and "the runtime will accept a session" are
        // not the same instant.** MSFS started without XR because this closed
        // the moment WiVRn wrote its active-runtime file. A few seconds is
        // short enough that nobody minds and long enough for a runtime that
        // has just announced itself to finish getting up.
        //
        // Only after a real wait, which is the only case that reaches here: a
        // launch whose condition was already met never opens this window.
        if self.last_poll.is_some() && self.pending.is_none() {
            let since = *self.ready_at.get_or_insert(now);
            if now.duration_since(since) >= self.settle {
                self.outcome.set(WaitOutcome::Ready);
                ui.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        } else {
            // It went away again — a headset that dropped, a module unloaded.
            // The settle starts over rather than counting a wait that is no
            // longer true.
            self.ready_at = None;
        }

        if crate::signals::received().is_some() {
            self.outcome.set(WaitOutcome::Cancel);
            ui.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        let elapsed = now.duration_since(self.started);
        if elapsed >= self.deadline {
            // The deadline is not a cancellation: §11.3 says expiry launches.
            // Set explicitly, because the default is now Cancel.
            self.outcome.set(WaitOutcome::TimedOut);
            ui.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        // Esc, like the report window. The one gesture that means the same
        // thing in both.
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.outcome.set(WaitOutcome::Cancel);
            ui.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        let remaining = self.deadline.saturating_sub(elapsed).as_secs();

        // The same spacing as the other two windows. Three windows from one
        // program with three different ideas of how far apart things go reads
        // as three programs.
        presentable(ui);

        egui::CentralPanel::default().show(ui, |ui| {
            // And it scrolls, so a machine with several runtimes installed
            // cannot push `Continue anyway` off the bottom. That button is
            // the launch's escape hatch and must always be reachable.
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.add_space(8.0);
                let (title, detail) = match &self.pending {
                    Some(c) => (c.describe(), c.detail()),
                    None => (
                        "Ready — giving it a moment".to_string(),
                        "A runtime that has just said it is there is not always ready to be \
                         used yet, and a game that starts into one too early starts \
                         without it.",
                    ),
                };
                ui.heading(title);
                ui.add_space(4.0);
                ui.label(detail);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!("continuing anyway in {remaining}s"));
                });
                // What is true RIGHT NOW, under the heading that says what is
                // wanted. "No VR runtime yet" is the same sentence whether
                // nothing is running or the server is up and the headset is
                // not — and being unable to tell those apart is why somebody
                // could not say whether pressing Start had done anything.
                if let Some(c) = &self.pending {
                    ui.weak(c.progress(&self.env_snapshot));
                }
                // What would satisfy this, if anything here can.
                //
                // The gate exists because something is not ready; a gate that can
                // only say so is a gate that makes you alt-tab to fix it. The
                // commonest reason a VR launch waits is that nobody started the
                // runtime, and it is right here.
                let remedies = match &self.pending {
                    Some(c) => c.remedies(&self.env_snapshot),
                    None => Vec::new(),
                };
                if !remedies.is_empty() {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        for remedy in &remedies {
                            let asked = self.started_here.contains(&remedy.name);
                            let button = ui.add_enabled(
                                !asked,
                                egui::Button::new(format!("  Start {}  ", remedy.name)),
                            );
                            if button
                                .on_hover_text(format!(
                                    "{}\n\nthe wait ends by itself once it is up",
                                    remedy.command()
                                ))
                                .clicked()
                            {
                                self.started_here.push(remedy.name.clone());
                                let (ok, message) = crate::engine::gate::start(remedy);
                                // **What a SUCCESS still leaves to happen.**
                                // Starting a VR runtime is not the same as
                                // having one: WiVRn writes the active-runtime
                                // file when the headset connects, which is
                                // later. Reported as "the UI reacted but
                                // WiVRn didn't come up" — and it may well have
                                // started perfectly.
                                self.said = Some(match (ok, remedy.then_what()) {
                                    (true, Some(next)) => (true, next.to_string()),
                                    _ => (ok, message),
                                });
                            }
                        }
                    });
                    if let Some((ok, message)) = &self.said {
                        let colour = if *ok {
                            ui.visuals().weak_text_color()
                        } else {
                            ui.visuals().error_fg_color
                        };
                        ui.colored_label(colour, message);
                    }
                    // Said here rather than hidden behind a checkbox: this window
                    // is where somebody learns there IS a permanent answer, and
                    // the next launch is where they want it already applied.
                    //
                    // A one-off rather than a stlx setting, for the module case:
                    // no amount of design makes loading one not need a password,
                    // and being asked for one at the start of every game is worse
                    // than typing a line once. `modules-load.d` is the real answer
                    // to "I should just automate that".
                    if let Some(once) = remedies[0].permanently() {
                        ui.add_space(4.0);
                        ui.weak("so it does not happen again:");
                        ui.horizontal_wrapped(|ui| {
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                            ui.monospace(&once);
                            if ui.small_button("copy").clicked() {
                                ui.ctx().copy_text(once.clone());
                            }
                        });
                    }
                }

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button(iconic_wide(icon::PLAY, "Continue anyway")).clicked() {
                        self.outcome.set(WaitOutcome::ContinueAnyway);
                        ui.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    if ui.button(iconic_wide(icon::X, "Cancel")).clicked() {
                        self.outcome.set(WaitOutcome::Cancel);
                        ui.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    ui.weak("closing this window cancels too");
                });
            });
        });

        // Nothing here is event-driven, so ask for the next frame explicitly.
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    }
}
