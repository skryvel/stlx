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

pub(crate) struct Gate {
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

        if crate::signals::received().is_some() {
            self.outcome.set(WaitOutcome::Cancel);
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
