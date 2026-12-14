//! A row, the commands that apply to one, and the menu they appear in.

use super::*;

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
pub(crate) struct Row {
    pub(crate) label: String,
    pub(crate) display: String,
    pub(crate) value: Value,
    /// Which section drew it, and whether it is kept as a button.
    ///
    /// Filled in by `value_menu`, which is the one place that knows both —
    /// every actionable row in the window passes through it. A row cannot be
    /// constructed knowing this, and a command that offers to pin one has to
    /// know where it was.
    pub(crate) section: String,
    pub(crate) pinned: bool,
    /// Why this row is worth noticing, when it is.
    ///
    /// **On the row, not at the foot of the section.** Facts collected their
    /// warnings and drew them all together underneath, which meant reading
    /// "this one wins and the global file below is not read" with no way to
    /// tell which "this one" was meant — and somebody had to say out loud that
    /// the orange note belonged up beside the wine version. A warning is about
    /// one line; it goes under that line.
    ///
    /// Only where the failure mode is known. A row that carries a concern
    /// because something might conceivably go wrong is a row that teaches
    /// people to ignore orange text.
    pub(crate) concern: Option<String>,
    /// Where this row's subject is documented, when the fact said (see
    /// `Fact::docs`). Wins over the lookup by variable name or label.
    pub(crate) docs: Option<String>,
}

#[derive(Clone)]
pub(crate) enum Value {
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
    /// Somewhere a file COULD go, and has not been put.
    ///
    /// Its own variant rather than a `Path` that happens not to exist, for the
    /// same reason `Note` is not a `Text`: the commands have to differ. "Open
    /// this file" must not be offered for a file that is not there, and
    /// "create it" must not be offered for one that is.
    ///
    /// `example` is a file on this machine worth starting from — MangoHud
    /// ships four hundred annotated lines of one. Truthful, like `path`.
    Place {
        path: std::path::PathBuf,
        example: Option<std::path::PathBuf>,
    },
    /// An environment variable, and what may be done about it.
    Var { key: String, value: String, settable: Settable },
    /// A program that would go in FRONT of the launch, and whether it does.
    ///
    /// Not a `Var`: a wrapper is not set to a value, it is in the list or it
    /// is not, so there is one command and it goes both ways.
    Wrap { program: String, applied: bool },
    /// A game controller by its `0xVVVV/0xPPPP`, and the settings scope that
    /// hides it, if one does. See `engine::hide_devices`.
    Device { id: String, hidden: Option<crate::render::edit::Scope> },
}

impl Row {
    /// Whether a command on this row writes stlx's settings: a variable that
    /// can be promoted, swapped or removed, a wrapper, a controller to hide.
    ///
    /// What earns the coloured underline (`widgets::settable_mark`). Every
    /// value has a menu, so the menu cannot be what marks these; the mark
    /// says "this one you can change", which a read-only report otherwise
    /// gives no sign of.
    pub(crate) fn configurable(&self) -> bool {
        match &self.value {
            Value::Var { settable, .. } => *settable != Settable::No,
            Value::Wrap { .. } | Value::Device { .. } => true,
            _ => false,
        }
    }

    /// The path this row denotes, if it denotes one.
    ///
    /// `Path` says so outright. A `Var` is a string and its type cannot say —
    /// but testing the TRUTHFUL value for an absolute path that exists is a
    /// test, not the old guess at rendered text, and it keeps "open the folder
    /// this variable points at" working.
    pub(crate) fn as_path(&self) -> Option<&std::path::Path> {
        match &self.value {
            Value::Path(p) => Some(p),
            // A place has a path too, and the folder it names usually exists —
            // which is what "open the folder it is in" needs. The commands
            // that want a FILE test for one, so they exclude it by themselves.
            Value::Place { path, .. } => Some(path),
            Value::Var { value, .. } => {
                let p = std::path::Path::new(value);
                (p.is_absolute() && p.exists()).then_some(p)
            }
            Value::Text | Value::Note | Value::Wrap { .. } | Value::Device { .. } => None,
        }
    }

    /// The file this row says is missing, and what to start it from.
    ///
    /// `None` once the file is there: at that point creating it would mean
    /// overwriting somebody's configuration, which nothing here may do.
    pub(crate) fn as_place(&self) -> Option<(&std::path::Path, Option<&std::path::Path>)> {
        match &self.value {
            Value::Place { path, example } if !path.exists() => {
                Some((path, example.as_deref()))
            }
            _ => None,
        }
    }

