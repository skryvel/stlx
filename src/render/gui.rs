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

use crate::render::edit;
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
    /// Start the game, and stay alive beside it.
    Watch,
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

/// Something the window was asked to do that is not a config edit.
///
/// Collected and performed after the frame is drawn rather than inside a
/// widget closure: both variants need `&mut self` for the notice, and the
/// closure already holds `self` for the snapshot it is rendering.
enum Act {
    /// Keep this row as a button above the report, or stop.
    Button(String, String),
    Copy(String),
    /// Copy a variable seen in the report into settings.
    Promote(String, String),
    /// Drop a variable we put there, from the scope holding it.
    Unset(String, crate::render::edit::Scope),
    /// Exchange a variable's value with the one set aside at that scope.
    Swap(String, crate::render::edit::Scope),
    /// Go and look at the graphics DLLs in the prefix.
    ReadDlls,
    /// Start a program, and what that means for the launch.
    Helper(String, When),
    /// Hand a path or a URL to the desktop.
    Open(String),
    /// Run a reconstructed command. `Review` only — see `perform`.
    Run(String),
}

/// What came back out of the window.
pub struct Decision {
    pub outcome: Outcome,

    /// Whether to leave a snapshot behind.
    ///
    /// The window can only ever turn this OFF: it starts from the caller's
    /// flag, so `--no-save` in launch options is not quietly re-enabled by a
    /// window nobody looked at.
    pub save: bool,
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
    save: bool,
    prefs: Option<PathBuf>,
    probe: crate::engine::input::LaunchInput,
) -> Result<Decision, eframe::Error> {
    let title = match snap.game_name.as_deref() {
        Some(name) => format!("{name} — stlx"),
        None => format!("appid {} — stlx", snap.appid),
    };

    // What the window looked like last time. Absent or unreadable means the
    // defaults, which is the first-run experience and costs nothing.
    let ui_state = prefs.as_deref().map(crate::uistate::load).unwrap_or_default();

    // A first run has no remembered size, so this default has to fit the
    // smallest screen anyone will use it on — a Steam Deck's 1280x800.
    let (w, h) = ui_state.size.unwrap_or((1000.0, 760.0));

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([w, h])
            .with_min_inner_size([480.0, 320.0])
            .with_title(&title),
        ..Default::default()
    };

    let app = Inspector::new(snap, mode, editing, save, probe, &ui_state);

    // The window runs on this thread; results come back through shared cells
    // rather than return values, so hold a handle to each before the app is
    // moved into the closure.
    let decision = std::rc::Rc::clone(&app.decision);
    let save = std::rc::Rc::clone(&app.save);
    let edited = std::rc::Rc::clone(&app.edited);
    let final_state = std::rc::Rc::clone(&app.state);

    // Set before the first pass rather than from inside `body`, which would
    // draw one frame at the wrong size and then resize under the reader.
    let zoom = ui_state.zoom;
    eframe::run_native(
        &title,
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_zoom_factor(zoom);
            Ok(Box::new(app))
        }),
    )?;

    // Written once the window has closed rather than on every keystroke: the
    // filter changes per character, and this is not worth a write each time.
    if let Some(path) = prefs {
        crate::uistate::save(&path, &final_state.borrow());
    }

    Ok(Decision {
        outcome: decision.get(),
        save: save.get(),
        edited: edited.borrow_mut().take(),

    })
}

struct Inspector {
    /// The truthful snapshot. **Sections must not read this** — they read
    /// `view()`, which is the same document or its anonymised twin.
    ///
    /// Named `truth` rather than `snap` deliberately. As `snap` it read like
    /// the obvious field to use, six sections did exactly that, and anonymous
    /// mode silently did nothing for most of the report. A name that looks
    /// wrong at a call site is the cheapest guard available.
    truth: Snapshot,
    /// The same snapshot with home, username and library roots replaced.
    anon: Snapshot,
    /// Kept because the Settings section renders CONFIG, not the snapshot, so
    /// it never passed through the pre-scrubbed copy — and showed the real
    /// `/home/you/.config/stlx/config.toml` in anonymous mode.
    scrubber: crate::anon::Scrubber,
    /// Identity, never a view: lookup links use the real appid, and config and
    /// snapshots are filed under `key` — which is the appid for a Steam launch
    /// and something stable for anything else.
    appid: u64,
    key: String,
    /// Which of the two is on screen. Off by default: the common case is
    /// reading your own report, where `<home>` is strictly worse.
    anonymous: bool,
    /// Light instead of dark. Persisted, because a room does not change back
    /// between launches.
    light: bool,
    /// Where the report is scrolled to, so a page can be added to it.
    report_offset: f32,
    /// How far the next frame should scroll the report, from a paging key.
    scroll_by: f32,
    /// Where the next frame should scroll the report to, from the menu.
    scroll_to: Option<f32>,
    /// The height of the report's visible area, for what a page means.
    viewport_height: f32,
    /// The top edge of the report's visible area, in the same coordinates the
    /// sections record themselves in.
    ///
    /// Not the scroll offset: sections are laid out INSIDE the scroll area, so
    /// their rectangles are already shifted by it. Comparing an offset against
    /// screen positions found nothing at all, which is how this was caught.
    report_top: f32,
    /// Set by an action that ends the window, closed by the frame that drew
    /// it — `perform` has no `Ui`, and a viewport command needs one.
    closing: bool,
    /// Wrap long values, or cut them at the edge with a `…`.
    ///
    /// On by default, because a truncated path is not an answer. Off is for
    /// scanning: `STEAM_RUNTIME_LIBRARY_PATH` alone is a dozen wrapped lines,
    /// and a page where every row is one line is a different tool.
    wrap: bool,
    mode: Mode,
    editing: Option<Editing>,
    editor: crate::render::edit::Editor,
    /// Controller input, or nothing if there is none to read.
    pad: crate::engine::gamepad::Reader,
    /// Sections the reader has explicitly opened or shut.
    board: Board,

    /// Programs installed on this machine that stlx can hand off to.
    ///
    /// Read once, at construction: `PATH` does not change while a window is
    /// open, and a filesystem walk per frame for a list of six things would
    /// be work nobody asked for.
    helpers: Vec<crate::engine::helpers::Helper>,
    /// The graphics DLLs, once somebody has asked for them.
    ///
    /// **Read on a click, not on open.** The registry is megabytes and each
    /// DLL is several more; doing that while a game waits would make every
    /// launch pay for a question most launches are not asking. `None` is "not
    /// asked yet", which is a different thing from an empty answer — a prefix
    /// with no graphics DLLs in it is a real and interesting result.
    dlls: Option<Vec<crate::engine::prefix_details::Dll>>,
    /// The last thing the controller asked for, shown in the header.
    ///
    /// Because "nothing happens" has two very different causes — the window
    /// never saw the device, or it saw it and focus did not move — and from a
    /// machine without a wheel there is no way to tell them apart.
    pad_seen: Option<String>,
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
    undo: Vec<crate::config::Config>,
    /// The result of the last edit, good or bad. Shown where the edit was
    /// made, because a silent save is indistinguishable from a broken button.
    notice: Option<(bool, String)>,
    filter: String,
    /// Mirrors what is on screen, so it can be written out on close.
    state: std::rc::Rc<std::cell::RefCell<crate::uistate::UiState>>,
    decision: std::rc::Rc<std::cell::Cell<Outcome>>,
    save: std::rc::Rc<std::cell::Cell<bool>>,
    edited: std::rc::Rc<std::cell::RefCell<Option<crate::config::Config>>>,
}

