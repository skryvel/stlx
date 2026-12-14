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

use crate::config::{Config, Origin, Settings};
use crate::hints::{Hint, Kind};
use crate::render::gui::{GAP, LABEL_WIDTH, SCROLLBAR, icon, iconic, matches, reveal, section};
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

/// Hide a controller from the game, or stop. Returns whether it is hidden now.
///
/// Compared without case: Proton matches the list that way, so `0x044F` and
/// `0x044f` are one device and must not be one entry each.
pub fn toggle_hidden(config: &mut Config, game: &str, scope: Scope, id: &str) -> bool {
    let settings = scoped(config, game, scope);
    match settings.hide_devices.iter().position(|h| h.eq_ignore_ascii_case(id)) {
        Some(at) => {
            settings.hide_devices.remove(at);
            prune(config, game);
            false
        }
        None => {
            settings.hide_devices.push(id.to_string());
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

/// Put arguments after the game's command, behind any already there.
pub fn add_args(config: &mut Config, game: &str, scope: Scope, args: &[String]) {
    scoped(config, game, scope).args.extend(args.iter().cloned());
    prune(config, game);
}

/// Put words in front of the game's command, inside any wrappers already there.
///
/// A leading `~/` becomes the home directory here, once, because nothing
/// later would: these words are handed to exec as they are, and exec has no
/// idea what `~` means. What is stored is then exactly what runs.
pub fn add_wrappers(config: &mut Config, game: &str, scope: Scope, words: &[String]) {
    let home = std::env::var("HOME").ok().filter(|h| !h.is_empty());
    let expanded = words.iter().map(|w| match (w.strip_prefix("~/"), &home) {
        (Some(rest), Some(h)) => format!("{}/{rest}", h.trim_end_matches('/')),
        _ => w.clone(),
    });
    scoped(config, game, scope).wrappers.extend(expanded);
    prune(config, game);
}

/// Take one wrapper word back out, by position, for the reason `remove_arg`
/// gives.
pub fn remove_wrapper(config: &mut Config, game: &str, scope: Scope, at: usize) {
    let settings = scoped(config, game, scope);
    if at < settings.wrappers.len() {
        settings.wrappers.remove(at);
    }
    prune(config, game);
}

/// Take one argument back out, by position.
///
/// Not by value: `-param a -param b` holds the same word twice, and removing
/// by value would take the wrong one, or both.
pub fn remove_arg(config: &mut Config, game: &str, scope: Scope, at: usize) {
    let settings = scoped(config, game, scope);
    if at < settings.args.len() {
        settings.args.remove(at);
    }
    prune(config, game);
}

/// Where a quick switch is written: the scope picked above, unless writing
/// there would change nothing for THIS game.
///
/// That happens only with every game picked: "on for every game" while this
/// game turns it off itself, or "off for every game" while this game is the
/// one turning it on. Writing it anyway would leave the box exactly as it was
/// after the click, so it goes on the game instead.
fn switch_scope(picked: Scope, on: bool, game_says_off: bool, decided_by: Option<Origin>) -> Scope {
    match (on, picked) {
        (_, Scope::Game) => Scope::Game,
        (true, Scope::Default) if game_says_off => Scope::Game,
        (false, Scope::Default) if decided_by == Some(Origin::Game) => Scope::Game,
        (_, Scope::Default) => Scope::Default,
    }
}

/// Turn gamescope on or off for this game. Returns where it was written.
///
/// Off leaves no `gamescope = false` behind unless one is needed to override
/// every game's `true`, and never touches the flags.
pub fn set_gamescope(config: &mut Config, game: &str, picked: Scope, on: bool) -> Scope {
    let decided_by = config.resolve(game).gamescope.map(|r| r.origin);
    let game_says_off = get(config, game, Scope::Game).and_then(|s| s.gamescope) == Some(false);
    let at = switch_scope(picked, on, game_says_off, decided_by);
    let every_game_on = config.defaults.gamescope == Some(true);
    scoped(config, game, at).gamescope = match (on, at) {
        (true, _) => Some(true),
        (false, Scope::Game) if every_game_on => Some(false),
        (false, _) => None,
    };
    prune(config, game);
    at
}

/// gamescope's flags, at the scope whose flags are in use, or the picked one
/// when none are.
/// Keep this game on `cpus`, or on every CPU again (`None`), at `scope`.
pub fn set_cpus(config: &mut Config, game: &str, scope: Scope, cpus: Option<&[usize]>) {
    scoped(config, game, scope).cpus = cpus.map(crate::engine::cpu_topology::format_list);
    prune(config, game);
}

pub fn set_gamescope_flags(config: &mut Config, game: &str, picked: Scope, flags: Vec<String>) {
    let at = if get(config, game, Scope::Game).is_some_and(|s| !s.gamescope_args.is_empty()) {
        Scope::Game
    } else if !config.defaults.gamescope_args.is_empty() {
        Scope::Default
    } else {
        picked
    };
    scoped(config, game, at).gamescope_args = flags;
    prune(config, game);
}

/// `PROTON_LOG`, as a switch. Returns where it was written.
pub fn set_proton_log(config: &mut Config, game: &str, picked: Scope, on: bool) -> Scope {
    const KEY: &str = "PROTON_LOG";
    let resolved = config.resolve(game).env.get(KEY).cloned();
    let decided_by = resolved.as_ref().filter(|r| is_on(&r.value)).map(|r| r.origin);
    let game_says_off = get(config, game, Scope::Game)
        .and_then(|s| s.env.get(KEY))
        .is_some_and(|v| !is_on(v));
    let at = switch_scope(picked, on, game_says_off, decided_by);
    let every_game_on = config.defaults.env.get(KEY).is_some_and(|v| is_on(v));
    match (on, at) {
        (true, _) => set_env(config, game, at, KEY, "1"),
        (false, Scope::Game) if every_game_on => set_env(config, game, at, KEY, "0"),
        (false, _) => unset_env(config, game, at, KEY),
    }
    at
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
    /// The argument the arguments line is composing.
    pub adding_arg: String,
    /// The command the wrappers line is composing.
    pub adding_wrapper: String,
    /// Details expanded, by variable name.
    pub expanded: std::collections::BTreeSet<String>,
    /// Why the last scope change did nothing.
    pub refused: Option<String>,
    /// gamescope's flags while they are being typed, committed on Enter or
    /// when the field lets go. Committed per keystroke, `-W 25` would be a
    /// setting for as long as it took to type the `60`.
    pub flags: Option<String>,
    /// Whether gamescope is on `PATH`, asked once: the window repaints twice
    /// a second and the answer does not change while it is open.
    pub gamescope_found: Option<bool>,
    /// This machine's CPUs, read the first time the CPU line is drawn.
    pub topology: std::cell::OnceCell<crate::engine::cpu_topology::Topology>,
    /// A CPU list being typed, committed on Enter like gamescope's flags.
    pub cpus_typed: Option<String>,
    /// "The best N cores": how many, and whether their SMT siblings come too.
    pub best_n: usize,
    pub best_smt: bool,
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
            adding_arg: String::new(),
            adding_wrapper: String::new(),
            expanded: Default::default(),
            refused: None,
            flags: None,
            gamescope_found: None,
            topology: std::cell::OnceCell::new(),
            cpus_typed: None,
            best_n: 6,
            best_smt: true,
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
            changed |= self.quick(ui, config);
            ui.add_space(4.0);

            // **A block of their own, with a heading.** The variables sat
            // between the switches and the arguments with nothing to mark
            // where they began, and were hard to find in a long Settings
            // section — reported exactly that way. Framed in the colour that
            // marks settable values everywhere else, so the eye that has
            // learnt "teal is mine to change" lands here too.
            let edge = crate::render::gui::settable_color(ui.visuals());
            egui::Frame::new()
                .fill(ui.visuals().faint_bg_color)
                .stroke(egui::Stroke::new(1.0, edge.gamma_multiply(0.7)))
                .corner_radius(4.0)
                .inner_margin(egui::Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(iconic(icon::TERMINAL_WINDOW, "Environment variables"))
                                .strong()
                                .color(edge),
                        );
                        ui.weak(match rows.len() {
                            0 => "none set".to_string(),
                            1 => "1 set".to_string(),
                            n => format!("{n} set"),
                        });
                    });
                    ui.add_space(2.0);
                    changed |= self.rows(ui, config, &rows, scrub);
                    if let Some(why) = &self.refused {
                        ui.colored_label(ui.visuals().warn_fg_color, why);
                    }
                    ui.add_space(6.0);
                    changed |= self.add_row(ui, config);
                });
            ui.add_space(6.0);
            changed |= self.wrappers(ui, config);
            ui.add_space(6.0);
            changed |= self.args(ui, config);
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

        // **Not `grid`, because the value is not the last column here.** That
        // helper sizes for label-then-value, and egui hands `max_col_width`
        // whole to every cell that is not last (grid.rs, `available_rect`) —
        // so the value column got nearly the whole row to wrap its checkboxes
        // and hints in, and the scope-and-buttons column after it got what was
        // left. Reported as "the right side gets slim": `set aside` one letter
        // to a line down the window's edge, and `remove` past it.
        //
        // So the value is capped at what the other two columns leave, and they
        // are measured, not guessed: their widths on the last frame, which is
        // how egui's own Grid knows a column before drawing it. The first frame
        // guesses; the next one corrects.
        let widths = egui::Id::new("settings-env-widths");
        let (key_w, actions_w): (f32, f32) =
            ui.data(|d| d.get_temp(widths)).unwrap_or((LABEL_WIDTH, 360.0));
        let value_w =
            (ui.available_width() - key_w - actions_w - 2.0 * GAP - SCROLLBAR).max(160.0);
        let (mut key_seen, mut actions_seen) = (LABEL_WIDTH, 0.0f32);

        egui::Grid::new(("section", "settings-env"))
            .num_columns(3)
            .spacing([GAP, 4.0])
            .min_col_width(LABEL_WIDTH)
            .max_col_width(value_w)
            .show(ui, |ui| {
            for Setting { scope, key, value } in rows {
                let hint = crate::hints::lookup(key);
                let named = ui.horizontal(|ui| {
                    ui.monospace(key);
                    if hint.is_some_and(|h| h.details.is_some()) {
                        let open = self.expanded.contains(key);
                        // The caret it always wanted. egui's own font has no
                        // `▾` — it came out as an empty box, so this was words
                        // alone — and the icon font now supplies one. The
                        // words stay: they are what the button is for.
                        let label = if open {
                            iconic(icon::CARET_DOWN, "less")
                        } else {
                            iconic(icon::CARET_RIGHT, "why?")
                        };
                        if ui.small_button(label).clicked() {
                            if open {
                                self.expanded.remove(key);
                            } else {
                                self.expanded.insert(key.clone());
                            }
                        }
                    }
                });
                key_seen = key_seen.max(named.response.rect.width());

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
                    let actions = ui.horizontal(|ui| {
                        // Never wrapped: this is the width being measured, and
                        // a button squeezed onto three lines measures narrow,
                        // which would keep it squeezed.
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        ui.weak(scope.label());
                        side_buttons(ui, other, *scope, key, &mut pending, &shown);
                    });
                    actions_seen = actions_seen.max(actions.response.rect.width());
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

                let actions = ui.horizontal(|ui| {
                    // Never wrapped, as above.
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    // The scope this row is IN, as plain text, and beside it a
                    // button naming where it would GO. The button used to be
                    // labelled with the current scope, so it read as a state
                    // and did something the label never mentioned.
                    ui.weak(scope.label());
                    if ui
                        // The arrow that came out as an empty box once — `→`
                        // is not in egui's own font — drawn from the icon font
                        // instead, and still beside the words.
                        .small_button(iconic(
                            icon::ARROW_RIGHT,
                            &format!("to {}", scope.other().label()),
                        ))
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
                actions_seen = actions_seen.max(actions.response.rect.width());
                ui.end_row();

                if let Some(h) = hint {
                    ui.label("");
                    ui.vertical(|ui| {
                        ui.weak(h.hint);
                        if let Some(d) = h.details {
                            reveal(ui, ("why", key), self.expanded.contains(key), |ui| {
                                ui.add(egui::Label::new(egui::RichText::new(d).weak()).wrap());
                            });
                        }
                    });
                    ui.label("");
                    ui.end_row();
                }
            }
        });
        // One more frame when they moved, so the cap catches up before anybody
        // sees a frame laid out with the old one.
        let seen = (key_seen, actions_seen);
        if (seen.0 - key_w).abs() > 0.5 || (seen.1 - actions_w).abs() > 0.5 {
            ui.data_mut(|d| d.insert_temp(widths, seen));
            ui.ctx().request_repaint();
        }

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

    /// Arguments after the game's command: the other half of a launch-options
    /// line, beside the variables that are its front half.
    ///
    /// **One argument per entry, and spaces are asked about, never guessed.**
    /// Splitting on spaces breaks `C:\My Games\a.ini`; not splitting turns
    /// `-dx11 -novid` into one argument the game does not recognise, silently.
    /// Quoting rules would be a third thing to learn. So text with a space in
    /// it gets both buttons, each saying what it will do.
    /// The two switches reached for most when a game misbehaves: Proton's
    /// log, and gamescope. Each is a setting like any other — the log is
    /// `PROTON_LOG` and shows in the list below — so this is a shortcut, not
    /// a second place where settings live.
    ///
    /// Ticked by what THIS game gets, whichever scope says so, with that
    /// scope named beside it: a box ticked by every game's setting and shown
    /// empty here would be a box that lies.
    fn quick(&mut self, ui: &mut egui::Ui, config: &mut Config) -> bool {
        let key = self.key.clone();
        let resolved = config.resolve(&key);
        let log = resolved.env.get("PROTON_LOG").filter(|r| is_on(&r.value)).map(|r| r.origin);
        let scope_of = |o: Origin| match o {
            Origin::Game => Scope::Game.label(),
            Origin::Default => Scope::Default.label(),
        };
        let found = *self.gamescope_found.get_or_insert_with(|| {
            std::env::var_os("PATH").is_some_and(|path| {
                std::env::split_paths(&path)
                    .any(|d| crate::engine::helpers::is_executable(&d.join("gamescope")))
            })
        });
        let flags_now = resolved
            .gamescope
            .as_ref()
            .map(|r| r.value.clone())
            .or_else(|| {
                [Scope::Game, Scope::Default].into_iter().find_map(|at| {
                    get(config, &key, at).map(|s| s.gamescope_args.clone()).filter(|a| !a.is_empty())
                })
            })
            .unwrap_or_default();

        let mut flip_log = None;
        let mut flip_gamescope = None;
        let mut commit: Option<Vec<String>> = None;

        ui.horizontal_wrapped(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            let mut on = log.is_some();
            if ui
                .checkbox(&mut on, "Proton log")
                .on_hover_text("PROTON_LOG=1: Proton writes $HOME/steam-<appid>.log, listed under Logs")
                .changed()
            {
                flip_log = Some(on);
            }
            if let Some(o) = log {
                ui.weak(scope_of(o));
            }
            ui.add_space(12.0);

            let mut on = resolved.gamescope.is_some();
            let gamescope = ui.add_enabled(found || on, egui::Checkbox::new(&mut on, "gamescope"));
            let gamescope = if found || on {
                gamescope.on_hover_text("run the game inside gamescope, outside every other wrapper")
            } else {
                gamescope.on_disabled_hover_text("gamescope is not on PATH")
            };
            if gamescope.changed() {
                flip_gamescope = Some(on);
            }
            if let Some(r) = &resolved.gamescope {
                ui.weak(scope_of(r.origin));
            }
            if found || resolved.gamescope.is_some() || !flags_now.is_empty() {
                let text = self.flags.get_or_insert_with(|| flags_now.join(" "));
                let field = ui.add(
                    egui::TextEdit::singleline(text)
                        .hint_text("-W 2560 -H 1440 -f")
                        .desired_width(200.0),
                );
                if field.lost_focus() {
                    commit = Some(text.split_whitespace().map(str::to_string).collect());
                }
                if !field.has_focus() && commit.is_none() {
                    // Not being typed in, so it shows what the file says —
                    // an undo or a scope change must not leave it stale.
                    *text = flags_now.join(" ");
                }
            }
        });

        let mut changed = false;
        if let Some(on) = flip_log {
            set_proton_log(config, &key, self.scope, on);
            changed = true;
        }
        if let Some(on) = flip_gamescope {
            set_gamescope(config, &key, self.scope, on);
            changed = true;
        }
        if let Some(flags) = commit
            && flags != flags_now
        {
            set_gamescope_flags(config, &key, self.scope, flags);
            changed = true;
        }
        changed
    }

    /// The Performance section: what the machine is set to now, and — with
    /// settings to edit — which CPUs the game is kept on.
    pub fn performance(
        &mut self,
        ui: &mut egui::Ui,
        config: Option<&mut Config>,
        filter: &str,
        board: &crate::render::gui::Board,
    ) -> bool {
        const WORDS: &[&str] =
            &["performance", "cpus", "cores", "governor", "energy", "boost", "gpu", "scheduler", "power"];
        if !filter.is_empty() && !WORDS.iter().any(|w| matches(filter, &[w])) {
            return false;
        }
        let mut changed = false;
        section(ui, "Performance", board, |ui| {
            crate::render::gui::power_now(ui);
            if let Some(config) = config {
                ui.add_space(4.0);
                changed = self.cpus(ui, config);
            }
        });
        changed
    }

    /// Which CPUs the game is kept on: what it gets now, one-click choices
    /// built from this machine's caches and cores, the best N cores, a list
    /// to type, and every CPU as a button grouped by the L3 it shares.
    ///
    /// The buttons edit what THIS game gets: with nothing set they start
    /// from every CPU, so clicking one takes it away rather than leaving a
    /// game on one CPU — the surprise a toggle that started empty would be.
    fn cpus(&mut self, ui: &mut egui::Ui, config: &mut Config) -> bool {
        use crate::engine::cpu_topology::{format_list, parse_list};
        let key = self.key.clone();
        let scope = self.scope;
        let topo = self.topology.get_or_init(|| crate::engine::cpu_topology::read_topology(std::path::Path::new("/"))).clone();
        let all = topo.all();
        let resolved = config.resolve(&key).cpus;
        let current: Option<Vec<usize>> = resolved.as_ref().and_then(|r| parse_list(&r.value));
        let mut set: Option<Option<Vec<usize>>> = None;

        ui.horizontal_wrapped(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            ui.label("CPUs");
            let open = self.expanded.contains(CPU_HELP);
            if ui
                .small_button(if open { iconic(icon::CARET_DOWN, "less") } else { iconic(icon::QUESTION, "how to choose") })
                .clicked()
            {
                if open {
                    self.expanded.remove(CPU_HELP);
                } else {
                    self.expanded.insert(CPU_HELP.to_string());
                }
            }
            match (&resolved, &current) {
                (None, _) => {
                    ui.weak(if all.is_empty() {
                        "all".to_string()
                    } else {
                        format!("all {}", all.len())
                    });
                }
                (Some(r), Some(list)) => {
                    let decided = match r.origin {
                        Origin::Game => Scope::Game.label(),
                        Origin::Default => Scope::Default.label(),
                    };
                    ui.monospace(format_list(list));
                    ui.weak(format!("{} of {} · {decided}", list.len(), all.len().max(list.len())));
                    if ui.small_button(iconic(icon::X, "all of them")).on_hover_text("stop keeping it on some").clicked() {
                        set = Some(None);
                    }
                }
                (Some(r), None) => {
                    ui.colored_label(ui.visuals().warn_fg_color, format!("{:?} is not a CPU list", r.value));
                    if ui.small_button("clear").clicked() {
                        set = Some(None);
                    }
                }
            }
        });

        reveal(ui, CPU_HELP, self.expanded.contains(CPU_HELP), |ui| {
            if let Some(cpus) = cpu_help(ui, &topo) {
                set = Some(Some(cpus));
            }
        });

        ui.horizontal_wrapped(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            for p in topo.presets() {
                let on = current.as_deref() == Some(p.cpus.as_slice());
                if ui.selectable_label(on, &p.label).on_hover_text(format_list(&p.cpus)).clicked() {
                    set = Some(Some(p.cpus.clone()));
                }
            }
            if !all.is_empty() {
                ui.label("best");
                ui.add(egui::DragValue::new(&mut self.best_n).range(1..=all.len()));
                ui.label("cores");
                if topo.has_smt() {
                    ui.checkbox(&mut self.best_smt, "with SMT");
                }
                let best = topo.best(self.best_n, &all, self.best_smt);
                if ui.button("use").on_hover_text(format_list(&best)).clicked() {
                    set = Some(Some(best));
                }
            }
            let text = self.cpus_typed.get_or_insert_with(|| current.as_deref().map(format_list).unwrap_or_default());
            let field = ui.add(egui::TextEdit::singleline(text).hint_text("0-5,12-17").desired_width(110.0));
            if field.lost_focus() {
                let typed = self.cpus_typed.take().unwrap_or_default();
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    if typed.trim().is_empty() {
                        set = Some(None);
                    } else if let Some(list) = parse_list(&typed) {
                        set = Some(Some(list));
                    } else {
                        self.refused = Some(format!("{typed:?} is not a CPU list like 0-5,12-17"));
                    }
                }
            } else if !field.has_focus() {
                // Follow the setting while nobody is typing in it.
                self.cpus_typed = None;
            }
        });

        // Every CPU, one row per L3 group, SMT siblings beside each other.
        if !topo.l3.is_empty() && topo.cpus.len() <= 256 {
            let base = current.clone().unwrap_or_else(|| all.clone());
            for (gi, group) in topo.l3.iter().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    let whole = group.cpus.iter().all(|c| base.contains(c));
                    if ui
                        .selectable_label(whole, format!("L3 {gi}"))
                        .on_hover_text("this group alone; again for every CPU")
                        .clicked()
                    {
                        set = Some(if current.as_deref() == Some(group.cpus.as_slice()) { None } else { Some(group.cpus.clone()) });
                    }
                    let mut cores: Vec<&crate::engine::cpu_topology::Cpu> =
                        topo.cpus.iter().filter(|c| group.cpus.contains(&c.id)).collect();
                    cores.sort_by_key(|c| (c.core, c.id));
                    for c in cores {
                        let on = base.contains(&c.id);
                        let hover = match c.rank {
                            Some(r) => format!("CPU {}, core {} (rank {r})", c.id, c.core),
                            None => format!("CPU {}, core {}", c.id, c.core),
                        };
                        if ui
                            .selectable_label(on, egui::RichText::new(format!("{:>2}", c.id)).monospace())
                            .on_hover_text(hover)
                            .clicked()
                        {
                            let mut next = base.clone();
                            if on {
                                next.retain(|x| *x != c.id);
                            } else {
                                next.push(c.id);
                            }
                            next.sort_unstable();
                            set = Some(if next.is_empty() || next == all { None } else { Some(next) });
                        }
                    }
                });
            }
        }

        match set {
            Some(choice) => {
                let target = if resolved.as_ref().is_some_and(|r| r.origin == Origin::Default) && choice.is_none() {
                    // "All of them" undoes the scope that decided it.
                    Scope::Default
                } else {
                    scope
                };
                set_cpus(config, &key, target, choice.as_deref());
                self.cpus_typed = None;
                true
            }
            None => false,
        }
    }

    /// The words in front of the game's command: the other half of
    /// `args`, and what `stlx logi-launch %command%` does in Steam's launch
    /// options, kept per game instead.
    ///
    /// **Not additive, unlike `args`:** a game's list replaces every game's
    /// (see `Settings::wrappers`), so when both exist the replaced one says
    /// so rather than looking as if it ran.
    fn wrappers(&mut self, ui: &mut egui::Ui, config: &mut Config) -> bool {
        let key = self.key.clone();
        let scope = self.scope;
        let mut remove: Option<(Scope, usize)> = None;
        let mut add: Option<Vec<String>> = None;
        let lists: Vec<(Scope, Vec<String>)> = [Scope::Default, Scope::Game]
            .into_iter()
            .map(|at| (at, get(config, &key, at).map(|s| s.wrappers.clone()).unwrap_or_default()))
            .filter(|(_, w)| !w.is_empty())
            .collect();
        let game_has_own = lists.iter().any(|(at, _)| *at == Scope::Game);

        ui.horizontal_wrapped(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            ui.label("before the game's command");
            for (at, words) in &lists {
                ui.weak(at.label());
                for (i, word) in words.iter().enumerate() {
                    let shown = crate::engine::commands::quote(word);
                    if ui
                        .small_button(iconic(icon::X, &shown))
                        .on_hover_text(format!("take it back out, for {}", at.label()))
                        .clicked()
                    {
                        remove = Some((*at, i));
                    }
                }
                if *at == Scope::Default && game_has_own {
                    ui.weak("(not used: this game's list replaces it)");
                }
            }
            if lists.is_empty() {
                ui.weak("nothing — what `mangohud %command%` puts in Steam's launch options");
            }
        });

        ui.horizontal_wrapped(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            ui.label("add");
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.adding_wrapper)
                    .hint_text("gamemoderun")
                    .desired_width(220.0),
            );
            let text = self.adding_wrapper.trim().to_string();
            let words: Vec<String> = text.split_whitespace().map(str::to_string).collect();
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

            // The same question `args` asks, for the same reason: a path with
            // a space in it and a program with a flag look identical here.
            if words.len() > 1 {
                if ui
                    .button(format!("as {} words", words.len()))
                    .on_hover_text(words.join("   "))
                    .clicked()
                {
                    add = Some(words.clone());
                }
                if ui.button("as one word").on_hover_text(&text).clicked() {
                    add = Some(vec![text.clone()]);
                }
                ui.weak(format!("for {}", scope.label()));
            } else {
                let set = ui.add_enabled(
                    !text.is_empty(),
                    egui::Button::new(format!("add for {}", scope.label())),
                );
                if set.clicked() || (entered && !text.is_empty()) {
                    add = Some(vec![text.clone()]);
                }
            }
        });

        let mut changed = false;
        if let Some((at, i)) = remove {
            remove_wrapper(config, &key, at, i);
            changed = true;
        }
        if let Some(words) = add {
            add_wrappers(config, &key, scope, &words);
            self.adding_wrapper.clear();
            changed = true;
        }
        changed
    }

    fn args(&mut self, ui: &mut egui::Ui, config: &mut Config) -> bool {
        let key = self.key.clone();
        let scope = self.scope;
        let mut remove: Option<(Scope, usize)> = None;
        let mut add: Option<Vec<String>> = None;

        ui.horizontal_wrapped(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            ui.label("after the game's command");
            let mut any = false;
            // In the order they are applied: every game's, then this game's.
            for at in [Scope::Default, Scope::Game] {
                let args = get(config, &key, at).map(|s| s.args.clone()).unwrap_or_default();
                if args.is_empty() {
                    continue;
                }
                any = true;
                ui.weak(at.label());
                for (i, arg) in args.iter().enumerate() {
                    let shown = crate::engine::commands::quote(arg);
                    if ui
                        .small_button(iconic(icon::X, &shown))
                        .on_hover_text(format!("take it back out, for {}", at.label()))
                        .clicked()
                    {
                        remove = Some((at, i));
                    }
                }
            }
            if !any {
                ui.weak("nothing — what `%command% -dx11` adds in Steam's launch options");
            }
        });

        ui.horizontal_wrapped(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            ui.label("add");
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.adding_arg)
                    .hint_text("-dx11")
                    .desired_width(220.0),
            );
            let text = self.adding_arg.trim().to_string();
            let words: Vec<String> = text.split_whitespace().map(str::to_string).collect();
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

            if words.len() > 1 {
                if ui.button("as one argument").on_hover_text(&text).clicked() {
                    add = Some(vec![text.clone()]);
                }
                if ui
                    .button(format!("as {} arguments", words.len()))
                    .on_hover_text(words.join("   "))
                    .clicked()
                {
                    add = Some(words.clone());
                }
                ui.weak(format!("for {}", scope.label()));
            } else {
                let set = ui.add_enabled(
                    !text.is_empty(),
                    egui::Button::new(format!("add for {}", scope.label())),
                );
                // Enter only where there is nothing to decide.
                if set.clicked() || (entered && !text.is_empty()) {
                    add = Some(vec![text.clone()]);
                }
            }
        });

        let mut changed = false;
        if let Some((at, i)) = remove {
            remove_arg(config, &key, at, i);
            changed = true;
        }
        if let Some(args) = add {
            add_args(config, &key, scope, &args);
            self.adding_arg.clear();
            changed = true;
        }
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
        Some(v) => iconic(icon::ARROW_U_UP_LEFT, &format!("use {}", button_sized(&shown(v)))),
        None => iconic(icon::PAUSE_CIRCLE, "set aside"),
    };
    let hover = match &other {
        Some(v) => format!("swap this with the value set aside: {}", shown(v)),
        None => "keep the value but stop applying it".to_string(),
    };
    if ui.small_button(label).on_hover_text(hover).clicked() {
        pending.push(Action::Swap(scope, key.to_string()));
    }
    if ui
        .small_button(iconic(icon::TRASH, "remove"))
        .on_hover_text("delete it, both values")
        .clicked()
    {
        pending.push(Action::Unset(scope, key.to_string()));
    }
}