    pub(crate) fn text(label: impl Into<String>, display: impl Into<String>) -> Self {
        Row::new(label, display, Value::Text)
    }

    pub(crate) fn note(label: impl Into<String>, display: impl Into<String>) -> Self {
        Row::new(label, display, Value::Note)
    }

    /// A row whose value is a real path. `display` may be anonymised; `path`
    /// must not be, or the actions operate on a place that does not exist.
    pub(crate) fn path(
        label: impl Into<String>,
        display: impl Into<String>,
        path: impl Into<std::path::PathBuf>,
    ) -> Self {
        Row::new(label, display, Value::Path(path.into()))
    }

    /// A row whose value is a path with nothing at it yet.
    pub(crate) fn place(
        label: impl Into<String>,
        display: impl Into<String>,
        path: impl Into<std::path::PathBuf>,
        example: Option<std::path::PathBuf>,
    ) -> Self {
        Row::new(label, display, Value::Place { path: path.into(), example })
    }

    /// A row offering to put a program in front of the launch.
    pub(crate) fn wrap(
        label: impl Into<String>,
        display: impl Into<String>,
        program: &str,
        applied: bool,
    ) -> Self {
        Row::new(label, display, Value::Wrap { program: program.to_string(), applied })
    }

    pub(crate) fn var(key: &str, display: impl Into<String>, value: &str, settable: Settable) -> Self {
        Row::new(
            key,
            display,
            Value::Var { key: key.to_string(), value: value.to_string(), settable },
        )
    }

    pub(crate) fn new(label: impl Into<String>, display: impl Into<String>, value: Value) -> Self {
        Row {
            label: label.into(),
            display: display.into(),
            value,
            section: String::new(),
            pinned: false,
            concern: None,
            docs: None,
        }
    }

    /// Attach where to read about this row. `None` leaves it alone.
    pub(crate) fn documented(mut self, url: Option<&str>) -> Self {
        if let Some(url) = url {
            self.docs = Some(url.to_string());
        }
        self
    }

    /// Attach the reason this row matters. `None` leaves it alone, so a
    /// caller with an `Option` in hand does not need a branch.
    pub(crate) fn worrying(mut self, concern: Option<impl Into<String>>) -> Self {
        if let Some(c) = concern {
            self.concern = Some(c.into());
        }
        self
    }