impl Inspector {
    /// Everything the window needs, with nothing yet waiting on it.
    ///
    /// Separate from `show` so the same app can be driven by something other
    /// than a compositor — a headless harness renders it to an image, which is
    /// how this window is tested and how the screenshots in the README are
    /// made. Both were previously impossible: the app only existed inside
    /// `run_native`, so the only way to see it was to look at it.
    fn new(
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
        let mut helpers =
            crate::engine::helpers::installed(probe.env.get("PATH").map(String::as_str));
        if let Some(proton) = snap.chain.iter().find(|l| l.role == "proton")
            && let Some(cfg) = crate::engine::helpers::winecfg(&proton.path)
        {
            helpers.push(cfg);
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
            // Silent if there is no controller or no permission to read one: a
            // window that will not open is worse than one needing a mouse.
            pad: crate::engine::gamepad::Reader::open(&probe),
            pad_seen: None,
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
                        // A promise made by a button in the report is kept by
                        // the button that ends the window: something waiting
                        // to be closed with the game means the game is
                        // watched, whichever of these was pressed.
                        let owed = self.owes_a_closing();
                        if ui.button("  Continue  ").clicked() {
                            self.decision
                                .set(if owed { Outcome::Watch } else { Outcome::Continue });
                            ui.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        // The flag made this unreachable unless you already
                        // knew it existed — and the thing it enables is
                        // offered in the report, which is where somebody
                        // finds out they want it.
                        if ui
                            .button("  Continue and watch  ")
                            .on_hover_text(
                                "start the game and keep a small window beside it: what is \
                                 running, and anything asked to close with it",
                            )
                            .clicked()
                        {
                            self.decision.set(Outcome::Watch);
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
                self.notice = Some((true, "copied".to_string()));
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
                    let program = helper.path.display().to_string();
                    ui.horizontal(|ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        if ui
                            .button(format!("open {}", helper.name))
                            .on_hover_text("start it; the launch carries on")
                            .clicked()
                        {
                            act = Some(Act::Helper(program.clone(), When::Alongside));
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
                                act = Some(Act::Helper(program.clone(), When::WithGame));
                            }
                        }
                        if waiting
                            && ui
                                .button("stop and open")
                                .on_hover_text("this game will NOT start")
                                .clicked()
                        {
                            act = Some(Act::Helper(program.clone(), When::Instead));
                        }
                    });
                    ui.weak(helper.what);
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
        let busy = ui.ctx().memory(|m| m.focused().is_some())
            || egui::Popup::is_any_open(ui.ctx());
        if busy {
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
                let response = ui
                    .add(button)
                    .on_hover_text(format!("{}\n\nright click to remove", row.display));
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
        let mut undo = false;
        ui.horizontal(|ui| {
            if !self.undo.is_empty() {
                // Scoped honestly: Open and Run have already happened outside
                // this process and cannot be taken back, so this says what it
                // covers rather than promising a general undo.
                undo = ui
                    .button("undo last settings change")
                    .on_hover_text("settings only — copying, opening and running are not undone")
                    .clicked();
            }
            if let Some((ok, message)) = &self.notice {
                let colour = if *ok {
                    ui.visuals().weak_text_color()
                } else {
                    ui.visuals().error_fg_color
                };
                ui.colored_label(colour, message);
            }
        });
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
                    .button("copy report")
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
                self.notice = Some((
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
                self.notice = Some((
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
                    self.notice = Some((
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
            Act::Open(target) => {
                // Scrubbed on the way to the notice, never on the way to
                // xdg-open: `<home>/…` is not a path anything can open, and a
                // real one on screen is the anonymising not working.
                let (ok, message) = open_externally(&target);
                self.notice = Some((ok, self.view_text(&message)));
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
            Act::Helper(program, when) => {
                if when == When::Instead {
                    self.decision.set(Outcome::Cancel);
                }
                let prefix = self
                    .truth
                    .prefix
                    .as_ref()
                    .filter(|p| p.exists)
                    .map(|p| ("WINEPREFIX", p.pfx_path.clone()));
                // Only where the program reads it; a launcher does not.
                let envs: Vec<(&str, String)> = prefix.into_iter().collect();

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
                        let args: Vec<&str> = self
                            .helpers
                            .iter()
                            .find(|h| h.path.display().to_string() == program)
                            .map(|h| h.args.iter().map(String::as_str).collect())
                            .unwrap_or_default();
                        start_outside(&program, &args, &envs)
                    }
                };

                self.notice = Some((ok, message));
                if !ok {
                    // Nothing is cancelled by something that did not happen.
                    self.decision.set(Outcome::Continue);
                } else {
                    self.closing = when == When::Instead;
                }
            }
            Act::Run(command) => {
                if self.mode == Mode::Review {
                    self.notice = Some(run_detached(&command));
                }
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
        let truth = crate::render::storage_rows(&self.truth.filesystems);
        let kept: Vec<(crate::render::StorageRow, String)> =
            crate::render::storage_rows(&self.view().filesystems)
                .into_iter()
                .zip(truth.into_iter().map(|r| r.mount_point))
                .filter(|(r, _)| {
                    matches(
                        &self.filter,
                        &[&r.what, &r.where_(), r.concern.as_deref().unwrap_or("")],
                    )
                })
                .collect();
        if kept.is_empty() {
            return None;
        }
        // Built before the header, not inside it. A collapsed section never
        // runs its body, and a row that was never built cannot be a button —
        // so a button would have stopped working the moment its section was
        // shut, which is exactly when you most want one.
        //
        // The mount arrives as its own field, so nothing has to be split back
        // out of the formatted line.
        let rows: Vec<Row> = kept
            .iter()
            .map(|(shown, mount)| Row::path(&shown.what, shown.where_(), mount))
            .collect();
        self.board.record_all("storage", &rows);

        let mut act = None;
        section(ui, "Storage", &self.board, |ui| {
            grid(ui, "storage", 2, |ui| {
                for (row, ((shown, _), r)) in kept.iter().zip(rows.iter()).enumerate() {
                    label_cell(ui, &shown.what);
                    if let Some(a) = value_menu(ui, "storage", row, r, &self.board) {
                        act = Some(a);
                    }
                    ui.end_row();
                    // The concern is the reason the section exists, so it is
                    // not hidden behind a hover or an expander.
                    for c in [shown.concern.as_deref(), shown.cramped().as_deref()]
                        .into_iter()
                        .flatten()
                    {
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

        // Pulled out of the environment rather than stored twice: the answer
        // to "is something overriding my GPU" is buried among 170 rows
        // otherwise.
        for key in crate::engine::gpu::OVERRIDES {
            if let Some(v) = self.view().env.iter().find(|v| &v.key == key) {
                rows.push(Row::text("override", format!("{}={}", v.key, v.value)));
            }
        }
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
    fn facts(
        &self,
        ui: &mut egui::Ui,
        title: &str,
        facts: &[crate::snapshot::Fact],
        overrides: &[&str],
    ) -> Option<Act> {
        if facts.is_empty() {
            return None;
        }
        let mut rows: Vec<Row> = facts
            .iter()
            .map(|f| match &f.offer {
                // The engine attached a variable that would change this fact,
                // so the row IS that variable — and every command that works
                // on a variable works here for nothing extra.
                Some((key, value)) => Row::new(
                    &f.what,
                    &f.detail,
                    Value::Var {
                        key: key.clone(),
                        value: value.clone(),
                        settable: Settable::Offer,
                    },
                ),
                None => Row::text(&f.what, &f.detail),
            })
            .collect();
        for key in overrides {
            if let Some(v) = self.view().env.iter().find(|v| &v.key == key) {
                rows.push(Row::text("override", format!("{}={}", v.key, v.value)));
            }
        }

        let concerns: Vec<&str> = facts.iter().filter_map(|f| f.concern.as_deref()).collect();
        rows_section_with(
            ui,
            title,
            &self.filter,
            &rows,
            true,
            true,
            &self.board,
            |ui| {
                // INSIDE the section, so shutting it puts them away. They used
                // to be drawn after it, which meant a collapsed VR section
                // still showed two paragraphs of orange — the section shut and
                // its reasons still shouting.
                for c in &concerns {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(*c).color(ui.visuals().warn_fg_color),
                        )
                        .wrap(),
                    );
                }
            },
        )
    }

    fn input_devices(&self, ui: &mut egui::Ui) {
        // The driver beside the name: `hid-generic` on a wheel is the answer
        // to "why has this no force feedback", and it is invisible anywhere
        // else without digging through sysfs.
        let rows: Vec<Row> = self
            .view()
            .input_devices
            .iter()
            .map(|d| {
                let driver = d.driver.as_deref().unwrap_or("driver unknown");
                Row::text(&d.kind, format!("{}  [{driver}]", d.name))
            })
            .collect();
        // Which pads are plugged in is background until you are looking for
        // it, and the filter finds it instantly.
        rows_section(ui, "Input devices", &self.filter, &rows, false, false, &self.board);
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
const SECTIONS: &[(&str, fn(&mut Inspector, &mut egui::Ui) -> Option<Act>)] = &[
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
    ("VR", |s, ui| s.facts(ui, "VR", &s.view().vr, crate::engine::vr::OVERRIDES)),
    ("Audio", |s, ui| {
        s.facts(ui, "Audio", &s.view().audio, crate::engine::audio::OVERRIDES)
    }),
    ("Container", |s, ui| {
        s.facts(ui, "Container", &s.view().container, crate::engine::container::OVERRIDES)
    }),
    ("Overlay", |s, ui| {
        s.facts(ui, "Overlay", &s.view().overlay, crate::engine::overlay::OVERRIDES)
    }),
    ("Input devices", |s, ui| {
        s.input_devices(ui);
        None
    }),
    ("Logs", |s, ui| s.logs(ui)),
    ("Commands", |s, ui| s.commands(ui)),
    ("Environment", |s, ui| s.environment(ui)),
    ("Unresolved", |s, ui| {
        s.unresolved(ui);
        None
    }),
];

/// A row: what it says, and what it *is*.
///
/// **The display string and the value are not the same thing**, and keeping
/// them apart is the whole point. A section knows it is showing a path; the
/// menu should offer to open it because the value IS a path, not because the
/// string starts with a slash. The alternative — which this replaces — was
/// `folder_of`/`file_of` re-deriving from rendered text what the engine had
/// known for certain and thrown away at `format!`: split on colons, take the
/// first whitespace token, hope.
///
/// It also fixes anonymising. `display` is what you see and what "copy" puts
/// on the clipboard, so a report stays scrubbed; `value` is the truth, so
/// "open" still works when the row reads `<root1>/steam/…`. Under the old
/// scheme the menu offered to open a path that did not exist.
#[derive(Clone)]
struct Row {
    label: String,
    display: String,
    value: Value,
    /// Which section drew it, and whether it is kept as a button.
    ///
    /// Filled in by `value_menu`, which is the one place that knows both —
    /// every actionable row in the window passes through it. A row cannot be
    /// constructed knowing this, and a command that offers to pin one has to
    /// know where it was.
    section: String,
    pinned: bool,
}

#[derive(Clone)]
enum Value {
    /// Nothing to do but copy it.
    Text,
    /// A description of where something goes, not a thing that is there.
    ///
    /// `(stderr)` and `(next to the executable)` looked like values and so
    /// were offered a menu: copy gave you the word `(stderr)`, and open was
    /// silently absent because the path did not exist. A row that says where
    /// output goes has nothing you can do to it, and now says so by type.
    Note,
    /// Somewhere on this filesystem, truthfully — never the anonymised form.
    Path(std::path::PathBuf),
    /// An environment variable, and what may be done about it.
    Var { key: String, value: String, settable: Settable },
}

impl Row {
    /// The path this row denotes, if it denotes one.
    ///
    /// `Path` says so outright. A `Var` is a string and its type cannot say —
    /// but testing the TRUTHFUL value for an absolute path that exists is a
    /// test, not the old guess at rendered text, and it keeps "open the folder
    /// this variable points at" working.
    fn as_path(&self) -> Option<&std::path::Path> {
        match &self.value {
            Value::Path(p) => Some(p),
            Value::Var { value, .. } => {
                let p = std::path::Path::new(value);
                (p.is_absolute() && p.exists()).then_some(p)
            }
            Value::Text | Value::Note => None,
        }
    }

    fn text(label: impl Into<String>, display: impl Into<String>) -> Self {
        Row::new(label, display, Value::Text)
    }

    fn note(label: impl Into<String>, display: impl Into<String>) -> Self {
        Row::new(label, display, Value::Note)
    }

    /// A row whose value is a real path. `display` may be anonymised; `path`
    /// must not be, or the actions operate on a place that does not exist.
    fn path(
        label: impl Into<String>,
        display: impl Into<String>,
        path: impl Into<std::path::PathBuf>,
    ) -> Self {
        Row::new(label, display, Value::Path(path.into()))
    }

    fn var(key: &str, display: impl Into<String>, value: &str, settable: Settable) -> Self {
        Row::new(
            key,
            display,
            Value::Var { key: key.to_string(), value: value.to_string(), settable },
        )
    }

    fn new(label: impl Into<String>, display: impl Into<String>, value: Value) -> Self {
        Row {
            label: label.into(),
            display: display.into(),
            value,
            section: String::new(),
            pinned: false,
        }
    }

    fn matches(&self, filter: &str) -> bool {
        matches(filter, &[&self.label, &self.display])
    }
}

/// One thing that can be done to a row.
///
/// **A table, not a pile of `if`s in the menu.** The McCLIM shape: the set of
/// commands is data, so the menu, the keyboard and anything added later are
/// three views of one list rather than three places to keep in step. Adding a
/// command is adding a row here.
///
/// `label` returning `None` IS the applicability test. Two functions — "does
/// it apply" and "what does it do" — would be two chances to disagree; one
/// cannot.
struct Command {
    /// Pressed while the row has keyboard focus.
    key: egui::Key,
    label: fn(&Row) -> Option<String>,
    act: fn(&Row) -> Option<Act>,
}

const COMMANDS: &[Command] = &[
    // Copy takes what is ON SCREEN, so an anonymised report stays anonymised
    // on the clipboard. Everything below acts on the truth instead.
    Command {
        key: egui::Key::C,
        label: |_| Some("copy value".to_string()),
        act: |r| Some(Act::Copy(r.display.clone())),
    },
    // The whole line, because a value alone loses which field it was, and a
    // pasted "/mnt/…/pfx" tells a bug report nothing about what it is.
    Command {
        key: egui::Key::L,
        label: |_| Some("copy line".to_string()),
        act: |r| Some(Act::Copy(format!("{}  {}", r.label, r.display))),
    },
    Command {
        key: egui::Key::O,
        label: |r| r.as_path().filter(|p| p.is_file()).map(|_| "open this file".to_string()),
        act: |r| {
            r.as_path().filter(|p| p.is_file()).map(|p| Act::Open(p.display().to_string()))
        },
    },
    Command {
        key: egui::Key::F,
        label: |r| r.as_path().and_then(folder_of).map(|d| format!("open {d}")),
        act: |r| r.as_path().and_then(folder_of).map(Act::Open),
    },
    // Handing a path to the desktop can fail where copying it cannot.
    Command {
        key: egui::Key::D,
        label: |r| r.as_path().and_then(folder_of).map(|_| "copy folder path".to_string()),
        act: |r| r.as_path().and_then(folder_of).map(Act::Copy),
    },
    // A row can become a button above the report. Pinning the ROW rather than
    // a command is what makes the button honest as things change: the row
    // knows what can be done to it, so a setting you turned on offers to turn
    // it off next time, with no state of our own to keep in step.
    Command {
        key: egui::Key::B,
        // Names the action it would bind. "Keep as a button" alone left you
        // to work out what the button would DO, which for a row affording
        // several things is a guess — and for a row affording none, a button
        // that never appears.
        label: |r| {
            if r.section.is_empty() {
                return None;
            }
            let (_, what) = button_action(r)?;
            // "add", not "keep": the action it binds is often "keep in
            // settings", and "keep as a button: keep in settings" reads like
            // a stutter rather than a sentence.
            Some(if r.pinned {
                "remove its button".to_string()
            } else {
                format!("add a button: {what}")
            })
        },
        act: |r| {
            (!r.section.is_empty() && button_action(r).is_some())
                .then(|| Act::Button(r.section.clone(), r.label.clone()))
        },
    },
    // Whoever implements a thing is who can say what it does. This opens
    // their page rather than growing our own copy of it — the same reasoning
    // that declined to absorb winetricks.
    Command {
        key: egui::Key::W,
        label: |r| docs_of(r).map(|_| "open documentation".to_string()),
        act: |r| docs_of(r).map(|url| Act::Open(url.to_string())),
    },
    // Promotion and removal are the same gesture in both directions, on the
    // row you are looking at rather than in a list somewhere else.
    Command {
        key: egui::Key::K,
        label: |r| match &r.value {
            Value::Var { settable: Settable::Theirs, .. } => {
                Some("keep in settings".to_string())
            }
            // Named outright, because nothing on screen shows the value yet.
            Value::Var { key, value, settable: Settable::Offer } => {
                Some(format!("set {key}={value} in settings"))
            }
            _ => None,
        },
        act: |r| match &r.value {
            Value::Var { key, value, settable: Settable::Theirs | Settable::Offer } => {
                Some(Act::Promote(key.clone(), value.clone()))
            }
            _ => None,
        },
    },
    // The same operation the settings editor offers, reachable from the row
    // that shows the value — and therefore pinnable as a button, which is
    // what makes A-against-B one press.
    Command {
        key: egui::Key::S,
        label: |r| match &r.value {
            Value::Var { settable: Settable::Ours(_, Some(other)), .. } => {
                Some(format!("use {other} instead"))
            }
            Value::Var { settable: Settable::Ours(_, None), .. } => {
                Some("set aside, keeping the value".to_string())
            }
            _ => None,
        },
        act: |r| match &r.value {
            Value::Var { key, settable: Settable::Ours(scope, _), .. } => {
                Some(Act::Swap(key.clone(), *scope))
            }
            _ => None,
        },
    },
    Command {
        key: egui::Key::R,
        label: |r| match &r.value {
            Value::Var { settable: Settable::Ours(scope, _), .. } => {
                Some(format!("remove from settings ({})", scope.label()))
            }
            _ => None,
        },
        act: |r| match &r.value {
            Value::Var { key, settable: Settable::Ours(scope, _), .. } => {
                Some(Act::Unset(key.clone(), *scope))
            }
            _ => None,
        },
    },
];

/// Upstream documentation for what this row is about, if we know of any.
///
/// The variable first, because it is exact: a `Value::Var` carries the key
/// whether or not the label happens to be its name. Failing that the label,
/// which is how the sections name programs — `proton`, `dxvk`, `mangohud`.
fn docs_of(row: &Row) -> Option<&'static str> {
    if let Value::Var { key, .. } = &row.value
        && let Some(url) = crate::hints::docs_for(key)
    {
        return Some(url);
    }
    crate::hints::tool_docs(&row.label)
}

/// The command a button on this row would run, and what it is called.
///
/// The same lookup the strip uses, so the entry offering to make a button and
/// the button it makes cannot name different things — the rule `COMMANDS`
/// already lives by, applied one level up.
///
/// `None` means a button here would do nothing worth a press, and the offer to
/// make one is withheld rather than producing a button that never appears.
fn button_action(row: &Row) -> Option<(&'static Command, String)> {
    BUTTON_ORDER
        .iter()
        .filter_map(|key| COMMANDS.iter().find(|c| c.key == *key))
        .find_map(|c| (c.label)(row).map(|label| (c, label)))
}

/// Which command a button offers, when a row affords several.
///
/// Settings first because changing the launch is the point of pinning
/// something; opening comes next; documentation last, since a row that can
/// only be read about is barely worth a button. Copy is absent on purpose:
/// every row can be copied, so it can never be why this one was kept.
const BUTTON_ORDER: &[egui::Key] = &[
    egui::Key::K,
    // Before remove: swapping is the reversible one, and it is the reason a
    // setting gets kept as a button at all — one press to try the other value.
    egui::Key::S,
    egui::Key::R,
    egui::Key::O,
    egui::Key::F,
    egui::Key::D,
    egui::Key::W,
];

/// What a row lets you do to settings, if anything.
#[derive(Clone, PartialEq, Eq)]
enum Settable {
    /// Not editable, or not a variable.
    No,
    /// Somebody else set this; we can copy it into our own settings.
    Theirs,
    /// Not set at all, and the engine says setting it would change something
    /// it has just reported. The answer to "this run has no overlay — now
    /// what", asked on the row that said so rather than in the editor.
    Offer,
    /// We set this, at the given scope; we can take it back out, and swap it
    /// with the value set aside — `None` when there is nothing on the other
    /// side, which is what makes the same command mean "set aside".
    Ours(crate::render::edit::Scope, Option<String>),
}

/// A value you can click for the things you would otherwise reach for a
/// terminal to do.
///
/// **Left click, not right.** A context menu on a read-only report is
/// undiscoverable — nobody right-clicks a label to find out whether anything
/// happens. `Popup::menu` also distinguishes a click from a drag for free,
/// which matters because these lines are long and selecting one is a drag.
fn value_menu(
    ui: &mut egui::Ui,
    salt: &str,
    index: usize,
    row: &Row,
    board: &Board,
) -> Option<Act> {
    // Stamped here because this is the one place that knows both the row and
    // the section drawing it, and recorded so the buttons above the report can
    // be made of rows without every section building them twice.
    let row = &{
        let mut r = row.clone();
        r.section = salt.to_string();
        r.pinned = board.is_button(salt, &r.label);
        board.record(salt, r.clone());
        r
    };
    // No explicit wrap: the value follows the window's setting. Read back off
    // the style rather than threaded through, so adding a call site cannot
    // forget it.
    let cut = ui.style().wrap_mode == Some(egui::TextWrapMode::Truncate);

    // Nothing to offer, so no affordance either: weak, unfocusable, no menu.
    // An empty menu on `(stderr)` is worse than none — it invites a click and
    // then answers with `copy value` for a word that is not a value.
    if matches!(row.value, Value::Note) {
        let label = egui::Label::new(egui::RichText::new(&row.display).monospace().weak());
        let r = ui.add(label);
        if cut {
            r.on_hover_text(&row.display);
        }
        return None;
    }

    let response = ui.add(
        egui::Label::new(egui::RichText::new(&row.display).monospace())
            .sense(egui::Sense::click()),
    );
    // Nothing is lost to truncation: the whole value is a hover away, and the
    // menu below can copy it.
    let response = if cut { response.on_hover_text(&row.display) } else { response };

    // Follow the focus. Tabbing past the bottom of the viewport left the
    // cursor somewhere invisible, which is merely annoying with a keyboard and
    // fatal with a controller — the whole point is not having to look at a
    // mouse. Only on the frame focus ARRIVES, or this would fight scrolling.
    if response.gained_focus() {
        response.scroll_to_me(Some(egui::Align::Center));
    }

    let mut act = None;
    let popup_id = egui::Id::new(("value-menu", salt, index));

    // The keyboard view of the table. Tab reaches a row because it senses
    // clicks; the bound key then runs the command without a mouse ever being
    // involved — which is the point, since the gate fires exactly when a
    // mouse is least reachable.
    //
    // **Also while the menu is open**, which is when the keys are on screen
    // being advertised. Reading them only on a focused row meant the one
    // moment you could see the bindings was the one moment they did nothing.
    if response.has_focus() || egui::Popup::is_id_open(ui.ctx(), popup_id) {
        for cmd in COMMANDS {
            if (cmd.label)(row).is_some() && ui.input(|i| i.key_pressed(cmd.key)) {
                act = (cmd.act)(row);
                // Shut the menu the key was advertised in. Every menu anyone
                // has used closes when an item is invoked by its accelerator,
                // and one that stays open reads as a key that did nothing —
                // which is exactly how this was reported.
                egui::Popup::close_id(ui.ctx(), popup_id);
            }
        }
    }

    // Keyed on the ROW, not the label. Labels repeat within a section — VR
    // lists three rows called `installed` — and identical ids make egui paint
    // "First use of widget ID …" in red across the data.
    egui::Popup::menu(&response)
        .id(popup_id)
        // Right click as well as left.
        //
        // Left click stays because a context menu alone is undiscoverable —
        // nobody right-clicks a label to find out whether anything happens.
        // But right click is the habit, and it is what your hand does after
        // selecting part of a line, which is when you most want `copy`.
        // `Popup::menu` binds the primary click by itself, so taking over
        // `open_memory` means restating it.
        .open_memory(if response.secondary_clicked() {
            Some(egui::SetOpenCommand::Bool(true))
        } else if response.clicked() {
            Some(egui::SetOpenCommand::Toggle)
        } else {
            None
        })
        // Closes as soon as anything is clicked, not only a click outside.
        // Two menus were staying open at once — a keyboard or controller
        // activation is not a "click outside", so the previous one never shut.
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .show(|ui| {
            // Salted per row. The buttons INSIDE a popup take their ids from
            // their labels, so two open menus meant two widgets called
            // "copy value" with the same id — which egui paints in red across
            // the report. The popup's own id being unique was not enough.
            ui.push_id(popup_id, |ui| {
                for cmd in COMMANDS {
                    let Some(label) = (cmd.label)(row) else { continue };
                    let label = board.shown(&label);
                    // The key beside the name, so the keyboard is
                    // discoverable from the same place the mouse is.
                    if ui.button(format!("{label}   {:?}", cmd.key)).clicked() {
                        act = (cmd.act)(row);
                    }
                }
            });
        });
    act
}

/// The directory a path lives in, if it is there.
///
/// Now takes a `Path` rather than a rendered string, so the guessing is gone:
/// no colon-splitting for `LD_LIBRARY_PATH`, no "does it start with a slash",
/// no first-whitespace-token for a chain row. The caller said it was a path.
fn folder_of(path: &std::path::Path) -> Option<String> {
    let dir = if path.is_dir() { path } else { path.parent()? };
    dir.is_dir().then(|| dir.to_string_lossy().into_owned())
}

/// What the keys do, from the same table that implements them.
///
/// Discoverability was the missing half: the bindings are shown beside each
/// menu entry, but only once you have already found the menu. This lists them
/// in one place, and cannot drift because it is the same `COMMANDS`.
fn help_menu(ui: &mut egui::Ui) -> Option<Act> {
    let response = ui.button("?").on_hover_text("what the keys do");
    let mut act = None;
    egui::Popup::menu(&response).id(egui::Id::new("help")).show(|ui| {
        ui.label("Tab moves between values. With one focused, or with its menu open:");
        ui.add_space(4.0);
        grid(ui, "help", 2, |ui| {
            for cmd in COMMANDS {
                label_cell(ui, &format!("{:?}", cmd.key));
                // The label needs a row to describe; a plain one names the
                // command without pretending it applies to everything.
                let example = Row::text("", "");
                ui.label((cmd.label)(&example).unwrap_or_else(|| generic_label(cmd)));
                ui.end_row();
            }
        });
        ui.add_space(4.0);
        ui.weak("Right click a value for its menu, or a section heading to keep it on screen.");
        ui.weak("Space pages down and shift with it pages up, when no row is focused.");
        ui.weak("Ctrl and + or - change the text size, as they do in a browser.");
        ui.weak("Esc closes the window without starting the game.");
    });
    act.take()
}

/// Make everything bigger or smaller.
///
/// Two buttons rather than a slider or a number: the question is never "what
/// size is this", it is "one more" — and a button is something a controller can
/// reach, which a drag is not.
///
/// egui's own `zoom_in`/`zoom_out` rather than arithmetic on the factor,
/// because Ctrl+= and Ctrl+- already call exactly these. Two ways to change one
/// number that stepped differently would be a bug nobody would think to look
/// for, and this is the same reason the row menus and the keys share `COMMANDS`.
fn text_size(ui: &mut egui::Ui) {
    // The body sets Wrap for values; a button inheriting it folds its label
    // into a column of letters in a tight layout.
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
    // Drawn right to left, so this reads `text - +` on screen.
    if ui.button("+").on_hover_text("bigger text (Ctrl and +)").clicked() {
        egui::gui_zoom::zoom_in(ui.ctx());
    }
    if ui.button("-").on_hover_text("smaller text (Ctrl and -)").clicked() {
        egui::gui_zoom::zoom_out(ui.ctx());
    }
    ui.weak("text").on_hover_text(format!(
        "{}% — Ctrl and 0 returns to 100%, which is smaller than this tool's default",
        (ui.ctx().zoom_factor() * 100.0).round()
    ));
}

/// What a command is called when no row makes it applicable.
fn generic_label(cmd: &Command) -> String {
    match cmd.key {
        egui::Key::O => "open this file".to_string(),
        egui::Key::F => "open the folder it is in".to_string(),
        egui::Key::D => "copy the folder path".to_string(),
        egui::Key::W => "open its documentation".to_string(),
        egui::Key::B => "keep this row as a button".to_string(),
        egui::Key::S => "swap it with the value set aside".to_string(),
        egui::Key::K => "keep this variable in settings".to_string(),
        egui::Key::R => "remove this variable from settings".to_string(),
        _ => "—".to_string(),
    }
}

/// A link that asks what you want rather than assuming.
///
/// Handing a URL to the desktop is the one action here that can fail silently:
/// `xdg-open` exits 0 as soon as it has handed off, so a browser that then
/// dies is indistinguishable from one that opened. Offering **copy link**
/// beside it costs one menu entry and always works, which is worth more than
/// a click that might do nothing.
fn link_menu(ui: &mut egui::Ui, name: &str, url: &str) -> Option<Act> {
    let response = ui.link(name);
    let mut act = None;
    egui::Popup::menu(&response).id(egui::Id::new(("link", name))).show(|ui| {
        if ui.button("open in browser").clicked() {
            act = Some(Act::Open(url.to_string()));
        }
        if ui.button("copy link").clicked() {
            act = Some(Act::Copy(url.to_string()));
        }
    });
    act
}

/// Hand a path or URL to the desktop, and never wait for it.
///
/// `spawn`, not `status`: this can be called from a launch path, and a
/// browser taking four seconds to start must not be four seconds of a game
/// not starting. Under Flatpak `xdg-open` goes through the portal, which is
/// the behaviour we want anyway.
fn open_externally(target: &str) -> (bool, String) {
    match std::process::Command::new("xdg-open").arg(target).spawn() {
        // "asked", not "opened". Spawning only proves xdg-open started; it
        // exits 0 the moment it has handed off, so whether anything actually
        // appeared is not knowable from here without waiting on a process we
        // must not wait on. Claiming success would be the report lying about
        // something the reader can see for themselves.
        Ok(_) => (true, format!("asked xdg-open to open {target}")),
        Err(e) => (false, format!("could not run xdg-open: {e}")),
    }
}

/// Run a reconstructed command through a shell, detached.
///
/// A shell because the reconstructed strings are shell syntax — they contain
/// `VAR=value` prefixes and quoting that only a shell resolves. That is also
/// why this is offered on the tool's own output and nowhere else.
/// Start a program that is nobody's descendant.
///
/// **`setsid` was not enough, and the reason is in Valve's reaper.** It calls
/// `prctl` to make itself a CHILD SUBREAPER, so an orphaned descendant is
/// reparented to it rather than to init — at any depth, session or no session.
/// The helper therefore stayed inside the tree Steam watches, and Steam went
/// on showing the game as running after the launch had been stopped. Measured
/// on a real launch: `stop and open` lutris left the game "running" forever.
///
/// `systemd-run --user` asks the service manager to start it instead, so the
/// program is systemd's child and not in our tree at all. Failing that — no
/// systemd, no user bus — it falls back to the old way, which still opens the
/// program and only leaves the bookkeeping wrong.
fn start_outside(program: &str, args: &[&str], envs: &[(&str, String)]) -> (bool, String) {
    if let Some(runner) = which("systemd-run") {
        let mut command = std::process::Command::new(runner);
        command.args(["--user", "--collect", "--quiet", "--"]);
        command.arg(program).args(args);
        for (key, value) in envs {
            command.env(key, value);
        }
        // `systemd-run` returns as soon as the unit is started, so waiting on
        // it is quick and turns "did this work" into an answer rather than a
        // guess.
        match command.status() {
            Ok(status) if status.success() => {
                return (true, format!("started {program}, outside Steam's tree"));
            }
            // A user manager that refused is worth saying, then working
            // around rather than surrendering to.
            Ok(_) | Err(_) => {}
        }
    }

    let mut command = std::process::Command::new(program);
    command.args(args);
    for (key, value) in envs {
        command.env(key, value);
    }
    detach(&mut command);
    match command.spawn() {
        Ok(child) => (
            true,
            format!(
                "started {program} ({}) — Steam may go on showing the game as running",
                child.id()
            ),
        ),
        Err(e) => (false, format!("could not start {program}: {e}")),
    }
}

/// The first match on `PATH`, or nothing.
fn which(program: &str) -> Option<std::path::PathBuf> {
    std::env::var_os("PATH")?
        .to_string_lossy()
        .split(':')
        .filter(|d| !d.is_empty())
        .map(|d| std::path::Path::new(d).join(program))
        .find(|p| p.is_file())
}

/// Put a child in its own session. Kept for the fallback path and for
/// anything started while stlx stays alive, where being in our tree is
/// harmless.
fn detach(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: `setsid` is async-signal-safe and this runs in the child
    // between fork and exec, which is the only place it is allowed.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
}

fn run_detached(command: &str) -> (bool, String) {
    let mut sh = std::process::Command::new("sh");
    sh.arg("-c").arg(command);
    detach(&mut sh);
    match sh.spawn() {
        Ok(child) => (true, format!("started (pid {})", child.id())),
        Err(e) => (false, format!("could not start: {e}")),
    }
}

/// What the reader has explicitly opened or shut, by section title.
///
/// Only titles they *changed*: an entry means a deliberate choice, and its
/// absence means "use relevance". Storing every section's current state would
/// freeze today's defaults into everyone's file the first time they opened the
/// window, and a later improvement to what opens by default would never reach
/// them.
/// What the reader has decided about sections: which are shut, and which one
/// is kept above the report.
///
/// One value passed to every section rather than two, because they answer the
/// same question — where does this section go — and every call site already
/// takes it.
#[derive(Default)]
pub struct Board {
    /// Only what was CHANGED, so a later improvement to what opens by default
    /// still reaches anyone who has opened the window once.
    remembered: std::cell::RefCell<std::collections::BTreeMap<String, bool>>,
    /// The section pinned above the scroll.
    pin: std::cell::RefCell<Option<String>>,
    /// Which of the two passes is being drawn.
    ///
    /// The window draws its sections twice: once into the pinned panel, where
    /// all but the pinned one skip themselves, and once into the scroll, where
    /// only the pinned one does. Two passes over one list rather than a second
    /// list of what is pinnable — a list that would drift the first time a
    /// section was added.
    pinning: std::cell::Cell<bool>,
    /// Whether a filter is narrowing the report this frame.
    ///
    /// Lives here because it changes what "collapsed" means: while filtering,
    /// what survived is what you asked for, and hiding it behind a heading you
    /// shut ten minutes ago is not a preference being honoured, it is the
    /// filter appearing not to work.
    filtering: std::cell::Cell<bool>,
    /// Where each section was drawn this frame, in order.
    ///
    /// For the heading that stays put while you scroll: which section you are
    /// inside is a question about rectangles, and the rectangles only exist
    /// once the report has been drawn. Read on the next frame, like the
    /// buttons — one frame behind a scroll is not something an eye can catch.
    spans: std::cell::RefCell<Vec<(String, egui::Rect)>>,
    /// The scrubber, when the report is being shown anonymised.
    ///
    /// Menu labels name paths — `open /home/you/…` — and are built from the
    /// TRUTH, because that is what the command has to act on. Shown as-is they
    /// put the real path on screen beside a row that reads `<home>/…`, which
    /// is the anonymising quietly not working.
    scrub: std::cell::RefCell<Option<crate::anon::Scrubber>>,
    /// Rows kept as buttons above the report, by where they were drawn.
    buttons: std::cell::RefCell<Vec<crate::uistate::Button>>,
    /// Every actionable row the report drew, refilled each frame.
    ///
    /// A row exists only while its section is drawing it, and the buttons sit
    /// ABOVE the report — so a button is made from what went past on the last
    /// frame. One frame behind is invisible, and the alternative is every
    /// section building its rows twice: once to be drawn, once to be found.
    seen: std::cell::RefCell<Vec<Row>>,
}

impl Board {
    pub(crate) fn new(
        remembered: std::collections::BTreeMap<String, bool>,
        pin: Option<String>,
        buttons: Vec<crate::uistate::Button>,
    ) -> Self {
        Board {
            remembered: std::cell::RefCell::new(remembered),
            pin: std::cell::RefCell::new(pin),
            pinning: std::cell::Cell::new(false),
            filtering: std::cell::Cell::new(false),
            spans: std::cell::RefCell::new(Vec::new()),
            scrub: std::cell::RefCell::new(None),
            buttons: std::cell::RefCell::new(buttons),
            seen: std::cell::RefCell::new(Vec::new()),
        }
    }

    /// Remember where a section was drawn, for the heading that follows the
    /// scroll and the menu that jumps between them.
    ///
    /// One caller: the loop in `Inspector::body`. It used to be `section_open`
    /// plus two by hand, and the sections that were neither — the three that
    /// build their own header to carry a live count — simply had no record,
    /// which is why the heading went blank inside Environment.
    fn spanned(&self, title: &str, from: f32, to: f32) {
        self.spans.borrow_mut().push((
            title.to_string(),
            egui::Rect::from_min_max(egui::pos2(0.0, from), egui::pos2(f32::INFINITY, to)),
        ));
    }

    /// Every section drawn last frame, in order, for a menu to offer.
    pub(crate) fn sections(&self) -> Vec<(String, f32)> {
        self.spans
            .borrow()
            .iter()
            .map(|(title, rect)| (title.clone(), rect.min.y))
            .collect()
    }

    /// The section a given height is inside, if any.
    ///
    /// The LAST one that starts above the line: sections are drawn in order,
    /// so the one you are inside is the last that began before where you are
    /// looking.
    fn section_at(&self, y: f32) -> Option<String> {
        self.spans
            .borrow()
            .iter()
            .rfind(|(_, rect)| rect.min.y <= y && rect.max.y > y)
            .map(|(title, _)| title.clone())
    }

    fn take_spans(&self) -> Vec<(String, egui::Rect)> {
        std::mem::take(&mut *self.spans.borrow_mut())
    }

    /// What to show for a string that may name a real path.
    fn shown(&self, text: &str) -> String {
        match &*self.scrub.borrow() {
            Some(s) => s.text(text),
            None => text.to_string(),
        }
    }

    /// Is this row kept as a button?
    fn is_button(&self, section: &str, label: &str) -> bool {
        self.buttons
            .borrow()
            .iter()
            .any(|b| b.section == section && b.label == label)
    }

    /// Add or drop a button, whichever the row is not already.
    fn toggle_button(&self, section: &str, label: &str) {
        let mut buttons = self.buttons.borrow_mut();
        if let Some(at) = buttons
            .iter()
            .position(|b| b.section == section && b.label == label)
        {
            buttons.remove(at);
        } else {
            buttons.push(crate::uistate::Button {
                section: section.to_string(),
                label: label.to_string(),
            });
        }
    }

    fn buttons(&self) -> Vec<crate::uistate::Button> {
        self.buttons.borrow().clone()
    }

    /// Remember a row so a button can be made of it.
    ///
    /// Called as rows are drawn, and — where a section builds rows it may not
    /// draw — as they are built. A button whose row only exists once its
    /// section has been opened would be a button that stops working when you
    /// tidy up.
    fn record(&self, section: &str, mut row: Row) {
        row.section = section.to_string();
        row.pinned = self.is_button(section, &row.label);
        self.seen.borrow_mut().push(row);
    }

    /// Remember several at once, for a section that builds its rows before
    /// deciding whether to draw them.
    fn record_all<'a>(&self, section: &str, rows: impl IntoIterator<Item = &'a Row>) {
        for row in rows {
            self.record(section, row.clone());
        }
    }

    /// The rows the last frame drew, for the buttons to be made of.
    fn take_seen(&self) -> Vec<Row> {
        std::mem::take(&mut *self.seen.borrow_mut())
    }

    /// Whether this section belongs to the pass being drawn.
    ///
    /// The pinned section draws in the pinned pass and nowhere else; every
    /// other section draws in the body pass and nowhere else. A title that
    /// nothing can pin — the three headings carrying a live count — is simply
    /// never the pinned one, so it falls out as "body pass only" for free.
    pub(crate) fn drawing(&self, title: &str) -> bool {
        (self.pin.borrow().as_deref() == Some(title)) == self.pinning.get()
    }

    fn is_pinned(&self, title: &str) -> bool {
        self.pin.borrow().as_deref() == Some(title)
    }

    fn set_pin(&self, title: Option<&str>) {
        *self.pin.borrow_mut() = title.map(str::to_string);
    }

    fn pin(&self) -> Option<String> {
        self.pin.borrow().clone()
    }

    fn snapshot(&self) -> std::collections::BTreeMap<String, bool> {
        self.remembered.borrow().clone()
    }
}

pub(crate) fn section(
    ui: &mut egui::Ui,
    title: &str,
    board: &Board,
    body: impl FnOnce(&mut egui::Ui),
) {
    section_open(ui, title, true, board, body);
}

/// A section that starts open only if it has something to say.
///
/// **Collapse by relevance, not uniformly.** Tabs would make you choose what
/// to look at before knowing what is wrong, which is the opposite of a filter
/// over everything; collapsing everything makes the first thing you see a list
/// of words rather than an answer. So the page shortens itself: a section with
/// a `concern` opens, one that is pure background does not.
///
/// egui remembers what you toggle for the rest of the session, so this only
/// decides where each section starts.
pub(crate) fn section_open(
    ui: &mut egui::Ui,
    title: &str,
    open: bool,
    board: &Board,
    body: impl FnOnce(&mut egui::Ui),
) {
    // A remembered choice beats relevance; relevance decides the rest.
    let default = board.remembered.borrow().get(title).copied().unwrap_or(open);
    // While filtering, forced rather than defaulted: `default_open` only
    // applies the first time egui sees a header, so a section shut before the
    // filter was typed stays shut and swallows its own matches.
    let forced = board.filtering.get().then_some(true);
    let response = egui::CollapsingHeader::new(title)
        .default_open(default)
        .open(forced)
        .show(ui, body);

    // Right click to pin, on the heading. A left click already toggles the
    // section, and stealing that for pinning would make the common gesture
    // the rare one.
    let pinned = board.is_pinned(title);
    egui::Popup::context_menu(&response.header_response)
        .id(egui::Id::new(("pin", title)))
        .show(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            let label = if pinned { "unpin" } else { "keep above the report" };
            if ui.button(label).clicked() {
                board.set_pin((!pinned).then_some(title));
            }
        });

    // `default_open` only applies the first time egui sees this header, so
    // afterwards its state IS the reader's. A state that differs from what we
    // asked for is therefore something they did, and worth keeping.
    // Not while forced: the filter opened it, not the reader, and recording
    // that would leave every section pinned open once the filter cleared.
    let now = response.openness > 0.5;
    if forced.is_none() && now != default {
        board.remembered.borrow_mut().insert(title.to_string(), now);
    }
}

/// A section of label/value rows that disappears entirely when the filter
/// excludes all of them.
///
/// Rendering an empty section is worse than useless: a filter matching nothing
/// left every heading on screen, which read as "the filter did not work".
fn rows_section(
    ui: &mut egui::Ui,
    title: &str,
    filter: &str,
    rows: &[Row],
    mono: bool,
    open: bool,
    board: &Board,
) -> Option<Act> {
    rows_section_with(ui, title, filter, rows, mono, open, board, |_| {})
}

/// The same, with something else of the section's own to draw underneath.
///
/// Underneath and INSIDE, which is the point: whatever a section wants to add
/// belongs behind its own header, so shutting the section puts it away too.
#[allow(clippy::too_many_arguments)]
fn rows_section_with(
    ui: &mut egui::Ui,
    title: &str,
    filter: &str,
    rows: &[Row],
    mono: bool,
    open: bool,
    board: &Board,
    tail: impl FnOnce(&mut egui::Ui),
) -> Option<Act> {
    let kept: Vec<&Row> = rows.iter().filter(|r| r.matches(filter)).collect();
    if kept.is_empty() {
        return None;
    }
    let mut act = None;
    section_open(ui, title, open, board, |ui| {
        grid(ui, title, 2, |ui| {
            for (index, row) in kept.iter().enumerate() {
                label_cell(ui, &row.label);
                if mono {
                    if let Some(a) = value_menu(ui, title, index, row, board) {
                        act = Some(a);
                    }
                } else {
                    ui.add(egui::Label::new(&row.display));
                }
                ui.end_row();
            }
        });
        tail(ui);
    });
    act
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
/// Room kept for the vertical scrollbar.
///
/// `available_width()` is measured before egui knows whether the scrollbar
/// will be there, so a wrapping width computed from it overruns the right edge
/// by exactly the scrollbar whenever one appears. Reserving it always costs a
/// few pixels and removes a whole class of "cut off at the edge".
const SCROLLBAR: f32 = 20.0;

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
    let fixed = LABEL_WIDTH * (columns.saturating_sub(1)) as f32
        + GAP * columns as f32
        + SCROLLBAR;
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
    let cut = ui.style().wrap_mode == Some(egui::TextWrapMode::Truncate);
    let r = ui.add(egui::Label::new(egui::RichText::new(text).monospace()));
    if cut {
        r.on_hover_text(text);
    }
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
fn copyable(ui: &mut egui::Ui, label: &str, value: &str, runnable: bool) -> Option<Act> {
    let mut act = None;
    ui.horizontal(|ui| {
        ui.add_sized([150.0, 18.0], egui::Label::new(egui::RichText::new(label).weak()));
        if ui.button("copy").clicked() {
            ui.ctx().copy_text(value.to_string());
        }
        if runnable && ui.button("run").clicked() {
            act = Some(Act::Run(value.to_string()));
        }
    });
    indented(ui, |ui| {
        mono_wrapped(ui, value);
    });
    act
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
#[cfg(test)]
mod window {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::NodeT;

    /// A snapshot of a recorded launch — Hades under Proton in the Steam
    /// Linux Runtime. Never the machine running the test.
    fn recorded() -> Snapshot {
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
            "open winetricks",
            "open oversteer",
            // A toggle now, showing its state rather than its next action.
            "with the game",
            "stop and open",
            "  Continue and watch  ",
        ] {
            assert!(
                labels.iter().any(|l| l == expected),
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

#[cfg(test)]
mod tests {
    use super::*;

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
    light: bool,
) -> Watched {
    let pid = child.id();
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
            .with_title("stlx — running"),
        ..Default::default()
    };

    let mut target = String::new();
    let mut said: Option<(bool, String)> = None;
    // Read on a press, then kept: walking every process and its maps is
    // cheap once and pointless sixty times a second. Refreshed by pressing
    // again, which is also how you ask "has it loaded that yet".
    let mut processes: Option<Vec<crate::engine::running::Process>> = None;
    let mut loaded: Option<Vec<String>> = None;
    let mut nice = String::new();
    let mut cpus = String::new();
    let mut applied: Option<(bool, String)> = None;

    let _ = eframe::run_ui_native("stlx — running", options, move |ui, _frame| {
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
                ui.heading(if done {
                    "The game has ended."
                } else {
                    "The game is running."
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

                    if let Some(found) = &processes {
                        ui.add_space(6.0);
                        process_table(ui, found);
                    }
                    if let Some(all) = &loaded
                        && !all.is_empty()
                    {
                        ui.add_space(10.0);
                        ui.weak(format!("{} DLLs loaded between them", all.len()));
                        dll_table(ui, all);
                    }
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
fn process_table(ui: &mut egui::Ui, found: &[crate::engine::running::Process]) {
    use egui_extras::{Column, TableBuilder};

    // Measured, never a constant: the font size is the user's setting, and a
    // row height guessed at 18px clips its own text the moment they enlarge it.
    let row = ui.text_style_height(&egui::TextStyle::Monospace);
    TableBuilder::new(ui)
        .id_salt("processes")
        .striped(true)
        // Inline rather than scrolled — see above.
        .vscroll(false)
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
fn dll_table(ui: &mut egui::Ui, all: &[String]) {
    use egui_extras::{Column, TableBuilder};

    let row = ui.text_style_height(&egui::TextStyle::Monospace);
    TableBuilder::new(ui)
        .id_salt("dlls")
        .striped(true)
        .auto_shrink([false, false])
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
            .build_ui(move |ui| process_table(ui, &found));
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
            .build_ui(move |ui| dll_table(ui, &all));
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

/// The small amount of styling that makes egui's defaults look deliberate.
///
/// **Spacing and size, not colours or a theme.** The defaults are built for
/// a debug overlay squeezed into a corner of a game, which is exactly what
/// somebody said this looked like — and the fix is not decoration, it is the
/// room between things and the size of what you press. Left at defaults:
/// every colour, so light and dark keep working, and every shape, so nothing
/// here has to be maintained against egui's own changes.
fn presentable(ui: &mut egui::Ui) {
    let spacing = &mut ui.style_mut().spacing;
    spacing.item_spacing = egui::vec2(10.0, 8.0);
    spacing.button_padding = egui::vec2(10.0, 5.0);
    spacing.interact_size.y = 26.0;
    spacing.indent = 20.0;
}

/// Apply nice and CPUs to every process in the tree, and say what happened.
///
/// **Only the tree.** Nothing here can name a pid that was not read out of
/// the game's own descendants a moment ago, which is what keeps a control
/// that changes running processes from being a control that changes any
/// running process.
fn apply_to_tree(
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
fn exited(pid: u32) -> bool {
    // SAFETY: signal 0 delivers nothing; it only reports whether the process
    // exists and is signallable.
    unsafe { libc::kill(pid as i32, 0) != 0 }
}

/// Hand a command to the launcher service running beside the game.
///
/// A `.exe` goes through the same Proton this launch used, because inside the
/// container that is what runs Windows programs — and it is the same prefix,
/// so an injector finds the game's wineserver rather than a fresh one.
fn launch_inside(inside: &Inside, target: &str) -> (bool, String) {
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
fn ago_secs(secs: u64) -> String {
    match secs {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m {}s", s / 60, s % 60),
        s => format!("{}h {}m", s / 3600, (s % 3600) / 60),
    }
}
