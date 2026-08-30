//! The editing surface: stlx's own settings for one game.
//!
//! Separate from `gui.rs` because it is the one part of the window that is
//! *not* a view of the snapshot. Everything else renders what happened; this
//! renders an intention, and the two answer to different rules.
//!
//! **Scope is never implicit.** Every edit says whether it lands on this game
//! or on every game, because "am I setting this just for this game, or
//! globally?" is the first question in spec §1 and the reason the project
//! exists. A UI that quietly picks one recreates the problem it was built for.

use crate::config::{Config, Settings};
use crate::hints::{Hint, Kind};
use crate::render::gui::{grid, matches, section};
use eframe::egui;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    Game,
    Default,
}

impl Scope {
    pub fn label(self) -> &'static str {
        match self {
            Scope::Game => "this game",
            Scope::Default => "every game",
        }
    }

    pub fn other(self) -> Scope {
        match self {
            Scope::Game => Scope::Default,
            Scope::Default => Scope::Game,
        }
    }
}

/// What a scope change did, or why it did not.
#[derive(Debug, PartialEq, Eq)]
pub enum Moved {
    Ok,
    /// The other scope already sets this to something else. Refused rather
    /// than overwritten — the two values are two decisions, and silently
    /// discarding one is the exact damage this tool exists to prevent.
    Blocked { existing: String },
    /// Nothing there to move.
    Nothing,
}

// ---------------------------------------------------------------- pure edits
//
// The config mutations live outside the widgets so they can be tested without
// a window, and so a misplaced click cannot mean a subtly wrong config.

fn scoped<'a>(config: &'a mut Config, key: &str, scope: Scope) -> &'a mut Settings {
    match scope {
        Scope::Default => &mut config.defaults,
        Scope::Game => config.games.entry(key.to_string()).or_default(),
    }
}

pub fn get<'a>(config: &'a Config, key: &str, scope: Scope) -> Option<&'a Settings> {
    match scope {
        Scope::Default => Some(&config.defaults),
        Scope::Game => config.games.get(key),
    }
}

pub fn set_env(config: &mut Config, game: &str, scope: Scope, key: &str, value: &str) {
    scoped(config, game, scope).env.insert(key.to_string(), value.to_string());
}

/// Put a program in front of the launch, or take it back out.
///
/// **One gesture in both directions, like every other edit here.** A wrapper
/// is a thing you try — gamemode on, look, gamemode off — and two separate
/// commands for that would be two things to find rather than one to press
/// twice.
///
/// Appended rather than prepended: wrappers run outermost-first, and something
/// already in the list was put there deliberately and by hand, so a new one
/// goes inside it rather than in front of it.
///
/// Returns whether the program is now in the list, so the caller can say which
/// direction it just went.
pub fn toggle_wrapper(config: &mut Config, game: &str, scope: Scope, program: &str) -> bool {
    let settings = scoped(config, game, scope);
    match settings.wrappers.iter().position(|w| w == program) {
        Some(at) => {
            settings.wrappers.remove(at);
            prune(config, game);
            false
        }
        None => {
            settings.wrappers.push(program.to_string());
            true
        }
    }
}

pub fn unset_env(config: &mut Config, game: &str, scope: Scope, key: &str) {
    let settings = scoped(config, game, scope);
    settings.env.remove(key);
    // The value set aside goes too. "Remove" that left the other half behind
    // would leave a setting that is invisible in the launch and still in the
    // file — the exact state this whole feature exists to make visible.
    settings.alt.remove(key);
    prune(config, game);
}

/// Move a variable between scopes, keeping its value.
///
/// Not a remove plus an add at the call site: doing it in one place is what
/// guarantees the value survives, and losing a value while "just changing the
/// scope" is exactly the kind of quiet damage this tool exists to prevent.
pub fn move_env(config: &mut Config, game: &str, from: Scope, key: &str) -> Moved {
    let to = from.other();

    let Some(value) = get(config, game, from).and_then(|s| s.env.get(key)).cloned() else {
        return Moved::Nothing;
    };

    // Checked BEFORE removing anything. A move that finds a different value
    // waiting has two decisions in front of it and no way to know which one
    // was meant, so it makes neither.
    if let Some(existing) = get(config, game, to).and_then(|s| s.env.get(key))
        && *existing != value
    {
        return Moved::Blocked { existing: existing.clone() };
    }

    scoped(config, game, from).env.remove(key);
    scoped(config, game, to).env.insert(key.to_string(), value);
    prune(config, game);
    Moved::Ok
}

/// What a swap did, so the window can say it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Swapped {
    /// Now using this value. `None` means nothing is set at this scope any
    /// more, and whatever is underneath applies again.
    Now(Option<String>),
    /// Nothing on either side to swap.
    Nothing,
}

