//! The report window: the sections, in the order they are read.

use super::*;

pub(crate) struct Inspector {
    /// The truthful snapshot. **Sections must not read this** — they read
    /// `view()`, which is the same document or its anonymised twin.
    ///
    /// Named `truth` rather than `snap` deliberately. As `snap` it read like
    /// the obvious field to use, six sections did exactly that, and anonymous
    /// mode silently did nothing for most of the report. A name that looks
    /// wrong at a call site is the cheapest guard available.
    pub(crate) truth: Snapshot,
    /// The same snapshot with home, username and library roots replaced.
    pub(crate) anon: Snapshot,
    /// Kept because the Settings section renders CONFIG, not the snapshot, so
    /// it never passed through the pre-scrubbed copy — and showed the real
    /// `/home/you/.config/stlx/config.toml` in anonymous mode.
    pub(crate) scrubber: crate::anon::Scrubber,
    /// Identity, never a view: lookup links use the real appid, and config and
    /// snapshots are filed under `key` — which is the appid for a Steam launch
    /// and something stable for anything else.
    pub(crate) appid: u64,
    pub(crate) key: String,
    /// Which of the two is on screen. Off by default: the common case is
    /// reading your own report, where `<home>` is strictly worse.
    pub(crate) anonymous: bool,
    /// Light instead of dark. Persisted, because a room does not change back
    /// between launches.
    pub(crate) light: bool,
    /// Where the report is scrolled to, so a page can be added to it.
    pub(crate) report_offset: f32,
    /// How far the next frame should scroll the report, from a paging key.
    pub(crate) scroll_by: f32,
    /// Where the next frame should scroll the report to, from the menu.
    pub(crate) scroll_to: Option<f32>,
    /// The height of the report's visible area, for what a page means.
    pub(crate) viewport_height: f32,
    /// The top edge of the report's visible area, in the same coordinates the
    /// sections record themselves in.
    ///
    /// Not the scroll offset: sections are laid out INSIDE the scroll area, so
    /// their rectangles are already shifted by it. Comparing an offset against
    /// screen positions found nothing at all, which is how this was caught.
    pub(crate) report_top: f32,
    /// Set by an action that ends the window, closed by the frame that drew
    /// it — `perform` has no `Ui`, and a viewport command needs one.
    pub(crate) closing: bool,
    /// Wrap long values, or cut them at the edge with a `…`.
    ///
    /// On by default, because a truncated path is not an answer. Off is for
    /// scanning: `STEAM_RUNTIME_LIBRARY_PATH` alone is a dozen wrapped lines,
    /// and a page where every row is one line is a different tool.
    pub(crate) wrap: bool,
    pub(crate) mode: Mode,
    pub(crate) editing: Option<Editing>,
    pub(crate) editor: crate::render::edit::Editor,
    /// Controller input, or nothing if there is none to read.
    pub(crate) pad: crate::engine::gamepad::Reader,
    /// Sections the reader has explicitly opened or shut.
    pub(crate) board: Board,

    /// Programs installed on this machine that stlx can hand off to.
    ///
    /// Read once, at construction: `PATH` does not change while a window is
    /// open, and a filesystem walk per frame for a list of six things would
    /// be work nobody asked for.
    pub(crate) helpers: Vec<crate::engine::helpers::Helper>,
    /// The graphics DLLs, once somebody has asked for them.
    ///
    /// **Read on a click, not on open.** The registry is megabytes and each
    /// DLL is several more; doing that while a game waits would make every
    /// launch pay for a question most launches are not asking. `None` is "not
    /// asked yet", which is a different thing from an empty answer — a prefix
    /// with no graphics DLLs in it is a real and interesting result.
    pub(crate) dlls: Option<Vec<crate::engine::prefix_details::Dll>>,
    /// When the launch was last worked out again, and whether one is owed.
    ///
    /// Re-resolving is the same work the launcher does before a run, and it
    /// measures at thirty milliseconds on this machine — nothing at all for a
    /// press, and far too much for a keystroke. The settings editor saves on
    /// every character typed, so the first edit of a burst is done at once and
    /// the rest are collected into one that lands when the typing stops.
    ///
    /// `None` is "never", which is what makes the first edit immediate.
    pub(crate) resolved: Option<std::time::Instant>,
    pub(crate) resolve_owed: bool,

    /// The last thing the controller asked for, shown in the header.
    ///
    /// Because "nothing happens" has two very different causes — the window
    /// never saw the device, or it saw it and focus did not move — and from a
    /// machine without a wheel there is no way to tell them apart.
    pub(crate) pad_seen: Option<String>,
    /// Configs as they were before each edit, most recent last.
    ///
    /// Cheap only because of decisions already made: config is one value we
    /// own (spec §3), edits go through a handful of functions that take
    /// `&mut Config`, and `save` already writes the whole file — so putting a
    /// value back is symmetric with saving one. The launch is recomputed from
    /// config, so an undo un-applies to the pending launch for nothing extra.
    ///
    /// Session-only. Undo that survived a restart would be a surprise, not a
    /// convenience.
    pub(crate) undo: Vec<crate::config::Config>,
    /// The result of the last edit, good or bad. Shown where the edit was
    /// made, because a silent save is indistinguishable from a broken button.
    pub(crate) notice: Option<(bool, String)>,
    /// When the notice was last SAID, as egui time, for the highlight that
    /// marks it new. `None` between being said and the next frame drawn,
    /// which is when the time is first known. See `tell`.
    pub(crate) notice_said: Option<f64>,
    pub(crate) filter: String,
    /// Mirrors what is on screen, so it can be written out on close.
    pub(crate) state: std::rc::Rc<std::cell::RefCell<crate::uistate::UiState>>,
    pub(crate) decision: std::rc::Rc<std::cell::Cell<Outcome>>,
    pub(crate) save: std::rc::Rc<std::cell::Cell<bool>>,
    pub(crate) edited: std::rc::Rc<std::cell::RefCell<Option<crate::config::Config>>>,
}

impl Inspector {
    /// Everything the window needs, with nothing yet waiting on it.
    ///
    /// Separate from `show` so the same app can be driven by something other
    /// than a compositor — a headless harness renders it to an image, which is
    /// how this window is tested and how the screenshots in the README are
    /// made. Both were previously impossible: the app only existed inside
    /// `run_native`, so the only way to see it was to look at it.
    pub(crate) fn new(
        snap: Snapshot,
        mode: Mode,
        editing: Option<Editing>,
        save: bool,
        probe: crate::engine::input::LaunchInput,
        ui_state: &crate::uistate::UiState,
    ) -> Self {
        let editor = crate::render::edit::Editor::new(
            snap.key.clone(),
            editing.as_ref().map(|e| e.path.clone()).unwrap_or_default(),
        );
        // Built once, up front. Toggling the view must not mean recomputing
        // rules mid-frame, and the cost is one clone of a document already in
        // memory.
        let scrubber = crate::anon::Scrubber::from_snapshot(&snap);
        let anon = scrubber.snapshot(&snap);
        // Before the snapshot is moved into the app: the wine that owns this
        // prefix is named in this launch's chain.
        let path_var = probe.env.get("PATH").map(String::as_str);
        let proton = snap.chain.iter().find(|l| l.role == "proton").map(|l| l.path.clone());
        let mut helpers = crate::engine::helpers::installed(path_var);
        if let Some(proton) = &proton
            && let Some(cfg) = crate::engine::helpers::winecfg(proton)
        {
            helpers.push(cfg);
        }
        // Yours last, under the ones stlx knows about: the built-in list is
        // the same on every machine and makes a stable place to look, and a
        // config that grew to fifteen entries should not push it off screen.
        if let Some(editing) = &editing {
            helpers.extend(crate::engine::helpers::user(
                &editing.config.resolve(&snap.key).tools,
                proton.as_deref(),
                path_var,
            ));
        }
        Inspector {
            appid: snap.appid,
            key: snap.key.clone(),
            truth: snap,
            anon,
            scrubber,
            anonymous: ui_state.anonymous,
            light: ui_state.light,
            closing: false,
            report_offset: 0.0,
            scroll_by: 0.0,
            scroll_to: None,
            viewport_height: 0.0,
            report_top: 0.0,
            wrap: ui_state.wrap,
            mode,
            editing,
            editor,
            notice: None,
            notice_said: None,
            // Silent if there is no controller or no permission to read one: a
            // window that will not open is worse than one needing a mouse.
            pad: crate::engine::gamepad::Reader::open(&probe),
            pad_seen: None,
            resolved: None,
            resolve_owed: false,
            dlls: None,

            helpers,
            board: Board::new(
                ui_state.collapsed.clone(),
                ui_state.pinned.clone(),
                ui_state.buttons.clone(),
            ),
            undo: Vec::new(),
            state: std::rc::Rc::new(std::cell::RefCell::new(ui_state.clone())),
            filter: ui_state.filter.clone(),
            decision: std::rc::Rc::new(std::cell::Cell::new(Outcome::Continue)),
            // Seeded from the caller's flag, so `--no-save` in launch options
            // is not quietly re-enabled by a window nobody touched.
            save: std::rc::Rc::new(std::cell::Cell::new(save)),
            edited: std::rc::Rc::new(std::cell::RefCell::new(None)),
        }
    }
}

impl eframe::App for Inspector {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
}

impl Inspector {
    /// One pass of the whole window, given somewhere to draw it.
    ///
    /// The eframe `Frame` was already unused, so nothing here needs a real
    /// window — which is what lets a harness run it.
    fn draw(&mut self, ui: &mut egui::Ui) {
        // An edit is owed a launch, and enough time has passed that it is not
        // in the middle of somebody typing. See `resolved`.
        if self.resolve_owed
            && self.resolved.is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(120))
        {
            self.resolve_owed = false;
            self.reresolve();
        }


