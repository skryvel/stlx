//! What the reader has arranged: what is open, pinned, filtered, kept.

use super::*;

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
    pub(crate) remembered: std::cell::RefCell<std::collections::BTreeMap<String, bool>>,
    /// The section pinned above the scroll.
    pub(crate) pin: std::cell::RefCell<Option<String>>,
    /// Which of the two passes is being drawn.
    ///
    /// The window draws its sections twice: once into the pinned panel, where
    /// all but the pinned one skip themselves, and once into the scroll, where
    /// only the pinned one does. Two passes over one list rather than a second
    /// list of what is pinnable — a list that would drift the first time a
    /// section was added.
    pub(crate) pinning: std::cell::Cell<bool>,
    /// Whether a filter is narrowing the report this frame.
    ///
    /// Lives here because it changes what "collapsed" means: while filtering,
    /// what survived is what you asked for, and hiding it behind a heading you
    /// shut ten minutes ago is not a preference being honoured, it is the
    /// filter appearing not to work.
    pub(crate) filtering: std::cell::Cell<bool>,
    /// Where each section was drawn this frame, in order.
    ///
    /// For the heading that stays put while you scroll: which section you are
    /// inside is a question about rectangles, and the rectangles only exist
    /// once the report has been drawn. Read on the next frame, like the
    /// buttons — one frame behind a scroll is not something an eye can catch.
    pub(crate) spans: std::cell::RefCell<Vec<(String, egui::Rect)>>,
    /// The scrubber, when the report is being shown anonymised.
    ///
    /// Menu labels name paths — `open /home/you/…` — and are built from the
    /// TRUTH, because that is what the command has to act on. Shown as-is they
    /// put the real path on screen beside a row that reads `<home>/…`, which
    /// is the anonymising quietly not working.
    pub(crate) scrub: std::cell::RefCell<Option<crate::anon::Scrubber>>,
    /// Rows kept as buttons above the report, by where they were drawn.
    pub(crate) buttons: std::cell::RefCell<Vec<crate::uistate::Button>>,
    /// Every actionable row the report drew, refilled each frame.
    ///
    /// A row exists only while its section is drawing it, and the buttons sit
    /// ABOVE the report — so a button is made from what went past on the last
    /// frame. One frame behind is invisible, and the alternative is every
    /// section building its rows twice: once to be drawn, once to be found.
    pub(crate) seen: std::cell::RefCell<Vec<Row>>,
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
    pub(crate) fn spanned(&self, title: &str, from: f32, to: f32) {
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
    pub(crate) fn section_at(&self, y: f32) -> Option<String> {
        self.spans
            .borrow()
            .iter()
            .rfind(|(_, rect)| rect.min.y <= y && rect.max.y > y)
            .map(|(title, _)| title.clone())
    }

    pub(crate) fn take_spans(&self) -> Vec<(String, egui::Rect)> {
        std::mem::take(&mut *self.spans.borrow_mut())
    }

    /// What to show for a string that may name a real path.
    pub(crate) fn shown(&self, text: &str) -> String {
        match &*self.scrub.borrow() {
            Some(s) => s.text(text),
            None => text.to_string(),
        }
    }

    /// Is this row kept as a button?
    pub(crate) fn is_button(&self, section: &str, label: &str) -> bool {
        self.buttons
            .borrow()
            .iter()
            .any(|b| b.section == section && b.label == label)
    }

    /// Add or drop a button, whichever the row is not already.
    pub(crate) fn toggle_button(&self, section: &str, label: &str) {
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

    pub(crate) fn buttons(&self) -> Vec<crate::uistate::Button> {
        self.buttons.borrow().clone()
    }

    /// Remember a row so a button can be made of it.
    ///
    /// Called as rows are drawn, and — where a section builds rows it may not
    /// draw — as they are built. A button whose row only exists once its
    /// section has been opened would be a button that stops working when you
    /// tidy up.
    ///
    /// Ignores a repeat of one already recorded this frame. A section may
    /// record its rows up front AND draw them through `value_menu`, which
    /// records too; without this the same row would be offered as a button
    /// twice. Dropping the later one loses nothing, since a button is found by
    /// section and label and two rows sharing both could only ever have been
    /// one button.
    pub(crate) fn record(&self, section: &str, mut row: Row) {
        row.section = section.to_string();
        row.pinned = self.is_button(section, &row.label);
        let mut seen = self.seen.borrow_mut();
        if seen.iter().any(|r| r.section == row.section && r.label == row.label) {
            return;
        }
        seen.push(row);
    }

    /// Remember several at once, for a section that builds its rows before
    /// deciding whether to draw them.
    pub(crate) fn record_all<'a>(&self, section: &str, rows: impl IntoIterator<Item = &'a Row>) {
        for row in rows {
            self.record(section, row.clone());
        }
    }

    /// The rows the last frame drew, for the buttons to be made of.
    pub(crate) fn take_seen(&self) -> Vec<Row> {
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

    pub(crate) fn is_pinned(&self, title: &str) -> bool {
        self.pin.borrow().as_deref() == Some(title)
    }

    pub(crate) fn set_pin(&self, title: Option<&str>) {
        *self.pin.borrow_mut() = title.map(str::to_string);
    }

    pub(crate) fn pin(&self) -> Option<String> {
        self.pin.borrow().clone()
    }

    pub(crate) fn snapshot(&self) -> std::collections::BTreeMap<String, bool> {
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
pub(crate) fn rows_section(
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
pub(crate) fn rows_section_with(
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
    // Before the header, not inside it. A collapsed section never runs its
    // body, so a row recorded while drawing stops existing the moment its
    // section is shut — and a button made of it stops working exactly when
    // you have tidied the report down to the few things you care about.
    // Chain, Storage and Logs each discovered this and worked around it on
    // their own; doing it here covers every section that uses this.
    if mono {
        board.record_all(title, kept.iter().copied());
    }

    let mut act = None;
    section_open(ui, title, open, board, |ui| {
        act = rows_grid(ui, title, &kept, mono, board);
        tail(ui);
    });
    act
}

/// The rows of a section without its header: label, value with its menu, and
/// a row's concern directly under it. For a section that draws other things
/// beside its rows, inside the same header.
pub(crate) fn rows_grid(ui: &mut egui::Ui, title: &str, kept: &[&Row], mono: bool, board: &Board) -> Option<Act> {
    let mut act = None;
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

            // Directly under the row it is about, in the value column, so
            // it lines up with the thing it is talking about. Collected at
            // the foot of the section instead — which is where facts used
            // to put them — a warning that says "this one wins" has no
            // "this one" to point at.
            if let Some(concern) = &row.concern {
                ui.label("");
                ui.add(
                    egui::Label::new(egui::RichText::new(concern).color(ui.visuals().warn_fg_color))
                        .wrap(),
                );
                ui.end_row();
            }
        }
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