/// A value short enough to name a button, keeping its END.
///
/// That button's width is part of the width the whole actions column is sized
/// to (see `rows`), so one long set-aside path would push every value on the
/// list aside. The end, because the end of a path is the part that names it —
/// `…\logi-tf-relay.exe`, not `c:\users\me\...`. The whole value is in the
/// button's hover text.
fn button_sized(v: &str) -> String {
    const KEEP: usize = 28;
    let n = v.chars().count();
    if n <= KEEP {
        v.to_string()
    } else {
        std::iter::once('…').chain(v.chars().skip(n - (KEEP - 1))).collect()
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
        let label = if open {
            iconic(icon::CARET_DOWN, "less")
        } else {
            iconic(icon::CARET_RIGHT, "more")
        };
        if ui.small_button(label).clicked() {
            if open {
                expanded.remove(h.name);
            } else {
                expanded.insert(h.name.to_string());
            }
        }
    });
    reveal(ui, ("more", h.name), open, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label("     ");
            ui.add(egui::Label::new(egui::RichText::new(details).weak()).wrap());
        });
    });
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
/// The tokens in pasted text, for a comma-separated variable like `DXVK_HUD`.
///
/// Takes the forms people actually copy: a value (`fps,gpuload`), an
/// assignment (`DXVK_HUD=fps,gpuload`), a list with spaces, and the option
/// list from DXVK's README (`` - `fps`: Shows the current frame rate. ``),
/// whose words are in backticks. The paste arrives on one line — a one-line
/// field turns newlines into spaces — so backticks are the only structure
/// left to read, and when there are any, only what they quote counts.
///
/// Kept: anything in `vocabulary`, a lowercase word of two letters or more,
/// and `word=number`. That drops the README's prose, its placeholders
/// (`scale=x`, `x`) and the variable's own name, and keeps a new HUD item
/// this list has not heard of yet.
pub fn paste_tokens(text: &str, vocabulary: &[&str]) -> Vec<String> {
    let quoted: Vec<&str> = text.split('`').skip(1).step_by(2).collect();
    let pieces: Vec<&str> = if quoted.is_empty() {
        text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()).collect()
    } else {
        quoted
    };
    let word = |w: &str| w.len() >= 2 && w.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') && w.starts_with(|c: char| c.is_ascii_lowercase());
    let mut out: Vec<String> = Vec::new();
    for piece in pieces {
        let piece = piece.trim().trim_matches(|c| c == '"' || c == '\'' || c == ':' || c == '.');
        // `DXVK_HUD=fps,gpuload`: the name goes, the value splits further.
        let value = match piece.split_once('=') {
            Some((name, rest)) if !name.is_empty() && name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') => rest,
            _ => piece,
        };
        for t in value.split(',').map(str::trim).filter(|t| !t.is_empty()) {
            let keep = vocabulary.contains(&t)
                || word(t)
                || t.split_once('=').is_some_and(|(k, v)| word(k) && v.parse::<f32>().is_ok());
            if keep && !out.iter().any(|o| o == t) {
                out.push(t.to_string());
            }
        }
    }
    out
}