/// Exchange a variable's active value with the one set aside.
///
/// **One operation for both halves of the request.** Turning a setting off is
/// A-against-B where B happens to be nothing: the value moves aside, nothing
/// is active, and the swap back restores it. Two values is the same move with
/// something waiting on the other side. Writing it as one function is not
/// cleverness — it means "off" and "the other one" cannot drift apart, and the
/// button that does it has one behaviour to explain.
///
/// Scoped, like everything else here: swapping a game's setting says nothing
/// about the default underneath, which is exactly what makes "off" mean "let
/// the default apply" rather than "unset everywhere".
pub fn swap_env(config: &mut Config, game: &str, scope: Scope, key: &str) -> Swapped {
    let settings = scoped(config, game, scope);
    let active = settings.env.remove(key);
    let other = settings.alt.remove(key);

    if active.is_none() && other.is_none() {
        prune(config, game);
        return Swapped::Nothing;
    }

    if let Some(v) = &other {
        settings.env.insert(key.to_string(), v.clone());
    }
    if let Some(v) = active {
        settings.alt.insert(key.to_string(), v);
    }
    prune(config, game);
    Swapped::Now(other)
}

/// Set a value and keep the one it replaced as the other side.
///
/// **One call, so the order cannot be got wrong.** The first version took the
/// old value as an argument and left the caller to pass it at the right
/// moment; the first test written against it passed the value while it was
/// still the current one, and the function quietly did nothing. Reading the
/// previous value here means there is no moment to get wrong.
///
/// This is what makes the toggle need no second input box: the other side is
/// whatever you just replaced, which is exactly the value you want back when
/// an experiment turns out worse than what you had.
pub fn set_env_keeping_previous(
    config: &mut Config,
    game: &str,
    scope: Scope,
    key: &str,
    value: &str,
) {
    let previous = get(config, game, scope).and_then(|s| s.env.get(key)).cloned();
    set_env(config, game, scope, key, value);

    // Nothing worth keeping if it did not change, or if there was nothing
    // there — an empty other side is what "off" already means.
    if let Some(previous) = previous.filter(|p| p != value && !p.is_empty()) {
        scoped(config, game, scope).alt.insert(key.to_string(), previous);
    }
}

/// Add or remove a program from "opens with the game", at this scope.
///
/// A toggle, like the row commands: the caller does not have to know which
/// direction it is going, and the two directions cannot disagree about what
/// counts as "already there".
pub fn toggle_with_game(config: &mut Config, game: &str, scope: Scope, program: &str) -> bool {
    let settings = scoped(config, game, scope);
    match settings.with_game.iter().position(|p| p == program) {
        Some(at) => {
            settings.with_game.remove(at);
            prune(config, game);
            false
        }
        None => {
            settings.with_game.push(program.to_string());
            true
        }
    }
}

/// Drop a game's section once it holds nothing.
///
/// An empty `[games.440]` is harmless but it is also a lie: it says somebody
/// configured this game. Removing the last setting should leave no trace.
fn prune(config: &mut Config, game: &str) {
    if config.games.get(game).is_some_and(|s| *s == Settings::default()) {
        config.games.remove(game);
    }
}

/// Comma-separated tokens, whitespace forgiven.
pub fn tokens(value: &str) -> Vec<&str> {
    value.split(',').map(str::trim).filter(|t| !t.is_empty()).collect()
}

/// Is this value on?
///
/// Proton, DXVK and wine all read "set to something truthy", and people write
/// that half a dozen ways. `PROTON_NO_ESYNC=0` means off everywhere, and a
/// checkbox that showed it as on would be actively misleading.
pub fn is_on(value: &str) -> bool {
    !matches!(value.trim().to_ascii_lowercase().as_str(), "" | "0" | "false" | "off" | "no")
}

// ------------------------------------------------------------------ widgets

pub struct Editor {
    pub key: String,
    /// Shown in the section header.
    ///
    /// "Set for every game" implies a file somewhere, and a UI that offers the
    /// choice without ever naming the file leaves someone wondering where
    /// their setting went. Naming it is one line and answers the question.
    pub config_path: std::path::PathBuf,
    /// Where new settings land.
    pub scope: Scope,
    /// The variable the add row is composing, and its value so far.
    pub adding: Option<String>,
    pub add_value: String,
    /// Details expanded, by variable name.
    pub expanded: std::collections::BTreeSet<String>,
    /// Why the last scope change did nothing.
    pub refused: Option<String>,
}

/// What to store for a field somebody may still be typing into.
///
/// **Verbatim while typing, trimmed when they leave.**
///
/// This field reads its own value back out of the config on the next frame,
/// so trimming on every keystroke deleted the space a fraction of a second
/// after it was pressed — and the word after it could never be started.
/// Reported as "the controller input box does not seem to be accepting
/// spaces": it was accepting them and then removing them.
///
/// The trim still has to happen, because a name stored with a trailing space
/// matches nothing. It happens once, when the field is done with, which is the
/// only moment a trailing space is certainly not part of something unfinished.
fn still_typing(text: &str, typing: bool) -> Option<String> {
    if text.trim().is_empty() {
        return None;
    }
    Some(if typing { text.to_string() } else { text.trim().to_string() })
}

impl Editor {
    pub fn new(key: String, config_path: std::path::PathBuf) -> Self {
        Editor {
            key,
            config_path,
            scope: Scope::Game,
            adding: None,
            add_value: String::new(),
            expanded: Default::default(),
            refused: None,
        }
    }

