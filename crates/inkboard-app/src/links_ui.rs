//! Links from an object to a page: a badge on the linked object opens the page, "Back" returns. Following a link only moves the view of
//! the application: it never modifies the document, so it creates no undo step and works in read-only mode.

use crate::app::App;
use crate::i18n::{t, tr};
use crate::render::Cam;
use eframe::egui::{self, CursorIcon, Sense, vec2};
use inkboard_core::{Id, View};

/// Side of the badge, in screen points: it keeps its size at any zoom.
pub const BADGE: f32 = 22.0;
/// Space between the top right corner of the object and its badge, which sits outside the object (the resize handle is on the corner).
const GAP: f32 = 3.0;
/// An object whose larger side is below this on the screen has no badge (it would hide the object, and badges would pile up).
const MIN_OBJECT_SIDE: f32 = 8.0;
/// A second press this soon after a jump belongs to the same double click: it must not act on the page just opened.
const SAME_GESTURE_SECS: f64 = 0.4;

#[derive(Default)]
pub struct Links {
    /// Pages left by following a link, the last one first to come back to.
    pub back: Vec<Id>,
    /// Time (egui clock, seconds) of the last jump by a click.
    last_jump: f64,
}

impl Links {
    /// Forgets the pages to go back to: the board they belonged to was replaced.
    pub fn clear(&mut self) {
        self.back.clear();
    }
}

/// The badge of one linked object, in screen points.
#[derive(Clone, Debug)]
pub struct Badge {
    pub object: Id,
    pub rect: egui::Rect,
    pub broken: bool,
    /// Nothing to follow: the page is gone, or it is the one the object is on.
    pub inactive: bool,
}

/// Where the badge of an object goes: just outside its top right corner, or, when that is not inside the view (the object is near the top
/// or the right edge), the first place around it that is, so that it never covers the object.
fn badge_place(object: egui::Rect, view: egui::Rect) -> egui::Rect {
    let at = |x: f32, y: f32| egui::Rect::from_min_size(egui::pos2(x, y), vec2(BADGE, BADGE));
    let candidates = [
        at(object.right() + GAP, object.top() - GAP - BADGE),
        at(object.right() - BADGE, object.top() - GAP - BADGE),
        at(object.right() + GAP, object.top()),
        at(object.right() - BADGE, object.bottom() + GAP),
        at(object.left() - GAP - BADGE, object.top() - GAP - BADGE),
        at(object.left() - GAP - BADGE, object.top()),
    ];
    candidates.into_iter().find(|c| view.contains_rect(*c) && !c.intersects(object)).unwrap_or_else(|| at(object.right() + GAP, object.top() - GAP - BADGE))
}

/// The badges to show: none in a presentation or a screenshot, none for objects on hidden layers, objects too small on the screen, or
/// objects out of the view (their badge is not even computed). The bounds of a linked connector use the identifier index of the frame.
pub fn badge_rects(app: &App, cam: &Cam) -> Vec<Badge> {
    if app.presenting || app.screenshot.is_some() {
        return Vec::new();
    }
    let page = app.ed.page();
    let view = app.canvas_rect;
    let pages: std::collections::HashSet<&Id> = app.ed.doc.pages.iter().map(|p| &p.id).collect();
    let ids = &app.caches.ids;
    let lookup = |id: &Id| ids.get(id).and_then(|i| page.objects.get(*i)).filter(|o| o.id == *id).or_else(|| page.get(id));
    page.objects
        .iter()
        .filter(|o| o.link.is_some() && page.is_visible(o))
        .filter_map(|o| {
            let target = o.link.as_ref()?;
            let object = cam.rect_s(page.bounds_with(o, &lookup));
            if object.width().max(object.height()) < MIN_OBJECT_SIDE {
                return None;
            }
            let rect = badge_place(object, view);
            if !view.expand(BADGE + GAP).intersects(rect) {
                return None;
            }
            let broken = !pages.contains(target);
            Some(Badge { object: o.id.clone(), rect, broken, inactive: broken || *target == app.ed.current })
        })
        .collect()
}
impl App {
    /// The page this object leads to no longer exists (the link is kept: undoing the deletion repairs it).
    #[cfg(test)]
    pub fn link_is_broken(&self, object: &Id) -> bool {
        self.ed.page().get(object).and_then(|o| o.link.as_ref()).is_some_and(|target| self.ed.doc.page(target).is_none())
    }

    /// Tooltip of a badge.
    pub fn link_tooltip(&self, object: &Id) -> String {
        match self.ed.page().get(object).and_then(|o| o.link.as_ref()).and_then(|target| self.ed.doc.page(target)) {
            Some(page) if page.id == self.ed.current => t("This link points to the page it is on"),
            Some(page) => tr!("Go to page \"{}\"", page.name),
            None => t("The linked page was deleted"),
        }
    }