        // Steam asked to stop. Treated exactly like Cancel: an instruction,
        // not a failure, so the game does not start.
        //
        // The repaint request is what makes this work at all. egui is
        // event-driven and this window is a static page, so with nobody
        // touching the mouse the loop can sit blocked indefinitely and the
        // flag the handler set would go unread — which looks precisely like
        // "Steam cannot stop it".
        if self.mode == Mode::Inspect {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
            if crate::signals::received().is_some() {
                self.decision.set(Outcome::Cancel);
                ui.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }

        self.gamepad(ui);
        self.escape(ui);
        self.paging(ui);

        if self.mode == Mode::Inspect {
            egui::Panel::bottom("actions").show(ui, |ui| {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label("The game is waiting.");
                    // Said out loud, because closing a window that has a
                    // Cancel button usually MEANS cancel, and here it does
                    // not. The cardinal rule decides it (spec §9): only an
                    // explicit instruction stops a launch, and a window shut
                    // by a stray Alt+F4, a compositor restart or a habit is
                    // not one. Losing a launch you asked Steam for is the
                    // worse mistake of the two, and it is the one you cannot
                    // undo from here — continuing, you just quit the game.
                    ui.weak("Closing this window continues; Esc cancels.");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // **`Run`, not `Continue`.** Continue is what you
                        // press to get past something; this starts the game,
                        // which is the thing everybody came here to do, and
                        // beside `Continue and watch` it read as the same
                        // sentence twice.
                        //
                        // A promise made by a button in the report is kept by
                        // the button that ends the window: something waiting
                        // to be closed with the game means the game is
                        // watched, whichever of these was pressed.
                        let owed = self.owes_a_closing();
                        if ui.button(iconic_wide(icon::X, "Cancel")).clicked() {
                            self.decision.set(Outcome::Cancel);
                            ui.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        // **Three answers, and they stay three.**
                        //
                        // An earlier version collapsed the first two whenever
                        // something was owed a closing, on the grounds that
                        // they then did the same thing. They do — but hiding
                        // the choice is not the same as explaining it, and the
                        // shape somebody wants here is fixed: run and go, run
                        // and stay, run without any of this. So all three are
                        // always there, and the one whose promise cannot be
                        // kept says which promise that is.
                        //
                        // The flag made watching unreachable unless you
                        // already knew it existed — and the thing it enables
                        // is offered in the report, which is where somebody
                        // finds out they want it.
                        if ui
                            .button(iconic_wide(icon::EYE, "Run and watch"))
                            .on_hover_text(
                                "start the game and stay open beside it: what it is doing, \
                                 what it is saying, and a way back here",
                            )
                            .clicked()
                        {
                            self.decision.set(Outcome::Watch);
                            ui.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        let run = ui.button(iconic_wide(icon::PLAY, "Run"));
                        let run = if owed {
                            // Said rather than hidden: this launch has
                            // something queued to close with the game, and
                            // nothing can close it once stlx has gone.
                            run.on_hover_text(
                                "start the game; stlx gets out of the way — so the tools \
                                 this launch asked to open with the game will not be \
                                 opened, since nothing would be left to close them",
                            )
                        } else {
                            run.on_hover_text("start the game; stlx gets out of the way")
                        };
                        if run.clicked() {
                            self.decision.set(Outcome::Continue);
                            ui.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        // **The launch Steam asked for**, with none of this
                        // applied. The answer to "is it my settings or the
                        // game", which is otherwise an evening of commenting
                        // lines out of a config file — and the one comparison
                        // a tool that changes launches owes anybody.
                        //
                        // "Run original", not "Run as Steam would": it is the
                        // command the Commands section calls `original`, and
                        // the shorter name was asked for.
                        if self.editing.is_some()
                            && ui
                                .button(iconic_wide(icon::STEAM_LOGO, "Run original"))
                                .on_hover_text(
                                    "bypass stlx: the original command and environment, \
                                     with nothing stlx does applied — no variables, no \
                                     wrappers, no swapped Proton",
                                )
                                .clicked()
                        {
                            self.decision.set(Outcome::Original);
                            ui.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                });
                ui.add_space(6.0);
            });
        }

        // Above the scroll area, so it stays put.
        //
        // The filter is what you reach for BECAUSE the report is long, and it
        // used to scroll away exactly when it became useful — having to go
        // back to the top to narrow what you are reading is the opposite of
        // what a filter is for. The notice rides along for the same reason it
        // was put beside the edit: a `saved` that appears off-screen is
        // indistinguishable from a button that did nothing.
        let mut act = None;
        egui::Panel::top("header").show(ui, |ui| act = self.top(ui));

        egui::CentralPanel::default().show(ui, |ui| {
            // `auto_shrink` defaults to true on BOTH axes, so the scroll area
            // took the width of its widest row and left the rest of a
            // maximised window empty — with the scrollbar drawn at the
            // content's edge rather than the window's, which is what it looked
            // like from the outside.
            let scroll = std::mem::take(&mut self.scroll_by);
            let jump = self.scroll_to.take();
            let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
            if let Some(to) = jump {
                area = area.vertical_scroll_offset(to.max(0.0));
            } else if scroll != 0.0 {
                area = area.vertical_scroll_offset((self.report_offset + scroll).max(0.0));
            }
            let out = area.show(ui, |ui| self.body(ui));
            self.report_offset = out.state.offset.y;
            self.viewport_height = out.inner_rect.height();
            if let Some(a) = out.inner {
                act = Some(a);
            }
            self.report_top = out.inner_rect.min.y;
        });

        // One place performs, wherever the request came from. Two would be two
        // things to keep in step, and the copy notice would only appear for
        // half of them.
        if let Some(act) = act {
            if let Act::Copy(text) = &act {
                ui.ctx().copy_text(text.clone());
                self.tell((true, "copied".to_string()));
            }
            self.perform(act);
            if self.closing {
                ui.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

impl Inspector {
    /// The truthful and the displayed halves of one list, in step.
    ///
    /// `anon` is a clone of `truth`, so the two are the same length and order
    /// by construction. A section builds each row from both: the display from
    /// the view, the value from the truth.
    fn pairs<'a, T: 'a>(
        &'a self,
        f: impl Fn(&'a Snapshot) -> &'a Vec<T>,
    ) -> impl Iterator<Item = (&'a T, &'a T)> {
        f(&self.truth).iter().zip(f(self.view()).iter())
    }

    /// Text on its way to the screen, scrubbed if the view is.
    ///
    /// Say something in the notice row, and mark it NEW.
    ///
    /// Every notice goes through here so it can be timed. A notice stays until
    /// the next one replaces it, so pressing `copy` twice put the same "copied"
    /// in the same place — and the second press looked exactly like nothing
    /// happening. The row now flashes each notice in; see where it is drawn.
    pub(crate) fn tell(&mut self, notice: (bool, String)) {
        self.notice = Some(notice);
        self.notice_said = None;
    }

    /// For the things that are NOT rows: notices, labels built from truthful
    /// values. The rows themselves come from the anonymised snapshot already.
    fn view_text(&self, text: &str) -> String {
        if self.anonymous {
            self.scrubber.text(text)
        } else {
            text.to_string()
        }
    }

    /// The programs that do the jobs stlx does not, if they are installed.
    ///
    /// **Each one ends the launch first, and the label says so.** A tool that
    /// writes into a prefix while a game boots out of it is the state worth
    /// avoiding, and a button that quietly cancelled a launch to open
    /// something would be the surprise that gets a launch-path tool deleted.
    /// With nothing waiting — `stlx last --gui` — there is no launch to stop
    /// and the wording drops it.
    fn helpers(&mut self, ui: &mut egui::Ui) -> Option<Act> {
        if self.helpers.is_empty() {
            return None;
        }
        let waiting = self.mode == Mode::Inspect;
        let mut act = None;
        // Shut by default: this is a place to go when something is wrong, not
        // part of reading a launch.
        section_open(ui, "Tools", false, &self.board, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            grid(ui, "helpers", 2, |ui| {
                for helper in &self.helpers {
                    // The NAME, not the path. Two `.exe` tools both run
                    // through the same wine, so a path identifies neither of
                    // them — and the arguments looked up by it belonged to
                    // whichever was listed first.
                    let name = helper.name.clone();
                    let program = helper.path.display().to_string();
                    ui.horizontal(|ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        if ui
                            .button(format!("open {}", helper.name))
                            .on_hover_text("start it; the launch carries on")
                            .clicked()
                        {
                            act = Some(Act::Helper(name.clone(), When::Alongside));
                        }
                        // Only where something will outlive the game to do
                        // the closing. Offered greyed rather than hidden, so
                        // the reason is visible rather than the option being
                        // mysteriously absent on one machine.
                        if waiting && helper.with_game {
                            // Never disabled. It was greyed unless the launch
                            // was already being watched, which put the
                            // requirement before the intention: you had to
                            // know about a flag to reach the button that
                            // explains what the flag is for. Pressing it now
                            // asks for the watching, and says so.
                            // A toggle, drawn as one. It was a button whose
                            // LABEL flipped, which shows the next action and
                            // hides the current state — you could not tell
                            // whether it was on without pressing it. Same
                            // highlight the scope selector uses, for the same
                            // reason.
                            let queued = self.opens_with_game(&program);
                            if ui
                                .selectable_label(queued, "with the game")
                                .on_hover_text(if queued {
                                    "opens when the game starts and closes when it exits — \
                                     press to stop that"
                                } else {
                                    "open it WHEN the game starts, and close it when the game \
                                     exits; the launch will be watched so that it can be"
                                })
                                .clicked()
                            {
                                act = Some(Act::Helper(name.clone(), When::WithGame));
                            }
                        }
                        // Parallel with "with the game", because they are
                        // the two halves of one question. It read "stop and
                        // open", which describes the mechanism rather than
                        // the choice — and beside a toggle saying WHEN
                        // something opens, the odd one out was the wording.
                        if waiting
                            && ui
                                .button("instead of the game")
                                .on_hover_text("opens it, and this game will NOT start")
                                .clicked()
                        {
                            act = Some(Act::Helper(name.clone(), When::Instead));
                        }
                    });
                    ui.weak(&helper.what);
                    ui.end_row();
                }
            });
        });
        act
    }

    /// Is this program set to open with the game, at any scope?
    fn opens_with_game(&self, program: &str) -> bool {
        self.editing.as_ref().is_some_and(|e| {
            e.config
                .resolve(&self.key)
                .with_game
                .is_some_and(|r| r.value.iter().any(|p| p == program))
        })
    }

    /// Does this launch owe something a closing? Then it has to be watched,
    /// whichever button ends the window.
    fn owes_a_closing(&self) -> bool {
        self.editing
            .as_ref()
            .is_some_and(|e| e.config.resolve(&self.key).with_game.is_some())
    }

    /// What is on screen: the truth, or the version safe to paste.
    fn view(&self) -> &Snapshot {
        if self.anonymous { &self.anon } else { &self.truth }
    }

    /// Space pages down, shift and space pages up.
    ///
    /// **Only when nothing has the keyboard.** Space activates whatever is
    /// focused — that is how a row opens its menu — so taking it
    /// unconditionally would break the thing it is meant to sit beside. With
    /// no focus there is nothing to activate and the browser meaning is the
    /// obvious one.
    ///
    /// Done by moving the scroll area rather than by sending keys, because
    /// egui's own Page keys act on the focused widget too.
    fn paging(&mut self, ui: &mut egui::Ui) {
        if ui.ctx().memory(|m| m.focused()).is_some() {
            return;
        }
        let (down, up) = ui.input(|i| {
            (
                i.key_pressed(egui::Key::Space) && !i.modifiers.shift,
                (i.key_pressed(egui::Key::Space) && i.modifiers.shift)
                    || i.key_pressed(egui::Key::Backspace),
            )
        });
        if !down && !up {
            return;
        }
        // A page, less a couple of lines, so the row you were reading is
        // still on screen to tell you where you are.
        let page = (self.viewport_height - 60.0).max(80.0);
        self.scroll_by = if down { page } else { -page };
    }

    /// Turn what the controller asked for into the keys this window already
    /// understands.
    ///
    /// Translated rather than handled separately: focus, activation and
    /// cancelling already work from the keyboard, and a second implementation
    /// of them would be a second thing to keep in step. The controller becomes
    /// another way of pressing Tab.
    fn gamepad(&mut self, ui: &mut egui::Ui) {
        use crate::engine::gamepad::Nudge;

        if self.pad.is_empty() {
            return;
        }
        // Nothing here is event-driven, so ask for the next frame or a quiet
        // window would never notice the stick move.
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));

        for nudge in self.pad.poll() {
            self.pad_seen = Some(format!("{nudge:?}").to_lowercase());

            // Nothing focused yet means directional movement has no origin to
            // move FROM, and egui quite reasonably does nothing — so the first
            // press has to establish focus rather than try to move it. This is
            // the likeliest reason a d-pad appeared dead: every press was the
            // first press.
            let nothing_focused = ui.ctx().memory(|m| m.focused().is_none());

            let direction = match nudge {
                _ if nothing_focused => egui::FocusDirection::Next,
                // Vertical uses tab ORDER, not geometry. Directional focus is
                // spatial: it needs a widget actually above or below, and in a
                // grid of wrapped values it finds nothing often enough to feel
                // broken. Tab order always has a next.
                Nudge::Down => egui::FocusDirection::Next,
                Nudge::Up => egui::FocusDirection::Previous,
                // Horizontal stays spatial, which is the point of it: it
                // reaches the controls BESIDE a row rather than walking
                // through everything in between.
                Nudge::Left => egui::FocusDirection::Left,
                Nudge::Right => egui::FocusDirection::Right,
                Nudge::Activate => {
                    // Activation IS event-driven: a focused widget checks for
                    // Enter when it is interacted with, later in this same
                    // frame, so pushing it here is read in time.
                    ui.ctx().input_mut(|i| {
                        i.events.push(egui::Event::Key {
                            key: egui::Key::Enter,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        })
                    });
                    continue;
                }
            };
            // `move_focus` directly, NOT an injected Tab: egui resolves focus
            // at the START of a pass, so an event pushed mid-frame is too late.
            ui.ctx().memory_mut(|m| m.move_focus(direction));
        }
    }

    /// Escape closes the window, and in `inspect` mode that means cancelling.
    ///
    /// Two guards, both necessary. **Nothing may have keyboard focus** — Esc
    /// is what you press to back out of a text field, and it must not kill a
    /// launch because someone changed their mind about a filter. And **no
    /// popup may be open**, or dismissing a menu would take the window with
    /// it.
    ///
    /// This is a deliberate exception to "closing the window is not
    /// cancelling": a keypress with no other meaning on screen is an
    /// instruction, where a click on the title bar's X is an ambiguity.
    fn escape(&mut self, ui: &mut egui::Ui) {
        let pressed = ui.ctx().input(|i| i.key_pressed(egui::Key::Escape));
        if !pressed {
            return;
        }
        // A popup owns Escape while it is open: dismissing a menu must not
        // take the window with it.
        if egui::Popup::is_any_open(ui.ctx()) {
            return;
        }

        // **Something focused gets ONE Escape, and then it is ours.**
        //
        // The guard used to be "focused or popup: do nothing", which meant
        // that after clicking any row — which focuses it — Escape silently
        // stopped working, and the next thing anybody does is close the
        // window, which continues. Reported as Escape continuing the run.
        //
        // Doing nothing is the worst of the three options: a key that works
        // sometimes teaches nobody anything. So the first press backs out of
        // whatever has the keyboard, which is what Escape means everywhere,
        // and a second one cancels.
        if let Some(focused) = ui.ctx().memory(|m| m.focused()) {
            ui.ctx().memory_mut(|m| m.surrender_focus(focused));
            return;
        }

        if self.mode == Mode::Inspect {
            self.decision.set(Outcome::Cancel);
        }
        ui.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// The rows kept as buttons: the few things done every time.
    ///
    /// Made of rows the report drew LAST frame, because a row exists only
    /// while its section is drawing it and this is above the report. The cost
    /// is that a button appears one frame after the row it is made of, which
    /// nobody can see; the alternative is every section building its rows
    /// twice, once to be drawn and once to be found.
    ///
    /// A button whose row is not in THIS launch does not appear at all. That
    /// is the honest behaviour rather than a disabled button: `open the proton
    /// log` means nothing for a game that is not logging, and a greyed row of
    /// them would be a list of things you cannot do.
    fn buttons(&mut self, ui: &mut egui::Ui) -> Option<Act> {
        let seen = self.board.take_seen();
        if seen.is_empty() || self.board.buttons().is_empty() {
            return None;
        }

        let mut act = None;
        let mut drew = false;
        // Collapsible, like every other block that takes room at the top. A
        // strip that grows with use and cannot be folded away is a strip that
        // eventually costs more than it saves — and this one is above the
        // report, so it spends the space the report wants.
        section_open(ui, "Buttons", true, &self.board, |ui| {
            ui.horizontal_wrapped(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            for want in self.board.buttons() {
                let Some(row) = seen
                    .iter()
                    .find(|r| r.section == want.section && r.label == want.label)
                else {
                    continue;
                };
                let Some((cmd, label)) = button_action(row) else { continue };
                drew = true;
                let button = egui::Button::new(format!("{}: {label}", row.label))
                    .min_size(egui::vec2(0.0, 30.0));
                // What it will reach, when it reaches outside this window.
                // `openvr: open documentation` is a button that will not say
                // which page until you have already pressed it, and the URL
                // cannot go in the label without making the button unreadable.
                let target = (cmd.act)(row)
                    .as_ref()
                    .and_then(|a| reaches(a, &self.board))
                    .map(|t| format!("\n{t}"))
                    .unwrap_or_default();
                let response = ui.add(button).on_hover_text(format!(
                    "{}{target}\n\nright click to remove",
                    row.display
                ));
                if response.clicked() {
                    act = (cmd.act)(row);
                }
                // Removable from here, not only from the row it came from.
                // The row may be inside a section you never open — which is
                // the whole reason it is a button — so leaving the strip
                // without a way out made it a one-way door.
                egui::Popup::context_menu(&response)
                    .id(egui::Id::new(("button", &want.section, &want.label)))
                    .show(|ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        if ui.button("remove this button").clicked() {
                            act = Some(Act::Button(want.section.clone(), want.label.clone()));
                        }
                    });
            }
            });
        });
        if drew {
            ui.add_space(2.0);
        }
        act
    }

    /// The part that does not scroll: who this is, the controls, the filter.
    fn top(&mut self, ui: &mut egui::Ui) -> Option<Act> {
        // `screen_rect` is the area egui is drawing into, which is the window's
        // inner size — and unlike `inner_rect` it is available on Wayland.
        //
        // In POINTS, though, which zoom divides: at 1.2 a 1000-wide window
        // reports 833. The window manager was asked for the size in the units
        // it uses, and eframe builds the window before this app exists, so it
        // multiplies by a zoom that is still 1.0. Storing the points would
        // therefore shrink the window by the zoom factor on every launch,
        // compounding. Multiply back, and what is saved is the size the window
        // actually is — the same number an older file already holds, since
        // before this the factor was always 1.
        let zoom = ui.ctx().zoom_factor();
        let size = ui.ctx().viewport_rect().size() * zoom;
        *self.state.borrow_mut() = crate::uistate::UiState {
            filter: self.filter.clone(),
            anonymous: self.anonymous,
            wrap: self.wrap,
            size: (size.x > 1.0 && size.y > 1.0).then_some((size.x, size.y)),
            // Read back off the context, not tracked in a field: Ctrl+= and
            // Ctrl+- change it without going through our buttons, and a field
            // would remember the wrong number for exactly those readers.
            zoom,
            light: self.light,
            pinned: self.board.pin(),
            buttons: self.board.buttons(),
            collapsed: self.board.snapshot(),
        };

        // Set once per frame, before anything reads it.
        self.board.filtering.set(!self.filter.is_empty());
        presentable(ui);
        *self.board.scrub.borrow_mut() =
            self.anonymous.then(|| self.scrubber.clone());

        // Applied every frame rather than on the change: egui's theme is
        // context state, and setting it only when the checkbox moves would
        // lose it to anything that resets the style.
        ui.ctx().set_theme(if self.light {
            egui::ThemePreference::Light
        } else {
            egui::ThemePreference::Dark
        });

        // Everything up here is a control, never a value, and a control that
        // wraps folds `keep this snapshot` into a column of letters — which is
        // what happened to `remove`. The wrap toggle governs the report below,
        // not the buttons that set it.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);

        let act = self.header(ui);

        let mut undo = false;
        // The notice and the undo share the filter's row, which had the whole
        // right half of the window empty while the controls above had the
        // whole left half — two half-rows where one full one would do. Drawn
        // only when there is something to say, so the row does not sit there
        // reserving space for a message that is not there.
        if !self.undo.is_empty() || self.notice.is_some() {
            ui.horizontal_wrapped(|ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                if !self.undo.is_empty() {
                    // Scoped honestly: Open and Run have already happened
                    // outside this process and cannot be taken back, so this
                    // says what it covers rather than promising a general undo.
                    undo = ui
                        .button("undo last settings change")
                        .on_hover_text(
                            "settings only — copying, opening and running are not undone",
                        )
                        .clicked();
                }
                if let Some((ok, message)) = &self.notice {
                    let settled = if *ok {
                        ui.visuals().weak_text_color()
                    } else {
                        ui.visuals().error_fg_color
                    };
                    // **Said in the strong colour, then settling.** Over most
                    // of a second, so it is seen: a change that only lasts a
                    // frame or two is one somebody looking at the button they
                    // just pressed will miss. Stamped on the first frame after
                    // `tell`, since that is when the time is first known.
                    let now = ui.input(|i| i.time);
                    let said = *self.notice_said.get_or_insert(now);
                    let t = ((now - said) / 0.8).clamp(0.0, 1.0) as f32;
                    let colour = ui
                        .visuals()
                        .strong_text_color()
                        .lerp_to_gamma(settled, egui::emath::easing::cubic_in(t));
                    if t < 1.0 {
                        // The report already repaints every frame; this is so
                        // the fade does not depend on that staying true.
                        ui.ctx().request_repaint();
                    }
                    ui.colored_label(colour, message);
                }
            });
        }
        if undo {
            self.undo();
        }

        let act = self.buttons(ui).or(act);

        // The heading of wherever you are, kept where you can see it. The
        // report is long and its sections are tall, so by the time a value is
        // interesting the thing that says what KIND of value it is has
        // scrolled away.
        // Read from what the last frame recorded, THEN cleared, so this
        // frame's sections start a fresh record. Without the clearing every
        // frame added another copy of every section, for as long as the
        // window stayed open.
        // Read from what the last frame recorded, THEN cleared, so this
        // frame's sections start a fresh record. Without the clearing every
        // frame added another copy of every section, for as long as the
        // window stayed open.
        let here = self.board.section_at(self.report_top + 1.0);
        let sections = self.board.sections();
        self.board.take_spans();

        if let Some(here) = here {
            ui.horizontal(|ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                ui.weak("in");
                // A menu, not a label. Where you are is also the fastest way
                // to somewhere else: the report is long enough that scrolling
                // back to the top takes a visible amount of time, and it only
                // gets longer as sections are added.
                let response = ui.button(egui::RichText::new(&here).strong());
                egui::Popup::menu(&response)
                    .id(egui::Id::new("breadcrumb"))
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
                    .show(|ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        for (title, top) in &sections {
                            if ui.selectable_label(*title == here, title).clicked() {
                                // Recorded in screen coordinates, wanted in
                                // the scroll area's: the difference is where
                                // the report's top edge is right now.
                                self.scroll_to =
                                    Some(self.report_offset + (top - self.report_top));
                            }
                        }
                    });
            });
        }