    /// Draw the settings section. Returns true if `config` was changed.
    ///
    /// `scrub` is `Some` when the window is anonymised. This section renders
    /// CONFIG rather than the snapshot, so it never passed through the
    /// pre-scrubbed copy the other sections use — and cheerfully printed
    /// `/home/you/.config/stlx/config.toml` under an "anonymous" tick.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        config: &mut Config,
        filter: &str,
        scrub: Option<&crate::anon::Scrubber>,
        board: &crate::render::gui::Board,
    ) -> bool {
        let shown = |s: &str| match scrub {
            Some(sc) => sc.text(s),
            None => s.to_string(),
        };
        let mut changed = false;

        // Every configured variable, with the scope that holds it. Game scope
        // first because it is the one being looked at.
        let mut rows: Vec<Setting> = Vec::new();
        for scope in [Scope::Game, Scope::Default] {
            if let Some(s) = get(config, self.key.as_str(), scope) {
                rows.extend(s.env.iter().map(|(k, v)| Setting {
                    scope,
                    key: k.clone(),
                    value: Some(v.clone()),
                }));
                // Set aside, not deleted. Listing these is not a nicety: with
                // nothing in `env` the row would vanish and take the only
                // button that could bring it back with it, leaving a value
                // reachable solely by editing the file by hand.
                rows.extend(s.alt.keys().filter(|k| !s.env.contains_key(*k)).map(|k| {
                    Setting { scope, key: k.clone(), value: None }
                }));
            }
        }
        rows.sort_by(|a, b| (a.scope as u8, &a.key).cmp(&(b.scope as u8, &b.key)));
        rows.retain(|r| matches(filter, &[&r.key, r.value.as_deref().unwrap_or("")]));

        // Hidden entirely by a filter, like every other section — but never
        // hidden when there is nothing configured, because then this section
        // IS the way to configure something.
        if rows.is_empty() && !filter.is_empty() {
            return false;
        }

        // Counted up front: the closure below needs `config` mutably, so
        // anything read from it has to be read first.
        let counts = [
            (Scope::Game, get(config, self.key.as_str(), Scope::Game).map_or(0, |s| s.env.len())),
            (Scope::Default, get(config, self.key.as_str(), Scope::Default).map_or(0, |s| s.env.len())),
        ];

        section(ui, &format!("Settings ({})", rows.len()), board, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.weak("stlx's own file,");
                ui.weak(
                    egui::RichText::new(shown(&self.config_path.display().to_string()))
                        .monospace(),
                );
                ui.weak("— Steam's own settings are never touched.");
            });
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.label("new settings apply to");
                for (scope, n) in counts {
                    let text = format!("{} ({n})", scope.label());
                    if ui.selectable_label(self.scope == scope, text).clicked() {
                        self.scope = scope;
                    }
                }
            });
            ui.add_space(4.0);

            changed |= self.rows(ui, config, &rows, scrub);
            if let Some(why) = &self.refused {
                ui.colored_label(ui.visuals().warn_fg_color, why);
            }
            ui.add_space(6.0);
            changed |= self.add_row(ui, config);
            ui.add_space(6.0);
            changed |= self.gates(ui, config);
        });

        changed
    }

    fn rows(
        &mut self,
        ui: &mut egui::Ui,
        config: &mut Config,
        rows: &[Setting],
        scrub: Option<&crate::anon::Scrubber>,
    ) -> bool {
        if rows.is_empty() {
            ui.weak("Nothing set. Add one below, or promote a variable from Environment.");
            return false;
        }

        let mut changed = false;
        // Asked, not inferred. An earlier version probed the display closure
        // with a sample string to find out whether it was scrubbing, which is
        // the same guessing this codebase keeps removing.
        let scrubbed_view = scrub.is_some();
        let shown = |s: &str| match scrub {
            Some(sc) => sc.text(s),
            None => s.to_string(),
        };
        // Collected rather than applied inside the loop: mutating config while
        // iterating over what was read from it is how a list edits itself out
        // from under the cursor.
        let mut pending: Vec<Action> = Vec::new();

        grid(ui, "settings-env", 3, |ui| {
            for Setting { scope, key, value } in rows {
                let hint = crate::hints::lookup(key);
                ui.horizontal(|ui| {
                    ui.monospace(key);
                    if hint.is_some_and(|h| h.details.is_some()) {
                        let open = self.expanded.contains(key);
                        // Plain words, not arrows: egui's default font ships a
                        // narrow glyph set and "▾" came out as an empty box.
                        if ui.small_button(if open { "less" } else { "why?" }).clicked() {
                            if open {
                                self.expanded.remove(key);
                            } else {
                                self.expanded.insert(key.clone());
                            }
                        }
                    }
                });

                // Editing a scrubbed value would write the placeholder into
                // config, so an anonymised view shows the value read-only and
                // says why rather than offering a field that would lie.
                let Some(value) = value else {
                    // Set aside: nothing is being applied, so there is nothing
                    // to edit. The button on the right brings it back, and
                    // says which value it would bring.
                    ui.weak("not applied");
                    let other = get(config, self.key.as_str(), *scope)
                        .and_then(|s| s.alt.get(key))
                        .cloned();
                    ui.horizontal(|ui| {
                        ui.weak(scope.label());
                        side_buttons(ui, other, *scope, key, &mut pending, &shown);
                    });
                    ui.end_row();
                    continue;
                };
                if scrubbed_view {
                    ui.label(egui::RichText::new(shown(value)).monospace())
                        .on_hover_text("hidden while anonymous; untick it to edit");
                } else {
                    let mut edited = value.clone();
                    if value_widget(ui, key, hint.map(|h| &h.kind), &mut edited) {
                        // A tick or a dropdown choice is a whole decision; a
                        // text field is mid-thought until it is left alone.
                        let committed = matches!(
                            hint.map(|h| &h.kind),
                            Some(Kind::Toggle) | Some(Kind::Enum(_))
                        );
                        pending.push(Action::Set {
                            scope: *scope,
                            key: key.clone(),
                            value: edited,
                            keep_previous: committed,
                        });
                    }
                }

                ui.horizontal(|ui| {
                    // The scope this row is IN, as plain text, and beside it a
                    // button naming where it would GO. The button used to be
                    // labelled with the current scope, so it read as a state
                    // and did something the label never mentioned.
                    ui.weak(scope.label());
                    if ui
                        // Words, not an arrow. egui's default font ships a
                        // narrow glyph set and `→` came out as an empty box —
                        // the same way `▾` did, which should have been the
                        // lesson the first time.
                        .small_button(format!("to {}", scope.other().label()))
                        .on_hover_text("move this setting to the other scope")
                        .clicked()
                    {
                        pending.push(Action::Move(*scope, key.clone()));
                    }
                    let other = get(config, self.key.as_str(), *scope)
                        .and_then(|s| s.alt.get(key))
                        .cloned();
                    side_buttons(ui, other, *scope, key, &mut pending, &shown);
                });
                ui.end_row();

                if let Some(h) = hint {
                    ui.label("");
                    ui.vertical(|ui| {
                        ui.weak(h.hint);
                        if self.expanded.contains(key)
                            && let Some(d) = h.details
                        {
                            ui.add(egui::Label::new(egui::RichText::new(d).weak()).wrap());
                        }
                    });
                    ui.label("");
                    ui.end_row();
                }
            }
        });

        for action in pending {
            changed = true;
            match action {
                Action::Set { scope, key, value, keep_previous } => {
                    if keep_previous {
                        set_env_keeping_previous(config, self.key.as_str(), scope, &key, &value);
                    } else {
                        set_env(config, self.key.as_str(), scope, &key, &value);
                    }
                }
                Action::Swap(scope, key) => {
                    swap_env(config, self.key.as_str(), scope, &key);
                }
                Action::Unset(scope, key) => unset_env(config, self.key.as_str(), scope, &key),
                Action::Move(scope, key) => {
                    if let Moved::Blocked { existing } = move_env(config, self.key.as_str(), scope, &key)
                    {
                        self.refused = Some(format!(
                            "{key} is already set to \"{existing}\" for {} — remove one of the \
                             two first, so nothing is discarded",
                            scope.other().label()
                        ));
                        changed = false;
                    }
                }
            }
        }
        changed
    }

    /// Hold the launch until something is ready.
    ///
    /// **And it applies to THIS launch.** It did not use to: the gate ran
    /// before the report, so a box ticked here could only reach the next game,
    /// and the note under it said so. The gate asks after the report now, and
    /// the fourth stray doc comment in this codebase — a paragraph about the
    /// variable offer, stranded here with no function under it — went with the
    /// correction.
    fn gates(&mut self, ui: &mut egui::Ui, config: &mut Config) -> bool {
        let mut changed = false;
        let scope = self.scope;
        let key = self.key.clone();

        let (mut vr, mut input) = {
            let s = get(config, &key, scope);
            (
                s.and_then(|s| s.wait_for_vr).unwrap_or(false),
                s.and_then(|s| s.wait_for_input.clone()).unwrap_or_default(),
            )
        };

        ui.horizontal(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            ui.weak("wait for");
            if ui
                .checkbox(&mut vr, "a VR runtime")
                .on_hover_text(
                    "hold the launch until an OpenXR runtime is configured, rather than \
                     starting into a session the game cannot use",
                )
                .changed()
            {
                scoped(config, &key, scope).wait_for_vr = vr.then_some(true);
                prune(config, &key);
                changed = true;
            }

            ui.weak("a device named");
            let field = ui.add(
                egui::TextEdit::singleline(&mut input)
                    .hint_text("Logitech, Xbox, …")
                    .desired_width(160.0),
            );
            // Written back on every keystroke, because the field reads its
            // own value out of config on the next frame — see `still_typing`.
            if field.changed() || field.lost_focus() {
                scoped(config, &key, scope).wait_for_input =
                    still_typing(&input, !field.lost_focus());
                prune(config, &key);
                changed = true;
            }
        });
        // **This used to say the opposite, and it was true when it said it.**
        // The gate ran before the report, so a box ticked here could only
        // affect the next launch — which is presumably why somebody said they
        // "missed being able to disable waiting for a controller". The gate
        // asks after the report now, so a change here applies to the launch
        // waiting behind the window, like every other setting in it.
        ui.weak(format!(
            "for {} — and to this launch: the wait happens after this window closes",
            scope.label()
        ));

        changed
    }

    fn add_row(&mut self, ui: &mut egui::Ui, config: &mut Config) -> bool {
        let mut changed = false;

        // **Name and value on ONE line.** They were on two, with the value
        // appearing only once a name had been typed — so it read as a form
        // with a step: type the name, add it, then go and change the value
        // somewhere else. Reported exactly that way. `VAR` and its value are
        // one thought and are written left to right.
        let name = self.adding.clone().unwrap_or_default().trim().to_string();
        let hint = crate::hints::lookup(&name);

        ui.horizontal_wrapped(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            ui.label("add");
            // The offer picks a name and a sensible starting value; the field
            // beside it is the same name, editable, so anything not on the
            // list is one keystroke away rather than a separate mode.
            egui::ComboBox::from_id_salt("add-hint")
                .selected_text("from the list")
                .width(150.0)
                .show_ui(ui, |ui| {
                    for h in crate::hints::HINTS {
                        let already = self.adding.as_deref() == Some(h.name);
                        if ui.selectable_label(already, h.name).on_hover_text(h.hint).clicked() {
                            self.adding = Some(h.name.to_string());
                            self.add_value = default_value(&h.kind);
                        }
                    }
                });
            ui.add(
                egui::TextEdit::singleline(self.adding.get_or_insert_with(String::new))
                    .hint_text("or type any variable")
                    .desired_width(220.0),
            );
            // Always there, even before a name is typed: a field that appears
            // is a field somebody has to notice appearing.
            ui.label("=");
            value_widget(ui, "add-value", hint.map(|h| &h.kind), &mut self.add_value);

            // Disabled rather than absent, for the same reason — and it says
            // what it is waiting for.
            let ready = !name.is_empty();
            let set = ui.add_enabled(
                ready,
                egui::Button::new(format!("set for {}", self.scope.label())),
            );
            let set = if ready {
                set
            } else {
                set.on_disabled_hover_text("name a variable first")
            };
            if set.clicked() {
                set_env_keeping_previous(
                    config,
                    self.key.as_str(),
                    self.scope,
                    &name,
                    &self.add_value,
                );
                self.adding = None;
                self.add_value.clear();
                changed = true;
            }
        });

        if name.is_empty() {
            return changed;
        }
        if let Some(h) = hint {
            ui.horizontal(|ui| {
                ui.label("     ");
                ui.weak(h.hint);
            });
            details_toggle(ui, h, &mut self.expanded);
        }

        changed
    }
}