/// The key the CPU line's "?" is remembered under, beside the variables'.
const CPU_HELP: &str = "<cpus help>";

/// How to choose CPUs, said once, under the line that does it — with this
/// machine's own first try and a button for it. Returns the CPUs when that
/// button is pressed.
///
/// **Advice with its reason, not a rule:** the right choice depends on the
/// game, so each point says what it trades, and the suggestion names the
/// numbers it came from.
fn cpu_help(ui: &mut egui::Ui, topo: &crate::engine::cpu_topology::Topology) -> Option<Vec<usize>> {
    let mut chosen = None;
    egui::Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            match topo.suggestion() {
                Ok((pick, why)) => {
                    ui.horizontal_wrapped(|ui| {
                        ui.strong("A first try on this machine:");
                        ui.monospace(format!(
                            "{} ({} CPUs)",
                            crate::engine::cpu_topology::format_list(&pick.cpus),
                            pick.cpus.len()
                        ));
                        if ui.small_button("use it").clicked() {
                            chosen = Some(pick.cpus.clone());
                        }
                    });
                    ui.label(format!("Why: {why}."));
                }
                Err(why) => {
                    ui.horizontal_wrapped(|ui| {
                        ui.strong("On this machine:");
                        ui.label(format!("{why}."));
                    });
                }
            }
            ui.add_space(6.0);
            for (head, body) in [
                (
                    "Start with nothing set.",
                    "The kernel spreads threads well. Pin to test a stutter, or to keep a game together.",
                ),
                (
                    "One L3 group is the big win",
                    "on chips with more than one (two-CCD Ryzens). Threads that work together then share a \
                     cache, and none pay the trip between groups. A group is enough when the game's busy \
                     threads fit in it, and most games have 4 to 8.",
                ),
                (
                    "Keep SMT on",
                    "unless the game has more busy threads than the group has cores. Then \
                     \"one thread per core\" gives each busy thread a core of its own.",
                ),
                (
                    "Leave room for Wine.",
                    "DXVK's shader and submit threads, wineserver and audio run with the game. Give it at \
                     least two CPUs more than its own busy threads.",
                ),
                (
                    "Pinning keeps the game in, not the rest out.",
                    "Steam, a VR streamer or OBS can still use the game's CPUs; they just tend to settle \
                     on the others.",
                ),
                (
                    "Try it live first.",
                    "The watch window's cpus field moves a running game. Compare frame times, then save \
                     what worked here.",
                ),
            ] {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(head);
                    ui.label(body);
                });
            }
        });
    chosen
}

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
            let mut ticked = false;
            let mut typed = false;
            ui.vertical(|ui| {
                ui.horizontal_wrapped(|ui| {
                    for token in *vocabulary {
                        let mut on = selected.iter().any(|t| t == token);
                        if ui.checkbox(&mut on, *token).changed() {
                            selected.retain(|t| t != token);
                            if on {
                                selected.push(token.to_string());
                            }
                            ticked = true;
                        }
                    }
                });
                // The vocabulary is a shortcut, never a fence: DXVK gains HUD
                // items faster than this list will.
                //
                // **The text wins on the frame it changes.** The boxes were
                // rebuilt into the value on ANY change, the field's included,
                // so with one box ticked every keystroke and every paste was
                // replaced by the old ticks a frame later: the field looked
                // editable and was not.
                let before = value.clone();
                let pasted: Option<String> = ui.input(|i| {
                    i.events.iter().find_map(|e| match e {
                        egui::Event::Paste(t) => Some(t.clone()),
                        _ => None,
                    })
                });
                if ui.text_edit_singleline(value).changed() {
                    typed = true;
                    // Only a paste is cleaned up. Typing is left alone, or
                    // the comma just typed would vanish before the next word.
                    if let Some(paste) = pasted {
                        let mut got = paste_tokens(&paste, vocabulary);
                        if !got.is_empty() {
                            // Added to what was there, unless the paste
                            // replaced it (select all, then paste).
                            if value.contains(before.as_str()) {
                                let mut kept: Vec<String> =
                                    tokens(&before).iter().map(|t| t.to_string()).collect();
                                got.retain(|t| !kept.contains(t));
                                kept.extend(got);
                                got = kept;
                            }
                            *value = got.join(",");
                        }
                    }
                }
            });
            if ticked && !typed {
                *value = selected.join(",");
            }
            ticked || typed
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
    fn a_pasted_hud_list_becomes_its_tokens() {
        let vocab = crate::hints::lookup("DXVK_HUD")
            .and_then(|h| match h.kind {
                Kind::TokenList(v) => Some(v),
                _ => None,
            })
            .unwrap();
        // The forms people copy: a value, an assignment, a list with spaces.
        assert_eq!(paste_tokens("fps,gpuload", vocab), ["fps", "gpuload"]);
        assert_eq!(paste_tokens("DXVK_HUD=fps,frametimes,scale=1.5", vocab), ["fps", "frametimes", "scale=1.5"]);
        assert_eq!(paste_tokens(" fps, memory  gpuload\n", vocab), ["fps", "memory", "gpuload"]);
        // DXVK's README, flattened onto one line as a one-line field does:
        // the backticked words count, the prose and the placeholders do not.
        let readme = "The `DXVK_HUD` environment variable controls a HUD. It accepts a comma-separated \
            list of the following options: - `devinfo`: Displays the name of the GPU. - `fps`: Shows \
            the current frame rate. - `allocations`: Shows detailed memory chunk suballocation info. \
            - `scale=x`: Scales the HUD by a factor of `x` (e.g. `1.5`)";
        assert_eq!(paste_tokens(readme, vocab), ["devinfo", "fps", "allocations"]);
        // Nothing recognisable: nothing, so the field keeps what was pasted.
        assert!(paste_tokens("Hello World", vocab).is_empty());
    }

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
    fn wrapper_words_go_on_in_order_come_off_by_position_and_lose_the_tilde() {
        let home = std::env::var("HOME").unwrap();
        let mut c = Config::new();
        add_wrappers(&mut c, "440", Scope::Game, &["~/bin/wrap".into(), "--arg1".into(), "val1".into()]);
        add_wrappers(&mut c, "440", Scope::Game, &["mangohud".into()]);
        assert_eq!(
            c.games["440"].wrappers,
            [format!("{}/bin/wrap", home.trim_end_matches('/')), "--arg1".into(), "val1".into(), "mangohud".to_string()],
            "a `~` stored as typed would reach exec as a literal directory name"
        );
        // And the launch gets them in front, in that order.
        let r = c.resolve("440").wrappers.unwrap();
        assert_eq!(r.value.len(), 4);

        remove_wrapper(&mut c, "440", Scope::Game, 1);
        assert_eq!(c.games["440"].wrappers[1], "val1");
        for _ in 0..3 {
            remove_wrapper(&mut c, "440", Scope::Game, 0);
        }
        assert!(!c.games.contains_key("440"), "the last one out takes the game's table with it");
    }

    #[test]
    fn a_cpu_list_is_stored_the_way_the_kernel_writes_it_and_cleared_without_trace() {
        let mut c = Config::new();
        set_cpus(&mut c, "440", Scope::Game, Some(&[0, 1, 2, 3, 4, 5, 12, 13, 14, 15, 16, 17]));
        assert_eq!(c.games["440"].cpus.as_deref(), Some("0-5,12-17"));
        set_cpus(&mut c, "440", Scope::Game, None);
        assert!(!c.games.contains_key("440"));
    }

    #[test]
    fn arguments_come_off_by_position_and_take_the_empty_table_with_them() {
        let mut c = Config::new();
        add_args(&mut c, "440", Scope::Game, &["-param".into(), "a".into()]);
        add_args(&mut c, "440", Scope::Game, &["-param".into(), "b".into()]);
        assert_eq!(c.games["440"].args, ["-param", "a", "-param", "b"]);

        // The SECOND `-param`, which removing by value could not have named.
        remove_arg(&mut c, "440", Scope::Game, 2);
        assert_eq!(c.games["440"].args, ["-param", "a", "b"]);

        for _ in 0..3 {
            remove_arg(&mut c, "440", Scope::Game, 0);
        }
        assert!(!c.games.contains_key("440"), "no `[games.440]` left saying it was configured");
        // Out of range is nothing, not a panic.
        remove_arg(&mut c, "440", Scope::Game, 7);
        assert!(!c.games.contains_key("440"));
    }

    #[test]
    fn a_quick_switch_lands_on_the_picked_scope_unless_that_changes_nothing() {
        let mut c = Config::new();
        assert_eq!(set_gamescope(&mut c, "440", Scope::Default, true), Scope::Default);
        c.defaults.gamescope_args = vec!["-f".into()];

        // Off for this game, under every game's on: a `false` is needed.
        assert_eq!(set_gamescope(&mut c, "440", Scope::Game, false), Scope::Game);
        assert_eq!(c.games["440"].gamescope, Some(false));
        assert_eq!(c.defaults.gamescope, Some(true), "every game is left alone");
        assert!(c.resolve("440").gamescope.is_none());

        // On for every game would change nothing here, so it lands on the game.
        assert_eq!(set_gamescope(&mut c, "440", Scope::Default, true), Scope::Game);
        assert_eq!(c.resolve("440").gamescope.unwrap().value, ["-f"], "every game's flags");

        // Off for every game, where every game turned it on: no `false` left.
        c.games.remove("440");
        assert_eq!(set_gamescope(&mut c, "440", Scope::Default, false), Scope::Default);
        assert_eq!(c.defaults.gamescope, None);
        assert_eq!(c.defaults.gamescope_args, ["-f"], "flags survive the switch");
    }

    #[test]
    fn the_proton_log_switch_is_the_variable() {
        let mut c = Config::new();
        set_proton_log(&mut c, "440", Scope::Game, true);
        assert_eq!(c.games["440"].env["PROTON_LOG"], "1");
        set_proton_log(&mut c, "440", Scope::Game, false);
        assert!(!c.games.contains_key("440"), "off is gone, not PROTON_LOG=0");

        c.defaults.env.insert("PROTON_LOG".into(), "1".into());
        set_proton_log(&mut c, "440", Scope::Game, false);
        assert_eq!(c.games["440"].env["PROTON_LOG"], "0", "off for this game only");
        assert_eq!(c.defaults.env["PROTON_LOG"], "1");
    }

    #[test]
    fn a_controller_is_hidden_and_shown_with_the_same_press() {
        let mut c = Config::new();
        assert!(toggle_hidden(&mut c, "440", Scope::Game, "0x044f/0xb687"));
        assert_eq!(c.games["440"].hide_devices, ["0x044f/0xb687"]);
        assert!(!toggle_hidden(&mut c, "440", Scope::Game, "0x044F/0xB687"), "same device, other case");
        assert!(!c.games.contains_key("440"));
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
    fn no_widget_label_needs_a_glyph_the_fonts_do_not_have() {
        // Twice a label rendered as an empty box: `▾` and then `→`. The rule
        // that followed was ASCII only. With an icon font loaded the rule is
        // what it always meant — every character has a glyph somewhere — and
        // now it is asked of the fonts rather than assumed from the alphabet.
        for label in [
            Scope::Game.label().to_string(),
            Scope::Default.label().to_string(),
            iconic(icon::ARROW_RIGHT, &format!("to {}", Scope::Game.other().label())),
            iconic(icon::PAUSE_CIRCLE, "set aside"),
            iconic(icon::ARROW_U_UP_LEFT, "use 1"),
            iconic(icon::TRASH, "remove"),
            iconic(icon::CARET_RIGHT, "why?"),
            iconic(icon::CARET_DOWN, "less"),
            iconic(icon::CARET_RIGHT, "more"),
        ] {
            assert!(
                crate::render::gui::drawable(&label),
                "{label:?} has a character no loaded font can draw"
            );
        }
        // And the check can fail: the very glyph that came out as a box.
        assert!(!crate::render::gui::drawable("▾"), "`▾` should be missing, or this proves nothing");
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
