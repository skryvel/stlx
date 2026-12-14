//! Small egui pieces with no knowledge of what they are showing.

use super::*;

/// What the keys do, from the same table that implements them.
///
/// Discoverability was the missing half: the bindings are shown beside each
/// menu entry, but only once you have already found the menu. This lists them
/// in one place, and cannot drift because it is the same `COMMANDS`.
pub(crate) fn help_menu(ui: &mut egui::Ui) -> Option<Act> {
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
pub(crate) fn text_size(ui: &mut egui::Ui) {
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

/// A link that asks what you want rather than assuming.
///
/// Handing a URL to the desktop is the one action here that can fail silently:
/// `xdg-open` exits 0 as soon as it has handed off, so a browser that then
/// dies is indistinguishable from one that opened. Offering **copy link**
/// beside it costs one menu entry and always works, which is worth more than
/// a click that might do nothing.
pub(crate) fn link_menu(ui: &mut egui::Ui, name: &str, url: &str) -> Option<Act> {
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

pub(crate) const LABEL_WIDTH: f32 = 140.0;
pub(crate) const GAP: f32 = 12.0;
/// Room kept for the vertical scrollbar.
///
/// `available_width()` is measured before egui knows whether the scrollbar
/// will be there, so a wrapping width computed from it overruns the right edge
/// by exactly the scrollbar whenever one appears. Reserving it always costs a
/// few pixels and removes a whole class of "cut off at the edge".
pub(crate) const SCROLLBAR: f32 = 20.0;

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
pub(crate) fn indented(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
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
pub(crate) fn copyable(ui: &mut egui::Ui, label: &str, value: &str, runnable: bool) -> Option<Act> {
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

/// egui's own fonts, with Phosphor's icons behind them for what they lack.
///
/// Behind, not ahead: `add_to_fonts` puts the icon font second in the
/// proportional family, so letters still come from egui's font and only the
/// codepoints it has no glyph for — the icons — fall through to Phosphor.
/// Shared with the test that proves every label's characters are drawable.
pub(crate) fn icon_fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    fonts
}

/// Install `icon_fonts` once per window.
///
/// Here because every window calls `presentable` on every frame — the report,
/// the gate and the running window each start an eframe run of their own, and
/// the running window has no creation hook to do it in. The flag makes that one
/// install per context. egui swaps fonts in at the start of the next pass, so
/// the very first frame draws without icons; the repaint asked for here makes
/// the second one follow at once.
fn with_icons(ctx: &egui::Context) {
    let done = egui::Id::new("stlx-icon-font");
    if ctx.data(|d| d.get_temp::<bool>(done)).unwrap_or(false) {
        return;
    }
    ctx.set_fonts(icon_fonts());
    ctx.data_mut(|d| d.insert_temp(done, true));
    ctx.request_repaint();
}

/// A button's words with an icon ahead of them.
///
/// **The words stay.** An icon alone asks the reader to learn a symbol; beside
/// the word it is a thing to find the button by at a glance, which is all it is
/// for here. One place, so every button spaces its icon the same way.
pub(crate) fn iconic(icon: &str, words: &str) -> String {
    format!("{icon}  {words}")
}

/// The same, padded, for the buttons that end a window. They are wider on
/// purpose — they are what somebody came to the window to press.
pub(crate) fn iconic_wide(icon: &str, words: &str) -> String {
    format!("  {}  ", iconic(icon, words))
}

/// Whether every character of `text` has a glyph in the fonts stlx loads.
///
/// The test that replaced "ASCII only". That rule existed because `▾` and `→`
/// each rendered as an empty box, and the only way to find out was to look at
/// a screenshot; this asks the fonts themselves, so an icon is allowed exactly
/// when it can actually be drawn.
#[cfg(test)]
pub(crate) fn drawable(text: &str) -> bool {
    let ctx = egui::Context::default();
    ctx.set_fonts(icon_fonts());
    // Fonts are swapped in at the start of a pass, so one has to run. Its
    // texture upload is discarded deliberately — nothing here draws — and
    // egui's debug build insists that be said out loud.
    ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
    ctx.fonts_mut(|f| f.has_glyphs(&egui::FontId::proportional(14.0), text))
}

/// The colour that says "stlx can change this": the underline on settable
/// values, and the edge of the variables block in Settings.
///
/// Teal, because every other colour already means something here: orange is
/// a concern, blue is a link or a selection, red is an error. Darker on the
/// light theme so a thin line still reads against white.
pub(crate) fn settable_color(visuals: &egui::Visuals) -> egui::Color32 {
    if visuals.dark_mode {
        egui::Color32::from_rgb(0x3d, 0xc9, 0xa8)
    } else {
        egui::Color32::from_rgb(0x0b, 0x8a, 0x6f)
    }
}

/// Underline a value whose menu can change settings. Painted, not a text
/// style: egui's underline takes the text colour, and the point is a colour
/// of its own. Dashed, so it is not mistaken for a hovered link.
pub(crate) fn settable_mark(ui: &egui::Ui, rect: egui::Rect) {
    let y = rect.bottom() - 0.5;
    let stroke = egui::Stroke::new(1.5, settable_color(ui.visuals()));
    ui.painter().extend(egui::Shape::dashed_line(
        &[egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
        stroke,
        4.0,
        2.0,
    ));
}

/// The icons, by name: `icon::PLAY`.
pub(crate) use egui_phosphor::regular as icon;

/// Show `body` while `open`, sliding open and shut rather than appearing.
///
/// egui's own collapsing animation — the one its section headers already use —
/// lent to things that are not headers, like the paragraph behind a `why?`.
/// A paragraph that appears in one frame shoves everything below it down with
/// no sign of where it came from; one that slides says it came from the button
/// just pressed. It asks for frames only while it moves, a twelfth of a second.
///
/// Opened already the first time it is seen, if `open` says so: a window that
/// opens with a paragraph showing should not play it opening.
pub(crate) fn reveal(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    open: bool,
    body: impl FnOnce(&mut egui::Ui),
) {
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        egui::Id::new(id),
        open,
    );
    state.set_open(open);
    state.show_body_unindented(ui, body);
}

/// The small amount of styling that makes egui's defaults look deliberate.
///
/// **Mostly spacing and size.** The defaults are built for a debug overlay
/// squeezed into a corner of a game, which is exactly what somebody said this
/// looked like — and the fix for that is not decoration, it is the room
/// between things and the size of what you press.
///
/// The one colour change is the dark background, and it is a lift rather than
/// a palette: egui's dark theme paints its panels at grey 27 out of 255, which
/// is nearly black on an OLED and dark enough on anything else that a window
/// full of text reads as a terminal. Everything here moves the *backgrounds*
/// up a few steps and nothing else — no text colour, no accent, no shape — so
/// the light theme is untouched, contrast only improves, and there is no
/// palette to maintain against egui's own changes.
pub(crate) fn presentable(ui: &mut egui::Ui) {
    with_icons(ui.ctx());
    let style = ui.style_mut();
    let spacing = &mut style.spacing;
    spacing.item_spacing = egui::vec2(10.0, 8.0);
    spacing.button_padding = egui::vec2(10.0, 5.0);
    spacing.interact_size.y = 26.0;
    spacing.indent = 20.0;

    if style.visuals.dark_mode {
        let v = &mut style.visuals;
        // The page itself. 27 → 38: still unmistakably a dark theme, and no
        // longer the same colour as the space around the window.
        v.panel_fill = egui::Color32::from_gray(38);
        v.window_fill = egui::Color32::from_gray(38);
        // Text fields and the striped rows behind long lists, which are read
        // AGAINST the page — they have to move with it or the contrast that
        // makes a wall of paths legible goes away.
        v.extreme_bg_color = egui::Color32::from_gray(22);
        v.faint_bg_color = egui::Color32::from_gray(46);
        // Buttons and checkboxes, so a control still reads as a raised thing
        // rather than a label with a rectangle round it.
        v.widgets.noninteractive.bg_fill = egui::Color32::from_gray(38);
        v.widgets.inactive.bg_fill = egui::Color32::from_gray(66);
        v.widgets.inactive.weak_bg_fill = egui::Color32::from_gray(56);
        v.widgets.hovered.bg_fill = egui::Color32::from_gray(84);
        v.widgets.hovered.weak_bg_fill = egui::Color32::from_gray(84);
    }
}