/// The buttons every settings row has, whichever state it is in.
///
/// Shared so the set-aside row and the ordinary row cannot drift: they are the
/// same variable a swap apart, and a button that appeared on only one of them
/// would be a trapdoor.
fn side_buttons(
    ui: &mut egui::Ui,
    other: Option<String>,
    scope: Scope,
    key: &str,
    pending: &mut Vec<Action>,
    shown: &impl Fn(&str) -> String,
) {
    // Named by its destination, like the scope button beside it: what a press
    // DOES, never what the row currently is. "off" and "use the other value"
    // are one button because they are one operation — off is the other value
    // being nothing.
    let label = match &other {
        Some(v) => format!("use {}", shown(v)),
        None => "set aside".to_string(),
    };
    let hover = match &other {
        Some(_) => "swap this with the value set aside",
        None => "keep the value but stop applying it",
    };
    if ui.small_button(label).on_hover_text(hover).clicked() {
        pending.push(Action::Swap(scope, key.to_string()));
    }
    if ui
        .small_button("remove")
        .on_hover_text("delete it, both values")
        .clicked()
    {
        pending.push(Action::Unset(scope, key.to_string()));
    }
}

/// One row of the settings list: a variable at a scope, and its value if it
/// has one right now. `None` means the value is set aside — present in the
/// config, applying to nothing.
struct Setting {
    scope: Scope,
    key: String,
    value: Option<String>,
}