    /// Sets or removes the link of an object (one undo step). Refused, with a message, for a locked object or in read-only mode.
    pub fn link_object(&mut self, object: &Id, target: Option<Id>) {
        if self.view_only() {
            return self.toast(&t("You have read-only access: this change was refused."));
        }
        if !self.ed.set_link(object, target) {
            self.toast(&t("The link was not changed: the object is locked or read-only."));
        }
    }

    /// Opens the page an object is linked to, after validating the text being typed. Nothing happens for a broken link, in a presentation,
    /// or when the page is the one shown.
    pub fn follow_link(&mut self, object: &Id) {
        if self.presenting {
            return;
        }
        self.commit_editing();
        let Some(target) = self.ed.page().get(object).and_then(|o| o.link.clone()) else { return };
        if self.ed.doc.page(&target).is_none() || target == self.ed.current {
            return;
        }
        crate::presence::follow(self, None);
        self.links.back.push(self.ed.current.clone());
        self.show_page(target);
        // a page never looked at has the default view, which would show an empty corner
        if self.ed.page().view == View::default() {
            self.fit_pending = true;
        }
    }

    /// Returns to the page the last followed link was left from; pages deleted since are skipped.
    pub fn link_back(&mut self) {
        while let Some(page) = self.links.back.pop() {
            if self.ed.doc.page(&page).is_some() {
                self.commit_editing();
                crate::presence::follow(self, None);
                self.show_page(page);
                return;
            }
        }
    }

    /// "Back" is offered while a page to return to still exists.
    pub fn can_go_back(&self) -> bool {
        !self.presenting && self.links.back.iter().any(|p| self.ed.doc.page(p).is_some())
    }

    fn show_page(&mut self, page: Id) {
        self.ed.current = page;
        self.sel.clear();
        self.drag = None;
    }
}

/// What a press on the canvas means for the badges (none: an ordinary press).
pub enum Press {
    /// Open the page the object is linked to.
    Follow(Id),
    /// Do nothing: a broken badge, or the second press of the double click that just made a jump.
    Swallow,
    /// Alt on a badge: select what is under it at this world point, without the copy that Alt makes of an object.
    SelectUnder(inkboard_core::Pt),
}

impl Press {
    pub fn apply(self, app: &mut App) {
        match self {
            Press::Follow(object) => app.follow_link(&object),
            Press::Swallow => {}
            Press::SelectUnder(at) => {
                let tolerance = 6.0 / app.ed.page().view.zoom;
                match app.pick_at(at, tolerance).map(|i| app.ed.page().objects[i].id.clone()) {
                    Some(id) => app.select_with_groups(&[id]),
                    None => app.sel.clear(),
                }
            }
        }
    }
}

pub fn press(app: &mut App, cam: &Cam, at: egui::Pos2, now: f64, alt: bool) -> Option<Press> {
    if app.presenting {
        return None;
    }
    if now - app.links.last_jump < SAME_GESTURE_SECS {
        return Some(Press::Swallow);
    }
    // a resize or rotate handle under the pointer is the handle, not the badge
    if app.tool == crate::tools::Tool::Select && app.hit_handle(cam, at).is_some() {
        return None;
    }
    let hit = badge_rects(app, cam).into_iter().rev().find(|b| b.rect.contains(at))?;
    if alt {
        return Some(Press::SelectUnder(cam.w(at)));
    }
    if hit.inactive {
        return Some(Press::Swallow);
    }
    app.links.last_jump = now;
    Some(Press::Follow(hit.object))
}

/// Was there a jump so recently that a double click is still going on?
pub fn just_jumped(app: &App, now: f64) -> bool {
    now - app.links.last_jump < SAME_GESTURE_SECS
}

/// Draws the badges over the canvas and shows their tooltips.
pub fn paint(app: &App, ui: &egui::Ui, painter: &egui::Painter, cam: &Cam) {
    let palette = crate::theme::current(ui.ctx());
    for badge in badge_rects(app, cam) {
        let fill = if badge.inactive { palette.mute } else { palette.ac };
        painter.rect_filled(badge.rect, 6.0, fill);
        painter.rect_stroke(badge.rect, 6.0, egui::Stroke::new(1.5_f32, egui::Color32::WHITE), egui::StrokeKind::Inside);
        // a cross instead of the arrow when the page is gone
        crate::icons::paint(painter, if badge.broken { "close" } else { "arrow" }, badge.rect.shrink(4.0), egui::Color32::WHITE);
        let id = egui::Id::new(("link-badge", &badge.object.0));
        let response = ui.interact(badge.rect, id, Sense::hover());
        if response.hovered() && !badge.inactive {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        // the text is only built for the badge under the pointer
        response.on_hover_ui(|ui| {
            ui.label(app.link_tooltip(&badge.object));
        });
    }
}
