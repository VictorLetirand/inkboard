//! Find bar (Ctrl+F): looks for text in every page and jumps from result to result. It never modifies the document.

use crate::app::App;
use crate::i18n::t;
use eframe::egui::{self, Key};
use inkboard_core::search::{self, SearchHit};
use inkboard_core::{Id, View};

/// Open find bar: the query, its results and the one currently shown.
pub struct Search {
    pub query: String,
    pub hits: Vec<SearchHit>,
    /// Position in `hits` of the result last jumped to.
    pub index: Option<usize>,
    focus: bool,
    /// Query and document revision `hits` was computed for.
    computed: Option<(String, u64)>,
}

impl Search {
    pub fn new() -> Self {
        Self { query: String::new(), hits: Vec::new(), index: None, focus: true, computed: None }
    }
}

impl App {
    /// Opens the find bar (or puts the cursor back in it). Not available during a presentation.
    pub fn open_search(&mut self) {
        if self.presenting {
            return;
        }
        match self.search.as_mut() {
            Some(s) => s.focus = true,
            None => self.search = Some(Search::new()),
        }
    }

    pub fn close_search(&mut self) {
        self.search = None;
    }

    /// Goes to the next (`+1`) or previous (`-1`) result, wrapping around.
    pub fn search_step(&mut self, d: isize) {
        let Some(s) = self.search.as_ref() else { return };
        let n = s.hits.len();
        if n == 0 {
            return;
        }
        let next = match s.index {
            Some(i) => (i.cast_signed() + d).rem_euclid(n.cast_signed()).cast_unsigned(),
            None if d < 0 => n - 1,
            None => 0,
        };
        self.search_jump(next);
    }

    /// Shows result `index`: changes page if needed, selects the object and centers it without zooming in further.
    fn search_jump(&mut self, index: usize) {
        let Some(hit) = self.search.as_ref().and_then(|s| s.hits.get(index)).cloned() else { return };
        if let Some(s) = self.search.as_mut() {
            s.index = Some(index);
        }
        self.commit_editing();
        if hit.page != self.ed.current {
            self.ed.current = hit.page.clone();
        }
        self.sel = self.ed.page().expand_groups(std::slice::from_ref(&hit.object));
        let Some(bounds) = self.ed.page().bounds_of(std::slice::from_ref(&hit.object)) else { return };
        let (width, height) = (f64::from(self.canvas_size.0.max(100.0)), f64::from(self.canvas_size.1.max(100.0)));
        let fit = ((width - 140.0) / bounds.w.max(1.0)).min((height - 140.0) / bounds.h.max(1.0));
        let zoom = self.ed.page().view.zoom.min(fit).clamp(0.05, 2.0);
        self.set_view(View { x: width / 2.0 - bounds.center().x * zoom, y: height / 2.0 - bounds.center().y * zoom, zoom });
    }

    /// Recomputes the results when the query or the document changed, keeping the current result when it is still there.
    fn search_refresh(&mut self) {
        let rev = self.ed.revision();
        let Some(s) = self.search.as_mut() else { return };
        if s.computed.as_ref().is_some_and(|(q, r)| *q == s.query && *r == rev) {
            return;
        }
        let query_changed = s.computed.as_ref().is_none_or(|(q, _)| *q != s.query);
        let current: Option<(Id, Id)> = s.index.and_then(|i| s.hits.get(i)).map(|h| (h.page.clone(), h.object.clone()));
        s.hits = search::find(&self.ed.doc, &s.query);
        s.computed = Some((s.query.clone(), rev));
        s.index = current.and_then(|(p, o)| s.hits.iter().position(|h| h.page == p && h.object == o));
        if query_changed && !s.hits.is_empty() {
            self.search_jump(0);
        }
    }
}

/// Draws the find bar and handles its keys (Enter, Shift+Enter, Esc).
pub fn show(app: &mut App, ctx: &egui::Context) {
    if app.presenting {
        app.search = None;
    }
    app.search_refresh();
    let Some(s) = app.search.as_mut() else { return };
    // right under the title and tool cards, whatever the window size
    let below = |name: &str| ctx.memory(|m| m.area_rect(egui::Id::new(name))).map_or(0.0, |r| r.bottom());
    let top = below("title").max(below("tools")).max(52.0) + 8.0;
    let edit_width = (ctx.content_rect().width() - 24.0 - 270.0).clamp(60.0, 180.0);
    let mut step = 0isize;
    let mut close = false;
    egui::Area::new(egui::Id::new("find_bar")).anchor(egui::Align2::RIGHT_TOP, egui::vec2(-12.0, top)).order(egui::Order::Foreground).show(ctx, |ui| {
        crate::help::mark_area(ui, "area.find");
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                let edit = egui::TextEdit::singleline(&mut s.query).hint_text(t("Find in board")).desired_width(edit_width).id(egui::Id::new("find_input"));
                let resp = ui.add(edit);
                if s.focus {
                    resp.request_focus();
                    s.focus = false;
                }
                if resp.lost_focus() {
                    let (enter, esc, shift) = ctx.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape), i.modifiers.shift));
                    if esc {
                        close = true;
                    } else if enter {
                        step = if shift { -1 } else { 1 };
                        resp.request_focus();
                    }
                }
                if s.query.is_empty() {
                    ui.label("");
                } else if s.hits.is_empty() {
                    ui.label(t("No results"));
                } else {
                    ui.label(format!("{} / {}", s.index.map_or(0, |i| i + 1), s.hits.len()));
                }
                if ui.button("▲").on_hover_text(t("Previous result")).clicked() {
                    step = -1;
                }
                if ui.button("▼").on_hover_text(t("Next result")).clicked() {
                    step = 1;
                }
                if crate::theme::icon_button(ui, "close", false, true).on_hover_text(t("Close")).clicked() {
                    close = true;
                }
            });
        });
    });
    if close {
        app.close_search();
    } else if step != 0 {
        app.search_step(step);
    }
}