enum Action {
    /// `keep_previous` distinguishes a committed choice from a keystroke.
    /// Typing into a text field fires on every character, and keeping "the
    /// previous value" there would set aside `xrizer=al` — a value nobody
    /// ever had. Discrete widgets have no such moment.
    Set { scope: Scope, key: String, value: String, keep_previous: bool },
    Unset(Scope, String),
    Move(Scope, String),
    Swap(Scope, String),
}

fn details_toggle(
    ui: &mut egui::Ui,
    h: &Hint,
    expanded: &mut std::collections::BTreeSet<String>,
) {
    let Some(details) = h.details else { return };
    let open = expanded.contains(h.name);
    ui.horizontal(|ui| {
        ui.label("     ");
        if ui.small_button(if open { "less" } else { "more" }).clicked() {
            if open {
                expanded.remove(h.name);
            } else {
                expanded.insert(h.name.to_string());
            }
        }
    });
    if open {
        ui.horizontal_wrapped(|ui| {
            ui.label("     ");
            ui.add(egui::Label::new(egui::RichText::new(details).weak()).wrap());
        });
    }
}

/// What an empty value should start as, so the widget opens in a usable state
/// rather than showing a checkbox for a variable whose value is "".
fn default_value(kind: &Kind) -> String {
    match kind {
        Kind::Toggle => "1".to_string(),
        Kind::Enum(v) => v.first().map(|s| s.to_string()).unwrap_or_default(),
        Kind::Number => "0".to_string(),
        _ => String::new(),
    }
}

