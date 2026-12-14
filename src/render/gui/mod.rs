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
//!
//! One thing it writes that is NOT stlx's config: a configuration file for
//! something else, at a path the report is already showing as empty, on an
//! explicit press, and never over a file that exists. See `Act::Create`. The
//! rule it is narrow against is "do not surprise anybody", and a file being
//! made where the report just said there is none is not a surprise.

use crate::render::edit;
use crate::snapshot::{EnvVar, Snapshot};
use eframe::egui;
use std::path::PathBuf;

// One window per subject, because there turned out to be four unrelated
// things in here and only one of them is the report. The running window
// proved it: it owns an eframe run of its own, so nothing in it was reachable
// from the report's harness, and its first tests had to be written against two
// functions that take a bare `&mut Ui`. That was visible from the outside long
// before it was visible in the source.
//
//   report   the twenty sections, and the `Inspector` that holds them
//   rows     a row, the commands that apply to one, and its menu
//   board    what the reader arranged: open, shut, pinned, filtered, kept
//   watch    the second window, open while the game is
//   gate     the third: a question asked BEFORE a launch
//   launch   starting something that is not this process
//   widgets  egui pieces that know nothing about launches
mod board;
mod gate;
mod launch;
mod report;
mod rows;
#[cfg(test)]
mod tests;
mod watch;
mod widgets;

// Everything below is one window; the split is by subject, not by interface.
// The two `pub` lines are the parts `main` and the editor reach for.
pub use {gate::*, watch::*};
pub(crate) use {board::*, launch::*, report::*, rows::*, widgets::*};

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
    /// Start the launch Steam asked for, with nothing stlx does applied.
    ///
    /// Not a cancellation and not a failure: the game starts, which is what
    /// the cardinal rule is about. What is skipped is our own contribution —
    /// the variables, the wrappers, the swapped compat tool — so that "is it
    /// my settings or the game" is one press rather than an evening of
    /// commenting lines out of a config file.
    Original,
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
    /// How to work out what this launch becomes, from a config that has just
    /// changed.
    ///
    /// The report is the launch as it was resolved before this window opened.
    /// Edit something and it stops being that — everywhere at once. A variable
    /// set aside is still in the Environment section, still mirrored in the VR
    /// section's xrizer rows, still counted in the heading; the reader presses
    /// a button, is told it was saved, and the page in front of them does not
    /// move. Marking each stale row would be a rule per section and a new way
    /// to be wrong; resolving the launch again is the same work the launcher
    /// already does before every run, and the window can afford it — see
    /// `Inspector::resolved` for the one case where it cannot.
    ///
    /// A closure rather than the ingredients, because the ingredients are the
    /// original command, the redaction flag and the errors belonging to this
    /// run — `main`'s, none of them anything this window should hold.
    ///
    /// `None` for a window with no launch behind it. A stored snapshot is a
    /// record of something that already happened, and re-resolving it would
    /// quietly replace the past with the present.
    #[allow(clippy::type_complexity)]
    pub resolve: Option<Box<dyn Fn(&crate::config::Config) -> Snapshot>>,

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
pub(crate) enum Act {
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
    /// Make a configuration file that is not there, and open it.
    ///
    /// The second path is an example on this machine to copy from. This is the
    /// only thing the window writes outside stlx's own config, and it is
    /// narrow on purpose: a path the report is already showing as empty, on an
    /// explicit press, and never over an existing file.
    Create(PathBuf, Option<PathBuf>),
    /// Put a program in front of this launch, or take it back out.
    Wrap(String),
    /// Run a reconstructed command. `Review` only — see `perform`.
    Run(String),
    /// Hide a controller (`None`: for this game), or stop hiding it from the
    /// scope that does. See `engine::hide_devices`.
    Hide(String, Option<crate::render::edit::Scope>),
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
