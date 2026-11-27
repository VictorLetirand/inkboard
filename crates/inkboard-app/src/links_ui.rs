//! Links from an object to a page: a badge on the linked object opens the page, "Back" returns. Following a link only moves the view of
//! the application: it never modifies the document, so it creates no undo step and works in read-only mode.

use crate::app::App;
use crate::i18n::{t, tr};
use crate::render::Cam;
use eframe::egui::{self, CursorIcon, Sense, vec2};
use inkboard_core::{Id, View};

/// Side of the badge, in screen points: it keeps its size at any zoom.
pub const BADGE: f32 = 22.0;
/// A second press this soon after a jump belongs to the same double click: it must not act on the page just opened.
const SAME_GESTURE_SECS: f64 = 0.4;

#[derive(Default)]
pub struct Links {
    /// Pages left by following a link, the last one first to come back to.
    pub back: Vec<Id>,
    /// Time (egui clock, seconds) of the last jump by a click.
    last_jump: f64,
}

/// The badge of one linked object, in screen points.
#[derive(Clone, Debug)]
pub struct Badge {
    pub object: Id,
    pub rect: egui::Rect,
    pub broken: bool,
}

/// The badges to show: none in a presentation or a screenshot, none for objects on hidden layers.
pub fn badge_rects(app: &App, cam: &Cam) -> Vec<Badge> {
    if app.presenting || app.screenshot.is_some() {
        return Vec::new();
    }
    let page = app.ed.page();
    page.objects
        .iter()
        .filter(|o| page.is_visible(o))
        .filter_map(|o| {
            let target = o.link.as_ref()?;
            let corner = cam.rect_s(page.bounds(o)).right_top();
            Some(Badge { object: o.id.clone(), rect: egui::Rect::from_center_size(corner, vec2(BADGE, BADGE)), broken: app.ed.doc.page(target).is_none() })
        })
        .collect()
}

impl App {
    /// The page this object leads to no longer exists (the link is kept: undoing the deletion repairs it).
    pub fn link_is_broken(&self, object: &Id) -> bool {
        self.ed.page().get(object).and_then(|o| o.link.as_ref()).is_some_and(|target| self.ed.doc.page(target).is_none())
    }

    /// Tooltip of a badge.
    pub fn link_tooltip(&self, object: &Id) -> String {
        match self.ed.page().get(object).and_then(|o| o.link.as_ref()).and_then(|target| self.ed.doc.page(target)) {
            Some(page) if !self.link_is_broken(object) => tr!("Go to page \"{}\"", page.name),
            _ => t("The linked page was deleted"),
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
}

impl Press {
    pub fn apply(self, app: &mut App) {
        if let Press::Follow(object) = self {
            app.follow_link(&object);
        }
    }
}

pub fn press(app: &mut App, cam: &Cam, at: egui::Pos2, now: f64) -> Option<Press> {
    if app.presenting {
        return None;
    }
    if now - app.links.last_jump < SAME_GESTURE_SECS {
        return Some(Press::Swallow);
    }
    let hit = badge_rects(app, cam).into_iter().rev().find(|b| b.rect.contains(at))?;
    if hit.broken {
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
        let fill = if badge.broken { palette.mute } else { palette.ac };
        painter.rect_filled(badge.rect, 6.0, fill);
        painter.rect_stroke(badge.rect, 6.0, egui::Stroke::new(1.5_f32, egui::Color32::WHITE), egui::StrokeKind::Inside);
        crate::icons::paint(painter, "arrow", badge.rect.shrink(4.0), egui::Color32::WHITE);
        let id = egui::Id::new(("link-badge", &badge.object.0));
        let response = ui.interact(badge.rect, id, Sense::hover());
        if response.hovered() && !badge.broken {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        response.on_hover_text(app.link_tooltip(&badge.object));
    }
}