/// The widget a value's shape deserves. Returns true when it changed.
///
/// Free text is reachable for every kind, because the vocabularies here are
/// other people's and ours can only ever be a snapshot of them.
fn value_widget(ui: &mut egui::Ui, id: &str, kind: Option<&Kind>, value: &mut String) -> bool {
    match kind {
        Some(Kind::Toggle) => {
            let mut on = is_on(value);
            let caption = if on { "on" } else { "off" };
            if ui.checkbox(&mut on, caption).changed() {
                *value = if on { "1" } else { "0" }.to_string();
                return true;
            }
            false
        }
        Some(Kind::Enum(options)) => {
            let mut changed = false;
            egui::ComboBox::from_id_salt(("enum", id))
                .selected_text(value.as_str())
                .width(200.0)
                .show_ui(ui, |ui| {
                    for opt in *options {
                        if ui.selectable_label(value == opt, *opt).clicked() {
                            *value = opt.to_string();
                            changed = true;
                        }
                    }
                });
            changed
        }
        Some(Kind::TokenList(vocabulary)) => {
            let mut selected: Vec<String> = tokens(value).iter().map(|t| t.to_string()).collect();
            let mut changed = false;
            ui.vertical(|ui| {
                ui.horizontal_wrapped(|ui| {
                    for token in *vocabulary {
                        let mut on = selected.iter().any(|t| t == token);
                        if ui.checkbox(&mut on, *token).changed() {
                            selected.retain(|t| t != token);
                            if on {
                                selected.push(token.to_string());
                            }
                            changed = true;
                        }
                    }
                });
                // The vocabulary is a shortcut, never a fence: DXVK gains HUD
                // items faster than this list will.
                if ui.text_edit_singleline(value).changed() {
                    changed = true;
                }
            });
            if changed && !selected.is_empty() {
                *value = selected.join(",");
            }
            changed
        }
        Some(Kind::OpenTokenList(presets)) => {
            let mut changed = false;
            ui.vertical(|ui| {
                ui.horizontal_wrapped(|ui| {
                    for p in *presets {
                        if ui.small_button(p.label).on_hover_text(p.value).clicked() {
                            *value = p.value.to_string();
                            changed = true;
                        }
                    }
                });
                if ui.text_edit_singleline(value).changed() {
                    changed = true;
                }
            });
            changed
        }
        // Number and Free are both text: a numeric spinner on a variable wine
        // will read as a string buys nothing and forbids the empty value.
        _ => ui.text_edit_singleline(value).changed(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_being_typed_keeps_the_space_that_was_just_pressed() {
        // Reported as "the controller input box does not seem to be accepting
        // spaces". It was accepting them: the field wrote the TRIMMED value
        // back on every keystroke and read it out again on the next frame, so
        // the space died a sixtieth of a second after it was pressed and the
        // word after it could never be started. Every wheel worth naming has a
        // space in its name.
        assert_eq!(still_typing("Logitech ", true).as_deref(), Some("Logitech "));
        assert_eq!(still_typing("Logitech G", true).as_deref(), Some("Logitech G"));

        // The trim still has to happen — a name stored with a trailing space
        // matches nothing — but once, when the field is done with.
        assert_eq!(still_typing("Logitech ", false).as_deref(), Some("Logitech"));

        // And empty is unset at either moment, or a field cleared with
        // backspace would leave a gate waiting for a device called "".
        assert_eq!(still_typing("   ", true), None);
        assert_eq!(still_typing("", false), None);
    }

    #[test]
    fn a_wrapper_goes_on_and_comes_back_off_with_the_same_press() {
        // A wrapper is a thing you try — gamemode on, look, gamemode off —
        // so it is one gesture rather than two commands to find.
        let mut c = Config::new();

        assert!(toggle_wrapper(&mut c, "440", Scope::Game, "gamemoderun"));
        assert_eq!(c.games["440"].wrappers, ["gamemoderun"]);

        assert!(!toggle_wrapper(&mut c, "440", Scope::Game, "gamemoderun"));
        assert!(
            !c.games.contains_key("440"),
            "and the game's entry goes with it, rather than staying as an empty table"
        );
    }

    #[test]
    fn a_new_wrapper_goes_inside_the_ones_already_there() {
        // Wrappers run outermost-first, and anything already in the list was
        // put there by hand and deliberately. A new one must not silently
        // take precedence over it.
        let mut c = Config::new();
        c.defaults.wrappers = vec!["strace".into()];

        toggle_wrapper(&mut c, "440", Scope::Default, "gamemoderun");
        assert_eq!(c.defaults.wrappers, ["strace", "gamemoderun"]);
    }

    #[test]
    fn off_is_a_and_b_with_nothing_on_the_other_side() {
        // The whole reason there is one operation rather than two.
        let mut c = Config::new();
        set_env(&mut c, "440", Scope::Game, "RUST_LOG", "xrizer=all");

        assert_eq!(swap_env(&mut c, "440", Scope::Game, "RUST_LOG"), Swapped::Now(None));
        assert!(!c.games["440"].env.contains_key("RUST_LOG"), "nothing is active");
        assert_eq!(c.games["440"].alt["RUST_LOG"], "xrizer=all", "and nothing is lost");

        let back = swap_env(&mut c, "440", Scope::Game, "RUST_LOG");
        assert_eq!(back, Swapped::Now(Some("xrizer=all".to_string())));
        assert_eq!(c.games["440"].env["RUST_LOG"], "xrizer=all");
        assert!(c.games["440"].alt.is_empty());
    }

    #[test]
    fn two_values_alternate() {
        let mut c = Config::new();
        set_env(&mut c, "440", Scope::Game, "RUST_LOG", "xrizer=all");
        // As an edit does: the value being replaced becomes the other one.
        set_env_keeping_previous(&mut c, "440", Scope::Game, "RUST_LOG", "warn");
        assert_eq!(c.games["440"].alt["RUST_LOG"], "xrizer=all");

        for expected in ["xrizer=all", "warn", "xrizer=all"] {
            swap_env(&mut c, "440", Scope::Game, "RUST_LOG");
            assert_eq!(c.games["440"].env["RUST_LOG"], expected);
        }
    }

    #[test]
    fn turning_a_game_setting_off_lets_the_default_apply_again() {
        // The difference between "off" and "deleted", and the reason this is
        // per-scope: the global value is still there and becomes visible.
        let mut c = Config::new();
        set_env(&mut c, "440", Scope::Default, "RUST_LOG", "warn");
        set_env(&mut c, "440", Scope::Game, "RUST_LOG", "xrizer=all");

        swap_env(&mut c, "440", Scope::Game, "RUST_LOG");

        let r = c.resolve("440");
        assert_eq!(r.env["RUST_LOG"].value, "warn");
        assert_eq!(r.env["RUST_LOG"].origin, crate::config::Origin::Default);
    }

    #[test]
    fn what_is_set_aside_never_reaches_a_launch() {
        let mut c = Config::new();
        set_env(&mut c, "440", Scope::Game, "RUST_LOG", "xrizer=all");
        swap_env(&mut c, "440", Scope::Game, "RUST_LOG");

        assert!(!c.resolve("440").env.contains_key("RUST_LOG"), "off means off");
    }

    #[test]
    fn what_opens_with_the_game_is_remembered_per_scope() {
        // The point of it being a setting rather than a decision: a wheel
        // panel belongs with a racing game every time, and being asked again
        // on the next launch is what buttons exist to stop.
        let mut c = Config::new();
        assert!(toggle_with_game(&mut c, "440", Scope::Game, "/usr/bin/oversteer"));
        assert_eq!(c.games["440"].with_game, ["/usr/bin/oversteer"]);
        assert!(c.defaults.with_game.is_empty(), "this game, not every game");

        let resolved = c.resolve("440");
        assert_eq!(
            resolved.with_game.as_ref().map(|r| r.value.clone()),
            Some(vec!["/usr/bin/oversteer".to_string()])
        );

        assert!(!toggle_with_game(&mut c, "440", Scope::Game, "/usr/bin/oversteer"));
        assert!(c.games.is_empty(), "the last setting leaves no trace");
    }

    #[test]
    fn removing_takes_both_values() {
        // Otherwise "remove" leaves a variable that applies to nothing and is
        // still in the file — invisible in the launch, and the one state this
        // feature exists to make visible.
        let mut c = Config::new();
        set_env_keeping_previous(&mut c, "440", Scope::Game, "RUST_LOG", "warn");
        set_env_keeping_previous(&mut c, "440", Scope::Game, "RUST_LOG", "trace");
        assert_eq!(c.games["440"].alt["RUST_LOG"], "warn");

        unset_env(&mut c, "440", Scope::Game, "RUST_LOG");
        assert!(c.games.is_empty(), "nothing left on either side");
    }

    #[test]
    fn swapping_nothing_says_so_and_leaves_no_trace() {
        let mut c = Config::new();
        assert_eq!(swap_env(&mut c, "440", Scope::Game, "NOPE"), Swapped::Nothing);
        assert!(c.games.is_empty(), "an empty game section is a lie");
    }

    #[test]
    fn an_edit_lands_in_the_scope_it_was_made_in() {
        let mut c = Config::new();
        set_env(&mut c, "440", Scope::Game, "PROTON_LOG", "1");
        set_env(&mut c, "440", Scope::Default, "MANGOHUD", "1");

        assert_eq!(c.games["440"].env["PROTON_LOG"], "1");
        assert_eq!(c.defaults.env["MANGOHUD"], "1");
        assert!(!c.games["440"].env.contains_key("MANGOHUD"));
    }

    #[test]
    fn a_scope_change_never_overwrites_the_other_side() {
        // The data-loss bug: `insert` replaced whatever the destination held,
        // so moving PROTON_LOG=1 to "every game" silently discarded a
        // PROTON_LOG=0 that was already there. Two values are two decisions,
        // and nothing here can know which was meant.
        let mut c = Config::new();
        set_env(&mut c, "440", Scope::Game, "PROTON_LOG", "1");
        set_env(&mut c, "440", Scope::Default, "PROTON_LOG", "0");

        let outcome = move_env(&mut c, "440", Scope::Game, "PROTON_LOG");
        assert_eq!(outcome, Moved::Blocked { existing: "0".to_string() });
        // Both survive, untouched.
        assert_eq!(c.games["440"].env["PROTON_LOG"], "1");
        assert_eq!(c.defaults.env["PROTON_LOG"], "0");
    }

    #[test]
    fn moving_onto_an_identical_value_is_allowed() {
        // Nothing is lost, so refusing would be pedantry.
        let mut c = Config::new();
        set_env(&mut c, "440", Scope::Game, "MANGOHUD", "1");
        set_env(&mut c, "440", Scope::Default, "MANGOHUD", "1");

        assert_eq!(move_env(&mut c, "440", Scope::Game, "MANGOHUD"), Moved::Ok);
        assert!(!c.games.contains_key("440"));
        assert_eq!(c.defaults.env["MANGOHUD"], "1");
    }

    #[test]
    fn moving_something_that_is_not_there_says_so() {
        let mut c = Config::new();
        assert_eq!(move_env(&mut c, "440", Scope::Game, "NOPE"), Moved::Nothing);
    }

    #[test]
    fn changing_scope_keeps_the_value() {
        // The whole point of one function rather than a remove and an add at
        // the call site.
        let mut c = Config::new();
        set_env(&mut c, "440", Scope::Game, "DXVK_HUD", "fps,compiler");
        assert_eq!(move_env(&mut c, "440", Scope::Game, "DXVK_HUD"), Moved::Ok);

        assert_eq!(c.defaults.env["DXVK_HUD"], "fps,compiler");
        assert!(!c.games.contains_key("440"), "and the emptied game section goes");
    }

    #[test]
    fn removing_the_last_setting_leaves_no_trace() {
        // An empty [games.440] claims somebody configured this game.
        let mut c = Config::new();
        set_env(&mut c, "440", Scope::Game, "PROTON_LOG", "1");
        unset_env(&mut c, "440", Scope::Game, "PROTON_LOG");
        assert!(c.games.is_empty());
    }

    #[test]
    fn a_game_section_with_other_settings_survives_its_last_variable() {
        let mut c = Config::new();
        set_env(&mut c, "440", Scope::Game, "PROTON_LOG", "1");
        c.games.get_mut("440").unwrap().compat_tool = Some("Proton 8.0".into());
        unset_env(&mut c, "440", Scope::Game, "PROTON_LOG");

        assert_eq!(c.games["440"].compat_tool.as_deref(), Some("Proton 8.0"));
    }

    #[test]
    fn no_widget_label_needs_a_glyph_the_font_may_not_have() {
        // Twice now a label has rendered as an empty box: `▾` and then `→`.
        // egui's default font is a narrow set, and there is no way to find
        // this out except by looking at a screenshot — so the rule is ASCII
        // in anything a widget draws.
        for label in [
            Scope::Game.label(),
            Scope::Default.label(),
            &format!("to {}", Scope::Game.other().label()),
            "remove",
            "why?",
            "less",
        ] {
            assert!(
                label.is_ascii(),
                "{label:?} uses a character the default font may not have"
            );
        }
    }

    #[test]
    fn falsy_values_read_as_off() {
        // PROTON_NO_ESYNC=0 means off everywhere, and a checkbox showing it as
        // on would be worse than no checkbox.
        for off in ["0", "false", "off", "no", "", "  "] {
            assert!(!is_on(off), "{off:?} should be off");
        }
        for on in ["1", "true", "yes", "anything"] {
            assert!(is_on(on), "{on:?} should be on");
        }
    }

    #[test]
    fn token_lists_forgive_whitespace() {
        assert_eq!(tokens("fps, compiler ,memory"), ["fps", "compiler", "memory"]);
        assert_eq!(tokens(""), Vec::<&str>::new());
        assert_eq!(tokens(" , , "), Vec::<&str>::new());
    }

    #[test]
    fn a_hinted_variable_opens_with_a_usable_value() {
        // A toggle whose value starts empty renders as "off", which is not
        // what someone who just chose it from a list of things to turn on
        // meant.
        assert_eq!(default_value(&Kind::Toggle), "1");
        assert!(is_on(&default_value(&Kind::Toggle)));
        assert_eq!(default_value(&Kind::Enum(&["none", "error"])), "none");
        assert_eq!(default_value(&Kind::Free), "");
    }
}