        // The pinned section, if there is one: the same sections drawn with
        // the pass flag flipped, so exactly one of them renders here and the
        // scroll below skips it. Capped, because a pinned section that fills
        // the window would leave nothing to read beside it — the failure the
        // pin exists to avoid.
        if self.board.pin().is_some() {
            ui.separator();
            self.board.pinning.set(true);
            let cap = ui.ctx().viewport_rect().height() * 0.4;
            let pinned = egui::ScrollArea::vertical()
                .id_salt("pinned")
                .max_height(cap)
                .show(ui, |ui| self.body(ui))
                .inner;
            self.board.pinning.set(false);
            pinned.or(act)
        } else {
            act
        }
    }

    /// Everything the filter applies to, and the only part that scrolls.
    ///
    /// One loop over [`SECTIONS`], so whatever a section owes the board is
    /// owed at one call site instead of twenty. See the table for why.
    fn body(&mut self, ui: &mut egui::Ui) -> Option<Act> {
        // Set once, inherited by every label below that does not override it.
        // The alternative is threading a flag through every helper, and the
        // helpers can read it back off the style when they need to know.
        // Values only. Buttons and headers inherit this too, and a button in
        // a narrow grid cell then folds its label into a column of letters —
        // which is what happened to `remove`. Sections that place buttons set
        // it back to Extend around them.
        ui.style_mut().wrap_mode = Some(if self.wrap {
            egui::TextWrapMode::Wrap
        } else {
            egui::TextWrapMode::Truncate
        });

        let mut act = None;
        for (title, draw) in SECTIONS {
            // Each section draws in exactly one of the two passes, and the
            // guard is HERE rather than inside the sections: several of them
            // draw something outside their collapsing header — the warning
            // under a fact, the reset button under the change list — which a
            // gate inside the header would have let through into both.
            if !self.board.drawing(title) {
                continue;
            }
            let before = ui.next_widget_position().y;
            if let Some(a) = draw(self, ui) {
                act = Some(a);
            }
            let after = ui.next_widget_position().y;

            // Where the section was, for the heading that follows the scroll
            // and the menu that jumps between them.
            //
            // **Measured around the call, not inside the header.** Three
            // sections carry a live count ("Settings (0)") and so build their
            // own `CollapsingHeader`, which is how they came to be missing
            // from the record — the heading went blank inside Environment, the
            // longest section in the report and so the one you are most often
            // in. Measuring here cannot miss one, and it also catches what a
            // section draws after its header, which the old measurement cut
            // off.
            //
            // Only in the body pass, and only if it drew: the pinned pass
            // draws a section a second time in another panel, which would put
            // its title in the jump menu twice pointing at the wrong place,
            // and a section the filter emptied is not somewhere you can be.
            if !self.board.pinning.get() && after - before > 1.0 {
                self.board.spanned(title, before, after);
            }
        }
        act
    }

    fn header(&mut self, ui: &mut egui::Ui) -> Option<Act> {
        let mut act = None;
        ui.horizontal_wrapped(|ui| {
            ui.heading(self.view().game_name.as_deref().unwrap_or("(unknown game)"));
            ui.weak(format!("[{}]", self.appid));
            if self.view().is_shortcut {
                ui.weak("non-Steam shortcut");
            }
            // Both take an appid, so no name matching and no search page —
            // and a shortcut has no entry on either, so it gets no link.
            if !self.view().is_shortcut && self.appid != 0 {
                let appid = self.appid;
                for (name, url) in [
                    ("ProtonDB", format!("https://www.protondb.com/app/{appid}")),
                    // The appid endpoint redirects to the right page; the
                    // alternative is guessing a title slug.
                    (
                        "PCGamingWiki",
                        format!("https://www.pcgamingwiki.com/api/appid.php?appid={appid}"),
                    ),
                ] {
                    if let Some(a) = link_menu(ui, name, &url) {
                        act = Some(a);
                    }
                }
            }
        });
        // Its own row.
        //
        // These shared the title's row, taking whatever was left after the
        // name and the links. A right-to-left layout claims that remainder
        // whether or not it fits, so once the controls needed more than was
        // left they were drawn straight ON TOP of `PCGamingWiki` — and larger
        // text is precisely what makes them need more. A row of their own
        // cannot collide with the title.
        //
        // **Inside a `horizontal_wrapped`, which is not decoration.** A
        // right-to-left layout claims the parent's whole remaining rect, and
        // the parent here is the panel — so on its own it took the entire
        // window, centred these controls in the middle of it, and pushed the
        // filter and every section out of the window. It only ever worked
        // before because the title's row was constraining its height.
        ui.horizontal_wrapped(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Selecting across the window and pressing Ctrl+C works —
                // egui's labels are selectable — but it concatenates grid
                // cells with no separator, so `pfx` and its path arrive as one
                // word. This copies the SAME document the text report renders,
                // which is the one already built to be pasted, and honours the
                // anonymous toggle beside it.
                if let Some(a) = help_menu(ui) {
                    act = Some(a);
                }
                // Says whether the window can see a controller at all, and
                // what it last understood.
                if !self.pad.is_empty() {
                    let text = match &self.pad_seen {
                        Some(last) => format!("pad: {last}"),
                        None => "pad: connected".to_string(),
                    };
                    ui.weak(text);
                }
                if ui
                    .button(iconic(icon::COPY, "copy report"))
                    .on_hover_text("the whole report, formatted; obeys the anonymous toggle")
                    .clicked()
                {
                    act = Some(Act::Copy(crate::render::text::render(self.view())));
                }
                ui.checkbox(&mut self.anonymous, "anonymous")
                    .on_hover_text("replace your home, username and library paths, for pasting");
                ui.checkbox(&mut self.light, "light")
                .on_hover_text("for a room with daylight in it");
            ui.checkbox(&mut self.wrap, "wrap")
                    .on_hover_text("off: one line per value, cut at the edge — hover for the rest");
                text_size(ui);
                // Only in `inspect`: in `review` the snapshot already exists
                // and this window is not the thing that would write it.
                //
                // Nothing has been written yet — the snapshot is saved after
                // this window closes — so unchecking this means the file is
                // never created, rather than created and then deleted.
                if self.mode == Mode::Inspect {
                    let mut keep = self.save.get();
                    if ui
                        .checkbox(&mut keep, "keep this snapshot")
                        .on_hover_text("off: this launch leaves nothing on disk")
                        .changed()
                    {
                        self.save.set(keep);
                    }
                }

                // The filter takes what the controls left, on the same row.
                //
                // It had a row to itself with the right half of the window
                // empty, directly under a row of controls with the left half
                // empty — two half-rows where one full one does. This is the
                // egui shape for it: a right-to-left layout claims the
                // remainder, so a left-to-right layout nested INSIDE it gets
                // exactly what the controls did not use, and neither can
                // overrun the other however long the game's name is.
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.label("filter");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.filter)
                            .hint_text("paths, variables, anything")
                            .desired_width(f32::INFINITY),
                    );
                    if !self.filter.is_empty() && ui.button("clear").clicked() {
                        self.filter.clear();
                    }
                });
            });
        });
        if self.view().argv_lossy {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "command contained non-UTF-8 bytes; shown lossily",
            );
        }
        act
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
        let key = self.key.clone();
        let (changes, has_game_settings) = match &self.editing {
            Some(e) => (
                crate::engine::apply::describe(
                    &e.config.resolve(&self.key),
                    e.steam_choice.as_ref().map(|t| t.name.as_str()),
                    &e.tools,
                ),
                e.config.games.contains_key(&key),
            ),
            // No config in play: the snapshot is the only account there is,
            // and it is a complete one.
            None => (self.view().applied.clone(), false),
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
        self.checkpoint();
        if let Some(editing) = self.editing.as_mut() {
            editing.config.games.remove(key);
        }
        self.save();
    }

    /// Remember the config as it is, before something changes it.
    ///
    /// **Coalesced**, or undo is unusable: a text field fires on every
    /// keystroke, so a naive stack would need six presses to take back
    /// `mangohud`. Consecutive states that differ only from the previous
    /// push are collapsed by discarding a push identical to the last one.
    fn checkpoint(&mut self) {
        let Some(editing) = self.editing.as_ref() else { return };
        if self.undo.last() == Some(&editing.config) {
            return;
        }
        self.undo.push(editing.config.clone());
        // A depth, not a history. Enough to take back a session's mistakes
        // without holding every keystroke of one.
        if self.undo.len() > 50 {
            self.undo.remove(0);
        }
    }

    /// What changed between two configs, in one phrase.
    ///
    /// Undo said only "undone", which is the one thing you already know: you
    /// pressed it. What you want to hear is what came back.
    fn what_changed(before: &crate::config::Config, after: &crate::config::Config) -> String {
        let names = |c: &crate::config::Config| -> Vec<String> {
            let mut out: Vec<String> = c.defaults.env.keys().cloned().collect();
            for game in c.games.values() {
                out.extend(game.env.keys().cloned());
                out.extend(game.alt.keys().cloned());
            }
            out.sort();
            out.dedup();
            out
        };
        let (was, now) = (names(before), names(after));

        if let Some(gone) = was.iter().find(|k| !now.contains(k)) {
            return format!("{gone} is back");
        }
        if let Some(added) = now.iter().find(|k| !was.contains(k)) {
            return format!("{added} is gone again");
        }
        // Same variables, so something's value moved. Naming it beats
        // "settings changed", which is what the reader already knows.
        let compat = before.defaults.compat_tool != after.defaults.compat_tool
            || before.games.values().map(|g| &g.compat_tool).ne(
                after.games.values().map(|g| &g.compat_tool),
            );
        if compat {
            return "the Windows layer is back".to_string();
        }
        "a value is back".to_string()
    }

    /// Put the last remembered config back.
    fn undo(&mut self) {
        let Some(previous) = self.undo.pop() else { return };
        let said = self.editing.as_mut().map(|editing| {
            let what = Self::what_changed(&editing.config, &previous);
            editing.config = previous;
            what
        });
        self.save();
        // `save` sets a notice of its own; this replaces it with the thing
        // the reader does not already know — "undone" only repeats the button
        // they just pressed.
        if let Some((true, message)) = &mut self.notice {
            *message = match said {
                Some(what) => format!("undone — {what}"),
                None => "undone".to_string(),
            };
        }
    }

    /// Persist, and hand the config back so the caller can recompute.
    ///
    /// Both halves matter. Writing alone would mean the edit took effect at
    /// the *next* launch while this window sat in front of the launch it
    /// describes; returning it alone would mean the setting evaporated on
    /// close. Spec §3's pipeline order — `show → edit → snapshot → write →
    /// exec` — is what the second half is for.
    fn save(&mut self) {
        // Label this game's section with its name on the way out, the first
        // time there is one to give (see `Settings::name`).
        if let (Some(name), Some(editing)) = (self.truth.game_name.clone(), self.editing.as_mut())
            && let Some(settings) = editing.config.games.get_mut(&self.key)
            && settings.name.is_none()
        {
            settings.name = Some(name);
        }
        let Some(editing) = self.editing.as_ref() else { return };
        let result = crate::config::save(&editing.path, &editing.config);

        let notice = match (&result, self.mode) {
            (Ok(()), Mode::Inspect) => (true, "saved, and applied to this launch".to_string()),
            (Ok(()), Mode::Review) => (true, "saved".to_string()),
            (Err(e), _) => (false, format!("could not write {}: {e}", editing.path.display())),
        };
        let saved = result.is_ok().then(|| editing.config.clone());
        self.tell(notice);

        if let Some(config) = saved {
            *self.edited.borrow_mut() = Some(config);
            self.resolve_owed = true;
        }
    }

    /// Show the launch these settings describe, rather than the one they
    /// described when the window opened.
    ///
    /// Every section reads the snapshot, so every section was stale the
    /// moment anything was edited — the report went on listing a variable
    /// after it was set aside, in the Environment section and again in the VR
    /// section's mirror of it. One recompute fixes all of them, including the
    /// sections nobody has thought about yet, which is the reason it is done
    /// here rather than row by row.
    ///
    /// Nothing here may touch the launch: this is the same resolve the
    /// launcher will do again for itself after the window closes, run early so
    /// there is something truthful on screen (spec §9).
    fn reresolve(&mut self) {
        let Some(snap) =
            self.editing.as_ref().and_then(|e| e.resolve.as_ref().map(|resolve| resolve(&e.config)))
        else {
            return;
        };
        // Both, together. A view built from a stale truth is exactly the
        // anonymising bug the split exists to prevent, and the rules
        // themselves can move: a different Proton is a different set of paths
        // to scrub.
        self.scrubber = crate::anon::Scrubber::from_snapshot(&snap);
        self.anon = self.scrubber.snapshot(&snap);
        self.truth = snap;
        self.resolved = Some(std::time::Instant::now());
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

        // Policy lives in the engine; this only draws it.
        let all: Vec<crate::engine::compat_tools::CompatTool> =
            offered.iter().map(|(t, _)| (*t).clone()).collect();
        let families = crate::engine::compat_tools::rolling_choices(&all);

        // "Steam's choice" names something you otherwise cannot see, and
        // silently getting Proton 5.0 is exactly the surprise this exists to
        // prevent. So it says which one.
        let steams = match &editing.steam_choice {
            Some(t) => format!("Steam's choice — {}", t.display_name),
            None => "Steam's choice".to_string(),
        };

        let key = self.key.clone();
        let current: Option<String> = editing
            .config
            .games
            .get(&key)
            .and_then(|g| g.compat_tool.clone())
            .or_else(|| editing.config.defaults.compat_tool.clone());

        let label = current
            .as_deref()
            .map(|name| {
                families
                    .iter()
                    .find(|r| r.rule == name)
                    .map(|r| r.display.clone())
                    .or_else(|| {
                        usable
                            .iter()
                            .find(|(n, _, _)| n == name)
                            .map(|(_, d, _)| d.clone())
                    })
                    // Configured but not installed. Saying so beats silently
                    // showing Steam's choice as though nothing were set.
                    .unwrap_or_else(|| format!("{name} — not installed"))
            })
            .unwrap_or_else(|| steams.clone());

        if !matches(&self.filter, &["windows layer", "proton", &label]) {
            return;
        }

        let mut picked: Option<Option<String>> = None;
        section(ui, "Windows layer", &self.board, |ui| {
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
                        for rolling in &families {
                            let selected = current.as_deref() == Some(rolling.rule.as_str());
                            if ui.selectable_label(selected, &rolling.display).clicked() {
                                picked = Some(Some(rolling.rule.clone()));
                            }
                        }
                        if !families.is_empty() {
                            ui.separator();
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
        self.checkpoint();
        if let Some(editing) = self.editing.as_mut() {
            // Per game, always. A default Proton for every title is a thing
            // somebody might want and a thing nobody would expect from a
            // dropdown sitting under one game's name.
            editing.config.games.entry(key.to_string()).or_default().compat_tool = choice;
        }
        self.save();
    }

    fn perform(&mut self, act: Act) {
        match act {
            Act::Copy(_) => {}
            // Not a config edit and not undoable: a button is where you keep
            // something, in the same class as which sections you left open.
            Act::Button(section, label) => {
                self.board.toggle_button(&section, &label);
                self.tell((
                    true,
                    if self.board.is_button(&section, &label) {
                        format!("{label} is now a button")
                    } else {
                        format!("{label} is no longer a button")
                    },
                ));
            }
            Act::ReadDlls => {
                // The truthful path, never the view's: an anonymised report
                // reads `<root1>/…`, which is not a directory anywhere.
                let found = self
                    .truth
                    .prefix
                    .as_ref()
                    .filter(|p| p.exists)
                    .map(|p| {
                        crate::engine::prefix_details::graphics(std::path::Path::new(&p.pfx_path))
                    })
                    .unwrap_or_default();
                self.tell((
                    true,
                    match found.len() {
                        0 => "no graphics DLLs in this prefix".to_string(),
                        n => format!("read {n} graphics DLLs"),
                    },
                ));
                self.dlls = Some(found);
            }
            Act::Swap(key, scope) => {
                self.checkpoint();
                if let Some(editing) = self.editing.as_mut() {
                    let now = crate::render::edit::swap_env(
                        &mut editing.config,
                        &self.key,
                        scope,
                        &key,
                    );
                    self.tell((
                        true,
                        match now {
                            crate::render::edit::Swapped::Now(Some(v)) => {
                                format!("{key} is now {v}")
                            }
                            crate::render::edit::Swapped::Now(None) => {
                                format!("{key} set aside; it applies to nothing")
                            }
                            crate::render::edit::Swapped::Nothing => {
                                format!("nothing set aside for {key}")
                            }
                        },
                    ));
                }
                self.save();
            }
            Act::Unset(key, scope) => {
                self.checkpoint();
                if let Some(editing) = self.editing.as_mut() {
                    crate::render::edit::unset_env(
                        &mut editing.config,
                        &self.key,
                        scope,
                        &key,
                    );
                }
                self.save();
            }
            Act::Promote(key, value) => {
                self.checkpoint();
                let scope = self.editor.scope;
                if let Some(editing) = self.editing.as_mut() {
                    crate::render::edit::set_env(
                        &mut editing.config,
                        &self.key,
                        scope,
                        &key,
                        &value,
                    );
                }
                self.save();
            }
            Act::Wrap(program) => {
                self.checkpoint();
                let scope = self.editor.scope;
                let mut now_on = false;
                if let Some(editing) = self.editing.as_mut() {
                    now_on = crate::render::edit::toggle_wrapper(
                        &mut editing.config,
                        &self.key,
                        scope,
                        &program,
                    );
                }
                self.save();
                // The direction, not the button: pressing something called
                // "run this through gamemoderun" and reading "saved" leaves
                // you checking whether it went on or off.
                self.tell((
                    true,
                    if now_on {
                        format!("this launch now runs through {program} — from the NEXT launch")
                    } else {
                        format!("{program} removed from this launch")
                    },
                ));
            }
            Act::Open(target) => {
                // Scrubbed on the way to the notice, never on the way to
                // xdg-open: `<home>/…` is not a path anything can open, and a
                // real one on screen is the anonymising not working.
                let (ok, message) = open_externally(&target);
                self.tell((ok, self.view_text(&message)));
            }
            Act::Create(path, example) => {
                let (ok, message) = create_and_open(&path, example.as_deref());
                self.tell((ok, self.view_text(&message)));
            }
            // Deliberately not offered while a game is waiting: `%command%` is
            // already about to start this title, and a second copy launched
            // from the window that is holding the first is a footgun with no
            // upside. In `review` there is nothing waiting.
            // The one action that stops a launch on purpose, and it is
            // allowed for the same reason Cancel is: the cardinal rule
            // forbids a FAILURE stopping a launch, never an instruction. The
            // button says "stop and open", so it is an instruction.
            //
            // The launch ends BEFORE the program starts, which is the whole
            // point — winetricks writing into a prefix that a game is booting
            // out of is the state this avoids.
            Act::Helper(name, when) => {
                let Some(helper) = self.helpers.iter().find(|h| h.name == name).cloned() else {
                    return;
                };
                let program = helper.path.display().to_string();
                // `{wine}` and friends filled in from this launch, before
                // anything is decided: a button that cannot be filled in is
                // refused with the reason, and the launch is left as it was.
                let ctx = self.tool_context();
                let filled = helper
                    .args
                    .iter()
                    .map(|a| crate::engine::helpers::expand(a, &ctx))
                    .collect::<Result<Vec<String>, String>>()
                    .and_then(|args| {
                        helper
                            .env
                            .iter()
                            .map(|(k, v)| crate::engine::helpers::expand(v, &ctx).map(|v| (k.clone(), v)))
                            .collect::<Result<Vec<(String, String)>, String>>()
                            .map(|env| (args, env))
                    });
                let (args, own_env) = match filled {
                    Ok(filled) => filled,
                    Err(why) => {
                        self.tell((false, format!("{name} was not started: {why}")));
                        return;
                    }
                };
                if when == When::Instead {
                    self.decision.set(Outcome::Cancel);
                }
                // The launch's context for every tool, so a script can find
                // the prefix and the wine without hunting for them: the
                // standard variables first, then STLX_* (see `PLACES`), then
                // the tool's own, which win.
                let mut context: Vec<(String, String)> = Vec::new();
                if let Some(p) = self.truth.prefix.as_ref().filter(|p| p.exists) {
                    context.push(("WINEPREFIX".into(), p.pfx_path.clone()));
                    context.push(("STEAM_COMPAT_DATA_PATH".into(), p.compat_data_path.clone()));
                }
                for (place, _, var) in crate::engine::helpers::PLACES {
                    if let Some((_, Some(value))) = ctx.iter().find(|(n, _)| n == place) {
                        context.push((var.to_string(), value.clone()));
                    }
                }
                context.extend(own_env);
                let envs: Vec<(&str, String)> =
                    context.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();

                let (ok, message) = match when {
                    // NOT started now. "With the game" means when the game
                    // starts — pressing it while still reading the report
                    // opened a wheel tool over the top of the report, which
                    // is the opposite of what it says.
                    // A setting, not a decision for this launch: a wheel panel
                    // belongs with a racing game every time, and being asked
                    // again on the next launch is the thing buttons exist to
                    // stop. Undo covers it for free, because config is one
                    // value we own.
                    When::WithGame => {
                        self.checkpoint();
                        let scope = self.editor.scope;
                        let added = self.editing.as_mut().map(|editing| {
                            crate::render::edit::toggle_with_game(
                                &mut editing.config,
                                &self.key,
                                scope,
                                &program,
                            )
                        });
                        self.save();
                        match added {
                            Some(true) => (
                                true,
                                format!(
                                    "{program} will open with the game, for {} — so this \
                                     launch will be watched",
                                    scope.label()
                                ),
                            ),
                            Some(false) => {
                                (true, format!("{program} will no longer open with the game"))
                            }
                            None => (false, "no settings file to remember that in".to_string()),
                        }
                    }
                    When::Alongside | When::Instead => {
                        let args: Vec<&str> = args.iter().map(String::as_str).collect();
                        start_outside(&program, &args, &envs)
                    }
                };

                self.tell((ok, message));
                if !ok {
                    // Nothing is cancelled by something that did not happen.
                    self.decision.set(Outcome::Continue);
                } else {
                    self.closing = when == When::Instead;
                }
            }
            Act::Run(command) => {
                if self.mode == Mode::Review {
                    self.tell(run_detached(&command));
                }
            }
            // Config, like a wrapper: undoable, scoped, and recomputed into
            // the pending launch. Taken off where it was put; put on for this
            // game, which is what the row says.
            Act::Hide(id, from) => {
                self.checkpoint();
                let scope = from.unwrap_or(edit::Scope::Game);
                let mut now_on = false;
                if let Some(editing) = self.editing.as_mut() {
                    now_on = edit::toggle_hidden(&mut editing.config, &self.key, scope, &id);
                }
                self.save();
                self.tell((
                    true,
                    match (now_on, scope) {
                        (true, _) => format!("{id} is hidden from this game"),
                        (false, edit::Scope::Game) => format!("this game sees {id} again"),
                        (false, edit::Scope::Default) => format!("games see {id} again"),
                    },
                ));
            }
        }
    }

    /// stlx's own settings, editable.
    fn settings(&mut self, ui: &mut egui::Ui) {
        // Taken out and put back: the editor needs `&mut Config` while the
        // window needs `&mut self` for the save that follows.
        // Checkpointed BEFORE the editor runs, so the remembered state is the
        // one before this frame's edit. Pushing afterwards would remember the
        // change itself and undo would do nothing.
        self.checkpoint();

        let Some(mut editing) = self.editing.take() else { return };
        let scrub = self.anonymous.then_some(&self.scrubber);
        let changed =
            self.editor.show(ui, &mut editing.config, &self.filter, scrub, &self.board);
        self.editing = Some(editing);

        if changed {
            self.save();
        } else {
            // Nothing happened, so the checkpoint above is noise. Dropping it
            // keeps one press of undo equal to one edit.
            self.undo.pop();
        }
    }

    /// What a tool's `{names}` stand for in this launch (see
    /// `engine::helpers::PLACES`), from the truth, never the scrubbed view:
    /// these are handed to a program, which needs the real paths.
    pub(crate) fn tool_context(&self) -> Vec<(&'static str, Option<String>)> {
        let link = |role: &str| self.truth.chain.iter().find(|l| l.role == role).map(|l| l.path.clone());
        let proton = link("proton");
        let game = link("game");
        let parent = |p: &str| std::path::Path::new(p).parent().map(|d| d.display().to_string());
        let prefix = self.truth.prefix.as_ref().filter(|p| p.exists);
        vec![
            ("appid", (self.appid != 0).then(|| self.appid.to_string())),
            ("compat_data", prefix.map(|p| p.compat_data_path.clone())),
            ("prefix", prefix.map(|p| p.pfx_path.clone())),
            (
                "wine",
                proton
                    .as_deref()
                    .and_then(crate::engine::helpers::wine_of)
                    .map(|w| w.display().to_string()),
            ),
            ("proton", proton.as_deref().and_then(parent)),
            ("game_dir", game.as_deref().and_then(parent)),
            ("game_exe", game),
        ]
    }

    /// One section for the speed settings: what the machine is set to now,
    /// the CPUs the game is kept on, and what everything was when the launch
    /// began (governor, disks, gamemode) — the last was a "Power" section of
    /// its own, further down, and the two halves read better together.
    ///
    /// Without settings to edit (a report opened read-only), no CPU line.
    fn performance(&mut self, ui: &mut egui::Ui) -> Option<Act> {
        const TITLE: &str = POWER_AND_PERFORMANCE;
        const WORDS: &[&str] =
            &["power", "performance", "cpus", "cores", "governor", "energy", "boost", "gpu", "scheduler"];
        let rows = self.fact_rows(|x| &x.power, crate::engine::power::OVERRIDES);
        let kept: Vec<&Row> = rows.iter().filter(|r| r.matches(&self.filter)).collect();
        if !self.filter.is_empty() && kept.is_empty() && !WORDS.iter().any(|w| matches(&self.filter, &[w])) {
            return None;
        }
        // Before the header, for the reason `rows_section_with` gives.
        self.board.record_all(TITLE, kept.iter().copied());

        self.checkpoint();
        let mut editing = self.editing.take();
        let mut changed = false;
        let mut act = None;
        let (editor, board) = (&mut self.editor, &self.board);
        section_open(ui, TITLE, true, board, |ui| {
            power_now(ui);
            if let Some(e) = editing.as_mut() {
                ui.add_space(4.0);
                changed = editor.cpus(ui, &mut e.config);
            }
            if !kept.is_empty() {
                ui.add_space(6.0);
                ui.weak("when the launch began");
                act = rows_grid(ui, TITLE, &kept, true, board);
            }
        });
        self.editing = editing;
        if changed {
            self.save();
        } else {
            self.undo.pop();
        }
        act
    }

    fn runtime(&self, ui: &mut egui::Ui) {
        let rt = &self.view().runtime;
        let mut rows = vec![Row::text(
            "container",
            rt.container.clone().unwrap_or_else(|| "none".to_string()),
        )];
        if let Some(shim) = &rt.container_shim {
            rows.push(Row::text("shim", shim.clone()));
        }
        rows.push(Row::text(
            "windows layer",
            match rt.windows_layer.as_deref() {
                Some(layer) => layer.to_string(),
                // Do not let an absence read as a fact: a wrapper in the chain
                // means this is unknown, not "native".
                None if self.view().chain.iter().any(|l| l.role == "wrapper") => {
                    "unknown — a wrapper chooses it later".to_string()
                }
                None => "none (native binary)".to_string(),
            },
        ));
        if rt.flatpak {
            rows.push(Row::text("flatpak", "yes"));
        }
        rows_section(ui, "Runtime", &self.filter, &rows, false, true, &self.board);
    }

    fn chain(&self, ui: &mut egui::Ui) -> Option<Act> {
        // Decide what survives before opening the section, or the heading
        // renders over nothing — which reads as a broken filter.
        let kept: Vec<(&crate::snapshot::ChainLink, &crate::snapshot::ChainLink)> = self
            .pairs(|s| &s.chain)
            .filter(|(_, l)| matches(&self.filter, &[&l.role, &l.path, &l.args.join(" ")]))
            .collect();
        if kept.is_empty() {
            return None;
        }
        // Built before the header: see `storage`. Args belong WITH the
        // command, not below its version — `proton waitforexitandrun` is one
        // thought, and splitting it across three rows made the reader
        // reassemble it.
        let rows: Vec<Row> = kept
            .iter()
            .map(|(truth, link)| {
                let mut line = link.path.clone();
                if !link.args.is_empty() {
                    line.push(' ');
                    line.push_str(&link.args.join(" "));
                }
                Row::path(&link.role, &line, &truth.path)
            })
            .collect();
        self.board.record_all("chain", &rows);

        let mut act = None;
        section(ui, "Chain", &self.board, |ui| {
            // A Grid, not horizontal+indent: a horizontal layout leaves the
            // available width unbounded so long paths never wrap, and an
            // indent gives a vertical layout that stacks each label above its
            // value. A grid is the only one of the three that gives aligned
            // columns AND wrapping.
            grid(ui, "chain", 2, |ui| {
                for (row, ((_, link), r)) in kept.iter().zip(rows.iter()).enumerate() {
                    ui.label(egui::RichText::new(&link.role).strong());
                    if let Some(a) = value_menu(ui, "chain", row, r, &self.board) {
                        act = Some(a);
                    }
                    ui.end_row();

                    if let Some(v) = &link.version {
                        label_cell(ui, "version");
                        // A menu like any other value. A build id is one of
                        // the most-pasted things here — "which Proton was
                        // this" is most of a bug report — and it was the one
                        // row you could not copy without selecting it by hand.
                        let r = Row::text("version", v);
                        if let Some(a) = value_menu(ui, "chain-version", row, &r, &self.board) {
                            act = Some(a);
                        }
                        ui.end_row();
                    }
                }
            });
        });
        act
    }

    fn prefix(&self, ui: &mut egui::Ui) -> Option<Act> {
        let rows = match (&self.truth.prefix, &self.view().prefix) {
            (Some(t), Some(p)) if p.exists => {
                let mut r = vec![Row::path("pfx", &p.pfx_path, &t.pfx_path)];
                if let Some(v) = &p.made_by {
                    r.push(Row::text("made by", v.clone()));
                }
                // Only when it differs. Saying "this launch wants the same
                // thing that built it" on every launch is noise, and the row
                // exists for the moment it is NOT the same.
                match (&p.made_by, &p.wants) {
                    (Some(made), Some(wants)) if made != wants => {
                        r.push(Row::text("this launch wants", wants.clone()));
                    }
                    (None, Some(wants)) => {
                        r.push(Row::text("this launch wants", wants.clone()));
                    }
                    _ => {}
                }
                r
            }
            (Some(t), Some(p)) => vec![
                Row::path("compatdata", &p.compat_data_path, &t.compat_data_path),
                Row::text("note", "no pfx inside — this launch has no wine prefix"),
            ],
            _ => vec![Row::text("prefix", "none")],
        };
        let mut act = rows_section(ui, "Prefix", &self.filter, &rows, true, true, &self.board);

        // Directly under the two rows it is about, before anything else this
        // section grew: read after the DLL list it made no sense, because the
        // "these two" it names were then eight rows up.
        //
        // Said plainly, because it is the difference between "this starts in
        // two seconds" and "this rebuilds the prefix first" — and, when the
        // Proton about to run is the older one, between keeping what is
        // installed in the prefix and not.
        if let Some(p) = &self.view().prefix
            && p.exists
            && let (Some(made), Some(wants)) = (&p.made_by, &p.wants)
            && made != wants
            && matches(&self.filter, &["Prefix", made, wants])
        {
            indented(ui, |ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(
                            "Proton compares these two and they differ, so it will work on the \
                             prefix before the game starts — an upgrade, or a fresh prefix if \
                             the Proton about to run is older than the one that built this. \
                             Anything installed into it by hand goes with it.",
                        )
                        .color(ui.visuals().warn_fg_color),
                    )
                    .wrap(),
                );
            });
        }
        // Offered where the prefix is, because that is what it is about, and
        // only when there is a prefix to read.
        if self.view().prefix.as_ref().is_some_and(|p| p.exists)
            && matches(&self.filter, &["Prefix", "dll", "dxvk", "vkd3d", "graphics"])
        {
            indented(ui, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                match &self.dlls {
                    None => {
                        if ui
                            .button("read the graphics DLLs")
                            .on_hover_text(
                                "which of d3d9, d3d11, dxgi and the rest are DXVK, VKD3D or \
                                 wine's own — a few megabytes to read, so only when asked",
                            )
                            .clicked()
                        {
                            act = Some(Act::ReadDlls);
                        }
                    }
                    Some(dlls) if dlls.is_empty() => {
                        ui.weak("no graphics DLLs in this prefix");
                    }
                    Some(dlls) => {
                        grid(ui, "prefix-dlls", 3, |ui| {
                            for dll in dlls {
                                label_cell(ui, &dll.name);
                                match &dll.provider {
                                    // The whole question: whose file is this.
                                    Some(p) => ui.monospace(p),
                                    None => ui.weak("not recognised"),
                                };
                                let over = dll
                                    .override_setting
                                    .as_deref()
                                    .map(|s| format!("override: {s}"))
                                    .unwrap_or_default();
                                ui.weak(format!(
                                    "{}   {over}",
                                    crate::render::size(dll.bytes)
                                ));
                                ui.end_row();
                            }
                        });
                    }
                }
            });
        }

        act
    }

    fn storage(&self, ui: &mut egui::Ui) -> Option<Act> {
        // Merged before filtering: the prefix and the game are almost always
        // on one drive, and saying so twice only makes a reader check whether
        // the two lines differ. Two rows now mean two filesystems.
        // The mount arrives as its own field, so nothing has to be split back
        // out of the formatted line: the row shows `btrfs on /mnt/games` and
        // acts on `/mnt/games`.
        let mounts: Vec<String> = crate::render::storage_rows(&self.truth.filesystems)
            .into_iter()
            .map(|r| r.mount_point)
            .collect();
        let rows: Vec<Row> = crate::render::storage_rows(&self.view().filesystems)
            .into_iter()
            .zip(mounts)
            .map(|(shown, mount)| {
                // Two reasons this line matters, and a row carries one: the
                // engine's, and the one derived from how much room is left.
                // Both are paragraphs, so they read as paragraphs.
                let concern = match (shown.concern.clone(), shown.cramped()) {
                    (Some(a), Some(b)) => Some(format!("{a}\n\n{b}")),
                    (a, b) => a.or(b),
                };
                Row::path(&shown.what, shown.where_(), mount).worrying(concern)
            })
            .collect();

        rows_section(ui, "Storage", &self.filter, &rows, true, true, &self.board)
    }

    /// Which GPU this launch gets, and whether anything is steering it.
    fn gpu(&self, ui: &mut egui::Ui) -> Option<Act> {
        let g = &self.view().graphics;
        let mut rows: Vec<Row> = g
            .cards
            .iter()
            .map(|c| {
                let name = c.name.as_deref().unwrap_or("(not in pci.ids)");
                let driver = c.driver.as_deref().unwrap_or("no driver bound");
                let id = c.pci_id.as_deref().unwrap_or("?");
                Row::text(&c.card, format!("{name}  [{driver}, {id}]"))
            })
            .collect();

        rows.extend(self.override_rows(crate::engine::gpu::OVERRIDES));
        for (truth, shown) in self.pairs(|s| &s.graphics.mesa_workarounds) {
            rows.push(Row::path("mesa", format!("this executable is named in {shown}"), truth));
        }

        // Opens when something is steering the GPU or a Mesa workaround
        // names this game — otherwise it is just which card you own.
        let notable = rows.iter().any(|r| r.label != "card1" && !r.label.starts_with("card"));
        rows_section(ui, "GPU", &self.filter, &rows, true, notable, &self.board)
    }

    fn vulkan(&self, ui: &mut egui::Ui) -> Option<Act> {
        let mut rows = vec![match (&self.view().vulkan.selected, &self.view().vulkan.selected_via) {
            (Some(sel), Some(via)) => Row::text("selected", format!("{sel}  (via {via})")),
            (Some(sel), None) => Row::text("selected", sel.clone()),
            (None, _) => Row::text("selected", "nothing (system default)"),
        }];
        for (truth, shown) in self.pairs(|s| &s.vulkan.available_icds) {
            rows.push(Row::path("available", shown, truth));
        }
        // Background unless something selected an ICD deliberately.
        let deliberate = self.view().vulkan.selected.is_some();
        rows_section(ui, "Vulkan", &self.filter, &rows, true, deliberate, &self.board)
    }

    /// What the kernel offers, and what it does not.
    fn kernel(&self, ui: &mut egui::Ui) -> Option<Act> {
        let kept: Vec<&crate::snapshot::Fact> = self
            .view()
            .kernel
            .iter()
            .filter(|f| {
                matches(&self.filter, &[&f.what, &f.detail, f.concern.as_deref().unwrap_or("")])
            })
            .collect();
        if kept.is_empty() {
            return None;
        }
        let mut act = None;
        section(ui, "Kernel", &self.board, |ui| {
            grid(ui, "kernel", 2, |ui| {
                for (row, f) in kept.iter().enumerate() {
                    label_cell(ui, &f.what);
                    let r = Row::text(&f.what, &f.detail);
                    if let Some(a) = value_menu(ui, "kernel", row, &r, &self.board) {
                        act = Some(a);
                    }
                    ui.end_row();
                    if let Some(c) = &f.concern {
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
        act
    }

    /// A section of `Fact`s plus whichever of `overrides` the launch has set.
    ///
    /// Shared by VR and Audio — and the Kernel section is the same shape,
    /// which is why `Fact` exists at all. Concerns render under the rows
    /// rather than beside them: they are sentences, and a sentence in a value
    /// column is unreadable at any width.
    /// The one renderer for a list of `Fact`, which is what four sections are.
    ///
    /// Takes a selector rather than a slice so it can read BOTH snapshots:
    /// `display` from the view, so an anonymised report stays anonymised, and
    /// `path` from the truth, so `open` reaches somewhere that exists. Handed
    /// a single slice it could only have one of the two, which is the mistake
    /// this whole `truth`/`view` split exists to prevent.
    fn facts(
        &self,
        ui: &mut egui::Ui,
        title: &str,
        which: impl Fn(&Snapshot) -> &Vec<crate::snapshot::Fact>,
        overrides: &[&str],
    ) -> Option<Act> {
        if which(self.view()).is_empty() {
            return None;
        }
        let rows = self.fact_rows(which, overrides);
        rows_section(ui, title, &self.filter, &rows, true, true, &self.board)
    }

    /// A section's facts as rows, with the variables overriding them after.
    fn fact_rows(
        &self,
        which: impl Fn(&Snapshot) -> &Vec<crate::snapshot::Fact>,
        overrides: &[&str],
    ) -> Vec<Row> {
        if which(self.view()).is_empty() {
            return Vec::new();
        }
        let mut rows: Vec<Row> = self
            .pairs(&which)
            .map(|(truth, shown)| {
                // A wrapper first: it is the only kind of offer that changes
                // the command rather than the environment, and a fact carrying
                // one carries nothing else.
                if let Some(program) = &shown.wrapper {
                    return Row::wrap(
                        &shown.what,
                        &shown.detail,
                        program,
                        self.wrapped_by(program),
                    )
                    .worrying(shown.concern.as_deref());
                }
                let row = match (&shown.offer, &truth.path) {
                    // The engine attached a variable that would change this
                    // fact, so the row IS that variable — and every command
                    // that works on a variable works here for nothing extra.
                    (Some((key, value)), _) => Row::new(
                        &shown.what,
                        &shown.detail,
                        Value::Var {
                            key: key.clone(),
                            value: value.clone(),
                            settable: Settable::Offer,
                        },
                    ),
                    // The fact is about a file, so the row can be opened. Which
                    // MangoHud config wins is only half an answer without it.
                    //
                    // Whether it is THERE is tested here rather than trusted
                    // from the fact, using the same check the commands use, so
                    // a file created since the snapshot cannot leave the row
                    // offering to create it a second time.
                    (None, Some(path)) if std::path::Path::new(path).is_file() => {
                        Row::path(&shown.what, &shown.detail, path)
                    }
                    // A place, not a thing: nothing is there, and the useful
                    // action is making it rather than opening it.
                    (None, Some(path)) => Row::place(
                        &shown.what,
                        &shown.detail,
                        path,
                        truth.example.as_ref().map(std::path::PathBuf::from),
                    ),
                    (None, None) => Row::text(&shown.what, &shown.detail),
                };
                row.worrying(shown.concern.as_deref()).documented(truth.docs.as_deref())
            })
            .collect();
        rows.extend(self.override_rows(overrides));
        rows
    }

    /// Is this launch already running through that program?
    ///
    /// From the config, which is where the answer lives. The snapshot would do
    /// now that an edit resolves the launch again — but it did not before, and
    /// a row offering to add what you have just added is the same broken-tool
    /// feeling as "Changed by stlx (0)" above a change you just made. One
    /// source is better than two that have to agree.
    fn wrapped_by(&self, program: &str) -> bool {
        self.editing.as_ref().is_some_and(|e| {
            e.config
                .resolve(&self.key)
                .wrappers
                .as_ref()
                .is_some_and(|w| w.value.iter().any(|p| p == program))
        })
    }

    /// Variables in this launch that override what a section just reported.
    ///
    /// Pulled out of the environment rather than stored twice: the answer to
    /// "is something overriding this" is buried among 170 rows otherwise. It
    /// was written twice, identically, before there was one of it.
    fn override_rows(&self, keys: &[&str]) -> Vec<Row> {
        keys.iter()
            .filter_map(|key| self.view().env.iter().find(|v| &v.key == key))
            .map(|v| Row::text("override", format!("{}={}", v.key, v.value)))
            .collect()
    }

    fn input_devices(&self, ui: &mut egui::Ui) -> Option<Act> {
        // The driver beside the name: `hid-generic` on a wheel is the answer
        // to "why has this no force feedback", and it is invisible anywhere
        // else without digging through sysfs.
        let rows: Vec<Row> = self
            .view()
            .input_devices
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let driver = d.driver.as_deref().unwrap_or("driver unknown");
                let shown = format!("{}  [{driver}]", d.name);
                // The view's names for the display, the truth's for the
                // value: an anonymised report still writes the real name.
                // By position, because the view is the same list scrubbed —
                // two sticks on one driver are otherwise indistinguishable.
                let truth = self.truth.input_devices.get(i);
                // Offered only where pressing it can do something: an id to
                // write, and settings to write it into.
                match (truth.and_then(|t| t.usb_id.as_ref()), self.editing.as_ref()) {
                    (Some(id), Some(editing)) => {
                        let holds = |scope| {
                            edit::get(&editing.config, &self.key, scope).is_some_and(|s| {
                                s.hide_devices.iter().any(|h| h.eq_ignore_ascii_case(id))
                            })
                        };
                        let hidden = [edit::Scope::Game, edit::Scope::Default]
                            .into_iter()
                            .find(|scope| holds(*scope));
                        let shown = match hidden {
                            None => shown,
                            Some(edit::Scope::Game) => format!("{shown}  — hidden from this game"),
                            Some(edit::Scope::Default) => format!("{shown}  — hidden from every game"),
                        };
                        let env = |k: &str| {
                            self.truth.env.iter().find(|v| v.key == k).map(|v| v.value.as_str())
                        };
                        let concern = hidden.and(crate::engine::hide_devices::dropped_by_proton(env));
                        Row::new(&d.kind, shown, Value::Device { id: id.clone(), hidden })
                            .worrying(concern)
                    }
                    _ => Row::text(&d.kind, shown),
                }
            })
            .collect();
        // Which pads are plugged in is background until you are looking for
        // it, and the filter finds it instantly.
        // As values, like every other section with commands: a plain label
        // takes no click, which is how this row once offered nothing.
        rows_section(ui, "Input devices", &self.filter, &rows, true, false, &self.board)
    }

    fn logs(&self, ui: &mut egui::Ui) -> Option<Act> {
        let kept: Vec<(&crate::snapshot::LogTarget, &crate::snapshot::LogTarget)> = self
            .pairs(|s| &s.logs)
            .filter(|(_, l)| matches(&self.filter, &[&l.what, &l.path]))
            .collect();
        if kept.is_empty() {
            return None;
        }
        // Built before the header: see `storage`. The proton log is the row
        // most worth keeping as a button, and Logs is a section people shut.
        //
        // A log target that is not an absolute path is a description of where
        // the output goes — `(stderr)`, `(next to the executable)` — not a
        // place. The engine already writes one or the other; this reads which.
        let rows: Vec<Row> = kept
            .iter()
            .map(|(truth, log)| {
                if truth.path.starts_with('/') {
                    Row::path(&log.what, &log.path, &truth.path)
                } else {
                    Row::note(&log.what, &log.path)
                }
            })
            .collect();
        self.board.record_all("logs", &rows);

        let mut act = None;
        section(ui, "Logs", &self.board, |ui| {
            for (row, ((_, log), r)) in kept.iter().zip(rows.iter()).enumerate() {
                ui.horizontal(|ui| {
                    let (text, colour) = if log.enabled {
                        ("on", ui.visuals().text_color())
                    } else {
                        ("off", ui.visuals().weak_text_color())
                    };
                    ui.add_sized(
                        [32.0, 18.0],
                        egui::Label::new(egui::RichText::new(text).color(colour)),
                    );
                    ui.add_sized([70.0, 18.0], egui::Label::new(&log.what));
                    if let Some(a) = value_menu(ui, "logs", row, r, &self.board) {
                        act = Some(a);
                    }
                });
            }
        });
        act
    }

    fn commands(&self, ui: &mut egui::Ui) -> Option<Act> {
        let mut rows: Vec<(String, String)> =
            vec![("original".to_string(), self.view().commands.original.join(" "))];

        if let Some(sp) = &self.view().commands.straight_proton {
            let label = if self.view().commands.approximate {
                "outside steam (approximate)"
            } else {
                "outside steam"
            };
            rows.push((label.to_string(), sp.clone()));
            // The same, ready to paste: see `commands::with_env` for which
            // variables come along.
            let (with_env, _) = crate::engine::commands::with_env(&self.view().env, sp);
            rows.push(("with its variables".to_string(), with_env));
        }
        if let Some(sh) = &self.view().commands.shell_into_prefix {
            rows.push(("into the prefix".to_string(), sh.clone()));
        }

        let kept: Vec<&(String, String)> =
            rows.iter().filter(|(l, v)| matches(&self.filter, &[l, v])).collect();
        if kept.is_empty() {
            return None;
        }

        // Running a command is offered only when nothing is waiting. In
        // `inspect` this window is holding a launch of the very same game, and
        // starting a second copy from it has no upside.
        let runnable = self.mode == Mode::Review;
        let mut act = None;
        section(ui, "Commands", &self.board, |ui| {
            for (label, value) in kept {
                if let Some(a) = copyable(ui, label, value, runnable) {
                    act = Some(a);
                }
            }
        });
        act
    }

    /// What a variable's row can do about itself, given where it came from.
    ///
    /// The value set aside travels with it, so the command that swaps them can
    /// name the one it would bring back rather than saying "the other value"
    /// — the row menus and the buttons both read better for it.
    fn settable(&self, editable: bool, origin: &str, key: &str) -> Settable {
        let scope = match (editable, origin) {
            (false, _) => return Settable::No,
            (true, "config-game") => edit::Scope::Game,
            (true, "config-default") => edit::Scope::Default,
            (true, _) => return Settable::Theirs,
        };
        let other = self
            .editing
            .as_ref()
            .and_then(|e| edit::get(&e.config, &self.key, scope))
            .and_then(|s| s.alt.get(key))
            .cloned();
        Settable::Ours(scope, other)
    }

    fn environment(&mut self, ui: &mut egui::Ui) -> Option<Act> {
        let needle_empty = self.filter.is_empty();
        let any = needle_empty
            || self.view().env.iter().any(|v| matches(&self.filter, &[&v.key, &v.value]));
        if !any {
            return None;
        }
        let total = self.view().env.len();
        let editable = self.editing.is_some();
        let mut act: Option<Act> = None;

        egui::CollapsingHeader::new(format!("Environment ({total})"))
            .default_open(true)
            .show(ui, |ui| {
                let needle = self.filter.to_ascii_lowercase();
                for origin in crate::snapshot::ENV_ORIGINS {
                    let origin = *origin;
                    let group: Vec<(&EnvVar, &EnvVar)> = self
                        .pairs(|s| &s.env)
                        .filter(|(_, v)| v.origin == origin)
                        .filter(|(_, v)| {
                            needle.is_empty()
                                || v.key.to_ascii_lowercase().contains(&needle)
                                || v.value.to_ascii_lowercase().contains(&needle)
                        })
                        .collect();
                    if group.is_empty() {
                        continue;
                    }

                    // Recorded before the header, because a collapsed group
                    // never runs its body and its rows would therefore not
                    // exist — and the variables worth keeping as buttons are
                    // mostly in `inherited`, which starts collapsed. A button
                    // must not depend on the reader having opened the place
                    // its row came from.
                    for (truth, v) in &group {
                        if v.redacted {
                            continue;
                        }
                        let settable = self.settable(editable, origin, &v.key);
                        self.board.record(
                            "env",
                            Row::var(&v.key, &v.value, &truth.value, settable),
                        );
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
                        // See `section_open`: a group collapsed before the
                        // filter was typed would otherwise report a count and
                        // hide the match — `inherited (1)` with the one
                        // variable you searched for behind it.
                        .open((!self.filter.is_empty()).then_some(true))
                        .show(ui, |ui| {
                            grid(ui, &format!("env-{origin}"), 2, |ui| {
                                for (row, (truth, v)) in group.iter().enumerate() {
                                    ui.monospace(&v.key);
                                    if v.redacted {
                                        // A secret must never be promotable:
                                        // the value here is the word REDACTED,
                                        // and keeping it would set the variable
                                        // to exactly that.
                                        ui.weak("REDACTED");
                                    } else {
                                        // Promote-from-snapshot (spec §3):
                                        // editing the value in front of you
                                        // rather than typing a name into an
                                        // empty form, without storing the
                                        // other 169. The origin says which
                                        // direction the row can go.
                                        let settable = self.settable(editable, origin, &v.key);
                                        // The DISPLAYED value, with the truthful
                                        // one behind it, so "keep in settings"
                                        // stores what the variable really is
                                        // rather than `<root1>/…`.
                                        let r = Row::var(
                                            &v.key,
                                            &v.value,
                                            &truth.value,
                                            settable,
                                        );
                                        if let Some(a) = value_menu(ui, "env", row, &r, &self.board) {
                                            act = Some(a);
                                        }
                                    }
                                    ui.end_row();
                                }
                            });
                        });
                }
            });

        act
    }

    fn unresolved(&self, ui: &mut egui::Ui) {
        let kept: Vec<&crate::snapshot::EngineError> = self.view()
            .errors
            .iter()
            .filter(|e| matches(&self.filter, &[&e.stage, &e.message]))
            .collect();
        if kept.is_empty() {
            return;
        }
        section(ui, "Unresolved", &self.board, |ui| {
            for e in kept {
                ui.horizontal_wrapped(|ui| {
                    ui.add_sized([90.0, 18.0], egui::Label::new(egui::RichText::new(&e.stage).weak()));
                    ui.label(&e.message);
                });
            }
        });
    }
}

/// What the machine is set to right now: governor, energy preference, boost,
/// GPU level and profile, the kernel's scheduler.
///
/// **Because these get changed by hand and then forgotten** — said exactly
/// that way. Read live, at most every two seconds and only on frames that are
/// drawn anyway, so it costs no repaints of its own.
pub(crate) fn power_now(ui: &mut egui::Ui) {
    let now = ui.input(|i| i.time);
    let id = egui::Id::new("stlx-power-now");
    let cached: Option<(f64, Vec<(String, String)>)> = ui.data(|d| d.get_temp(id));
    let power = match cached {
        Some((at, v)) if now - at < 2.0 => v,
        _ => {
            let v = crate::engine::power::live(std::path::Path::new("/"));
            ui.data_mut(|d| d.insert_temp(id, (now, v.clone())));
            v
        }
    };
    if power.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(iconic(icon::GAUGE, "now"));
        for (what, value) in &power {
            ui.weak(what);
            ui.label(egui::RichText::new(value).monospace());
            ui.add_space(6.0);
        }
    })
    .response
    .on_hover_text("read from the kernel while this window is open; the Power section has what they were when the launch began");
}

/// The speed section's title, in one place: the section table and the
/// section itself both name it, and a board pin is keyed on it.
pub(crate) const POWER_AND_PERFORMANCE: &str = "Power and Performance";

/// The report, in the order it is read.
///
/// **The order is data, because four other things already treat it that way.**
/// The breadcrumb, the jump menu, the pin and the remembered-open map all ask
/// "which sections are there, and where" — and before this they got their
/// answer from a `Vec` filled in as a side effect of twenty hand-written call
/// sites. That is the list existing twice, and the second copy is the one that
/// went wrong: three sections never recorded where they were, so the heading
/// went blank over them.
///
/// A section that returns `None` is one with nothing to act on; the wrapper
/// says so rather than the signature, because a `-> Option<Act>` that is
/// always `None` is a promise the function does not make.
///
/// Adding a section is adding a line here. Nothing else needs to know.
#[allow(clippy::type_complexity)]
pub(crate) const SECTIONS: &[(&str, fn(&mut Inspector, &mut egui::Ui) -> Option<Act>)] = &[
    ("Changed by stlx", |s, ui| {
        s.applied(ui);
        None
    }),
    ("Windows layer", |s, ui| {
        s.windows_layer(ui);
        None
    }),
    ("Settings", |s, ui| {
        s.settings(ui);
        None
    }),
    // Right after the settings, because part of it IS settings (the CPUs)
    // and the rest is what the machine is set to while you choose: now, and
    // when the launch began.
    (POWER_AND_PERFORMANCE, |s, ui| s.performance(ui)),
    // With the other things that DO something, rather than after every fact in
    // the report: it was at the bottom, which is where you put what nobody
    // needs.
    ("Tools", |s, ui| s.helpers(ui)),
    ("Runtime", |s, ui| {
        s.runtime(ui);
        None
    }),
    ("Chain", |s, ui| s.chain(ui)),
    ("Prefix", |s, ui| s.prefix(ui)),
    ("Storage", |s, ui| s.storage(ui)),
    ("GPU", |s, ui| s.gpu(ui)),
    ("Vulkan", |s, ui| s.vulkan(ui)),
    ("Kernel", |s, ui| s.kernel(ui)),
    // Four sections that are the same section: a list of `Fact`, rendered by
    // one function. What differs is which list and which variables override
    // it, which is data — see `facts`.
    ("VR", |s, ui| s.facts(ui, "VR", |x| &x.vr, crate::engine::vr::OVERRIDES)),
    ("Audio", |s, ui| {
        s.facts(ui, "Audio", |x| &x.audio, crate::engine::audio::OVERRIDES)
    }),
    ("Container", |s, ui| {
        s.facts(ui, "Container", |x| &x.container, crate::engine::container::OVERRIDES)
    }),
    ("Overlay", |s, ui| {
        s.facts(ui, "Overlay", |x| &x.overlay, crate::engine::overlay::OVERRIDES)
    }),
    ("DXVK", |s, ui| s.facts(ui, "DXVK", |x| &x.dxvk, crate::engine::dxvk::OVERRIDES)),
    ("Input devices", |s, ui| s.input_devices(ui)),
    ("Logs", |s, ui| s.logs(ui)),
    ("Commands", |s, ui| s.commands(ui)),
    ("Environment", |s, ui| s.environment(ui)),
    ("Unresolved", |s, ui| {
        s.unresolved(ui);
        None
    }),
];