    /// The filter reads the concern too. A section is often searched for the
    /// word in its warning — "cramped", "shader" — and a filter that hid the
    /// row whose warning matched would be a filter working against the reason
    /// somebody typed into it.
    pub(crate) fn matches(&self, filter: &str) -> bool {
        matches(filter, &[&self.label, &self.display, self.concern.as_deref().unwrap_or("")])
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
pub(crate) struct Command {
    /// Pressed while the row has keyboard focus.
    pub(crate) key: egui::Key,
    pub(crate) label: fn(&Row) -> Option<String>,
    pub(crate) act: fn(&Row) -> Option<Act>,
}

pub(crate) const COMMANDS: &[Command] = &[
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
        act: |r| docs_of(r).map(Act::Open),
    },
    // The one command that writes outside stlx's own config, and it writes to
    // a path the report is already showing you as empty. It never overwrites:
    // `as_place` stops answering the moment the file is there.
    Command {
        key: egui::Key::N,
        label: |r| {
            r.as_place().map(|(_, example)| match example {
                Some(_) => "create it from the example, and open it".to_string(),
                None => "create it and open it".to_string(),
            })
        },
        act: |r| {
            r.as_place()
                .map(|(path, example)| Act::Create(path.to_path_buf(), example.map(Into::into)))
        },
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
            // The same key, because it is the same gesture: put this in
            // settings, or take it back out.
            Value::Wrap { program, applied } => Some(if *applied {
                format!("stop running this launch through {program}")
            } else {
                format!("run this launch through {program}")
            }),
            _ => None,
        },
        act: |r| match &r.value {
            Value::Var { key, value, settable: Settable::Theirs | Settable::Offer } => {
                Some(Act::Promote(key.clone(), value.clone()))
            }
            Value::Wrap { program, .. } => Some(Act::Wrap(program.clone())),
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
    // A setting, like a wrapper: the same press takes it back off, from the
    // scope that put it there.
    Command {
        key: egui::Key::H,
        label: |r| match &r.value {
            Value::Device { hidden: None, .. } => Some("hide it from this game".to_string()),
            Value::Device { hidden: Some(crate::render::edit::Scope::Game), .. } => {
                Some("let this game see it again".to_string())
            }
            Value::Device { hidden: Some(_), .. } => {
                Some("let games see it again (hidden for every game)".to_string())
            }
            _ => None,
        },
        act: |r| match &r.value {
            Value::Device { id, hidden } => Some(Act::Hide(id.clone(), *hidden)),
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
pub(crate) fn docs_of(row: &Row) -> Option<String> {
    if let Some(url) = &row.docs {
        return Some(url.clone());
    }
    if let Value::Var { key, .. } = &row.value
        && let Some(url) = crate::hints::docs_for(key)
    {
        return Some(url.to_string());
    }
    crate::hints::tool_docs(&row.label).map(str::to_string)
}

/// The command a button on this row would run, and what it is called.
///
/// The same lookup the strip uses, so the entry offering to make a button and
/// the button it makes cannot name different things — the rule `COMMANDS`
/// already lives by, applied one level up.
///
/// `None` means a button here would do nothing worth a press, and the offer to
/// make one is withheld rather than producing a button that never appears.
pub(crate) fn button_action(row: &Row) -> Option<(&'static Command, String)> {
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
pub(crate) const BUTTON_ORDER: &[egui::Key] = &[
    egui::Key::K,
    // Before remove: swapping is the reversible one, and it is the reason a
    // setting gets kept as a button at all — one press to try the other value.
    egui::Key::S,
    egui::Key::R,
    egui::Key::H,
    egui::Key::O,
    egui::Key::F,
    egui::Key::D,
    egui::Key::W,
];

/// What a row lets you do to settings, if anything.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Settable {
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
pub(crate) fn value_menu(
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
    if row.configurable() {
        super::widgets::settable_mark(ui, response.rect);
    }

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
                    let shown = board.shown(&label);
                    // The key beside the name, so the keyboard is
                    // discoverable from the same place the mouse is.
                    let entry = ui.button(format!("{shown}   {:?}", cmd.key));
                    let entry = match (cmd.act)(row).as_ref().and_then(|a| reaches(a, board)) {
                        Some(target) => entry.on_hover_text(target),
                        None => entry,
                    };
                    if entry.clicked() {
                        act = (cmd.act)(row);
                    }
                }
            });
        });
    act
}

/// Where a command would actually take you, for a hover.
///
/// **Derived from the action, not from a column in `COMMANDS`.** "open
/// documentation" is a fine label until you want to know *which* page, and
/// putting the URL in the label makes a mess of a pinned button reading
/// `openvr: open documentation https://…`. The answer is the same for every
/// command that leaves this window: show what it will reach, and get it from
/// the thing it will reach it with, so it cannot say one and do another.
///
/// Through `shown`, because these are truthful paths and the report may be
/// anonymised. A URL passes through untouched.
pub(crate) fn reaches(act: &Act, board: &Board) -> Option<String> {
    match act {
        Act::Open(target) | Act::Run(target) => Some(board.shown(target)),
        _ => None,
    }
}

/// The directory a path lives in, if it is there.
///
/// Now takes a `Path` rather than a rendered string, so the guessing is gone:
/// no colon-splitting for `LD_LIBRARY_PATH`, no "does it start with a slash",
/// no first-whitespace-token for a chain row. The caller said it was a path.
pub(crate) fn folder_of(path: &std::path::Path) -> Option<String> {
    let dir = if path.is_dir() { path } else { path.parent()? };
    dir.is_dir().then(|| dir.to_string_lossy().into_owned())
}

/// What a command is called when no row makes it applicable.
pub(crate) fn generic_label(cmd: &Command) -> String {
    match cmd.key {
        egui::Key::O => "open this file".to_string(),
        egui::Key::F => "open the folder it is in".to_string(),
        egui::Key::D => "copy the folder path".to_string(),
        egui::Key::W => "open its documentation".to_string(),
        egui::Key::N => "create this file".to_string(),
        egui::Key::B => "keep this row as a button".to_string(),
        egui::Key::S => "swap it with the value set aside".to_string(),
        egui::Key::K => "keep this variable in settings".to_string(),
        egui::Key::R => "remove this variable from settings".to_string(),
        egui::Key::H => "hide this controller from the game".to_string(),
        _ => "—".to_string(),
    }
}
