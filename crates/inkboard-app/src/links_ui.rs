//! Links from an object to a page: a badge on the linked object opens the page, "Back" returns. Following a link only moves the view of
//! the application: it never modifies the document, so it creates no undo step and works in read-only mode.

use crate::app::App;
use crate::i18n::{t, tr};
use crate::render::Cam;
use eframe::egui::{self, CursorIcon, Sense, vec2};
use inkboard_core::{Id, Kind, View};

/// Side of the badge, in screen points: it keeps its size at any zoom.
pub const BADGE: f32 = 22.0;
/// Space between the top right corner of the object and its badge, which sits outside the object (the resize handle is on the corner).
const GAP: f32 = 3.0;
/// An object whose larger side is below this on the screen has no badge (it would hide the object, and badges would pile up).
const MIN_OBJECT_SIDE: f32 = 8.0;
/// Share of the window (by area) that a linked object must cover, under the pointer, for zooming in to open its page. Half would open
/// pages by accident while looking around; at the highest zoom (8x) a shape 170 points wide still reaches it on a 1300 x 800 window.
const ZOOM_COVER: f32 = 0.6;
/// Time without zoom input after which the next input is a new gesture. A wheel or a pinch sends events about every 16 ms and a pause
/// to read is longer than a third of a second, so one gesture never makes two jumps.
const ZOOM_PAUSE_SECS: f64 = 0.35;
/// Zooming out opens the page back once the zoom is below this share of the arrival zoom: a small step out of the page stays on it.
const ZOOM_OUT_SLACK: f64 = 0.85;
/// Length of the fade that hides the page change.
const TRANSITION_SECS: f64 = 0.25;
/// A second press this soon after a jump belongs to the same double click: it must not act on the page just opened.
const SAME_GESTURE_SECS: f64 = 0.4;

#[derive(Default)]
pub struct Links {
    /// Pages left by following a link, the last one first to come back to.
    pub back: Vec<Id>,
    /// Time (egui clock, seconds) of the last jump by a click.
    last_jump: f64,
    /// View menu option: zooming in on a linked object that fills the window opens its page. Off until the user turns it on.
    pub zoom_into: bool,
    /// Time of the last zoom input: a pause of `ZOOM_PAUSE_SECS` before it makes the next one a new gesture.
    last_zoom_input: Option<f64>,
    /// A zoom may open or leave a page: true from the start of a gesture until it made a jump.
    armed: bool,
    /// The jumps made by zooming, the last one on top: zooming out below the arrival level of the last one goes back, and so on down the
    /// chain. Emptied by anything else that changes the page (the button, a tab, a click on a badge, another board).
    arrival: Vec<ZoomJump>,
    /// Time the last zoom jump started, for the short fade.
    transition: Option<f64>,
    /// The jump is waiting for the first frame drawn on the new page: the pause that re-arms is counted from it.
    awaiting_frame: bool,
    /// The linked objects that show their page inside themselves (deep zoom).
    pub previews: std::cell::RefCell<crate::deep_zoom::Previews>,
}

impl Links {
    /// When the fade of the last jump began, if there was one.
    #[cfg(test)]
    #[must_use]
    pub fn transition_for_test(&self) -> Option<f64> {
        self.transition
    }

    /// The linked objects that show their page inside themselves right now.
    #[cfg(test)]
    #[must_use]
    pub fn shown_previews(&self) -> Vec<Id> {
        self.previews.borrow().shown()
    }
}

/// A page opened by zooming into a link.
struct ZoomJump {
    target: Id,
    source: Id,
    /// The object of the source page that led to the target.
    object: Id,
    /// Zoom of the target page right after the jump.
    zoom: f64,
}

impl Links {
    /// A page was reached by a tab (or the page keys), not by a link: the trail of the pages followed by links ends before that page, or
    /// is forgotten when it was not on the way, and the jumps made by zooming are forgotten.
    pub fn went_to(&mut self, page: &Id) {
        match self.back.iter().position(|p| p == page) {
            Some(i) => self.back.truncate(i),
            None => self.back.clear(),
        }
        self.arrival.clear();
    }

    /// Forgets the pages to go back to: the board they belonged to was replaced.
    pub fn clear(&mut self) {
        self.back.clear();
        self.arrival.clear();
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
    /// The badge of a web address, not of a page link.
    pub web: bool,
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
        .filter(|o| (o.link.is_some() || o.url.is_some()) && page.is_visible(o))
        .filter_map(|o| {
            let web = o.url.is_some();
            let target = o.link.as_ref().or(o.url.is_some().then_some(&app.ed.current))?;
            let object = cam.rect_s(page.bounds_with(o, &lookup));
            if object.width().max(object.height()) < MIN_OBJECT_SIDE {
                return None;
            }
            let rect = badge_place(object, view);
            if !view.expand(BADGE + GAP).intersects(rect) {
                return None;
            }
            let broken = !web && !pages.contains(target);
            Some(Badge { object: o.id.clone(), rect, broken, inactive: !web && (broken || *target == app.ed.current), web })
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
            None => match self.ed.page().get(object).and_then(|o| o.url.as_deref()).and_then(|u| inkboard_core::weburl::check(u).ok()) {
                // the site only: the rest is shown, whole, by the question that comes before anything is opened
                Some(url) => tr!("Web address on {} (asks before opening)", url.host),
                None => t("The linked page was deleted"),
            },
        }
    }

    /// Sets or removes the web address of an object (one undo step); a page link is replaced. The reason comes back when it is refused;
    /// what was typed is never repeated in it.
    ///
    /// # Errors
    /// Why nothing changed, in the language of the interface.
    pub fn set_web_address(&mut self, object: &Id, address: &str) -> Result<(), String> {
        use inkboard_core::editor::SetUrlError;
        if self.view_only() {
            return Err(t("You have read-only access: this change was refused."));
        }
        self.ed.set_url(object, Some(address)).map_err(|e| match e {
            SetUrlError::ReadOnly | SetUrlError::Locked => t("The address was not changed: the object is locked or read-only."),
            SetUrlError::Missing => t("The object is gone."),
            SetUrlError::Invalid(why) => url_error_text(why),
        })
    }

    pub fn remove_web_address(&mut self, object: &Id) {
        if self.view_only() {
            return self.toast(&t("You have read-only access: this change was refused."));
        }
        if self.ed.set_url(object, None).is_err() {
            self.toast(&t("The address was not changed: the object is locked or read-only."));
        }
    }

    /// The question before a web address is opened: the whole address, with the site (in punycode when its name is not Latin) apart.
    /// Nothing is opened here, and nothing is ever opened without this.
    pub fn ask_open_address(&mut self, object: &Id) {
        if self.presenting {
            return;
        }
        self.commit_editing();
        let Some(url) = self.ed.page().get(object).and_then(|o| o.url.as_deref()).and_then(|u| inkboard_core::weburl::check(u).ok()) else { return };
        self.dialog = Some(crate::app::Dialog::OpenAddress { url });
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
        self.links.arrival.clear();
        self.links.back.push(self.ed.current.clone());
        self.show_page(target);
        // a page never looked at has the default view, which would show an empty corner
        if self.ed.page().view == View::default() {
            self.fit_pending = true;
        }
    }

    /// Returns to the page the last followed link was left from; pages deleted since are skipped.
    pub fn link_back(&mut self) {
        self.links.arrival.clear();
        while let Some(page) = self.links.back.pop() {
            if self.ed.doc.page(&page).is_some() {
                self.commit_editing();
                crate::presence::follow(self, None);
                self.show_page(page);
                return;
            }
        }
    }

    /// Returns to the page `depth` of the trail (an index of `links.back`), dropping it and the pages after it from the trail.
    pub fn link_back_to(&mut self, depth: usize) {
        let Some(page) = self.links.back.get(depth).cloned() else { return };
        self.links.back.truncate(depth);
        self.links.arrival.clear();
        if self.ed.doc.page(&page).is_some() {
            self.commit_editing();
            crate::presence::follow(self, None);
            self.show_page(page);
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
    /// Open the web address of the object, after asking.
    OpenAddress(Id),
    /// Alt on a badge: select what is under it at this world point, without the copy that Alt makes of an object.
    SelectUnder(inkboard_core::Pt),
}

impl Press {
    pub fn apply(self, app: &mut App) {
        match self {
            Press::Follow(object) => app.follow_link(&object),
            Press::OpenAddress(object) => app.ask_open_address(&object),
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
    if hit.web {
        return Some(Press::OpenAddress(hit.object));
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

/// Nothing may jump by zooming while the user is doing something else, or while the view is moved by the application.
pub fn zoom_blocked(app: &App) -> bool {
    app.presenting
        || app.screenshot.is_some()
        || app.editing.is_some()
        || app.drag.is_some()
        || app.agent.remote.following.is_some()
        || app.fit_pending
        || app.fit_selection_next
}

/// The topmost linked object under `at` that covers enough of the window and leads to another page that exists.
fn covering_link(app: &App, cam: &Cam, at: egui::Pos2) -> Option<Id> {
    let page = app.ed.page();
    let canvas = app.canvas_rect;
    page.objects.iter().rev().find_map(|o| {
        // only what has a frame: an arrow or a stroke is crossed by the pointer by chance and says nothing about what is looked at
        o.frame()?;
        let target = o.link.as_ref().filter(|t| **t != app.ed.current && app.ed.doc.page(t).is_some())?;
        let rect = cam.rect_s(page.bounds_with(o, &|id| page.get(id)));
        (target != &app.ed.current && page.is_visible(o) && rect.contains(at) && rect.intersect(canvas).area() >= ZOOM_COVER * canvas.area())
            .then(|| o.id.clone())
    })
}

/// How the page an object of `source` leads to sits inside it (deep zoom), if the object and the page are still there.
fn handover_link(app: &App, source: &Id, object: &Id) -> Option<crate::deep_zoom::Link> {
    let o = app.ed.doc.page(source)?.get(object)?;
    let target = app.ed.doc.page(o.link.as_ref()?)?;
    Some(crate::deep_zoom::Link::new(o.frame()?, target.content_bounds()))
}

/// One zoom step made by the user with the pointer at `at` (`cam` is the camera after the step). With the option on, zooming in on a
/// linked object that fills the window opens its page, and zooming out below the level reached on arrival goes back. After a jump a new
/// gesture is needed (a pause in the zoom input) for the next one, so a page never opens and closes by itself.
pub fn zoom_gesture(app: &mut App, cam: &Cam, at: egui::Pos2, zoom_in: bool, now: f64) {
    let mut smooth = false;
    if app.links.last_zoom_input.is_none_or(|t| now - t > ZOOM_PAUSE_SECS) {
        app.links.armed = true;
    }
    app.links.last_zoom_input = Some(now);
    if !app.links.zoom_into || !app.links.armed || zoom_blocked(app) {
        return;
    }
    if zoom_in {
        let Some(object) = covering_link(app, cam, at) else { return };
        let source = app.ed.current.clone();
        let (outer, link) = (app.ed.page().view, handover_link(app, &source, &object));
        // (following a link by a click forgets the jumps; a jump by zoom is one more on the chain)
        let chain = std::mem::take(&mut app.links.arrival);
        app.follow_link(&object);
        if app.ed.current == source {
            app.links.arrival = chain;
            return;
        }
        app.links.arrival = chain;
        // deep zoom: the linked page takes the place the object gave it, so that no point of the screen moves; an object that cannot
        // be matched by a view (it is turned) keeps the page fitted and the fade
        let matched = link.and_then(|l| l.view_inside(outer));
        if let Some(view) = matched {
            app.set_view(view);
            app.fit_pending = false;
        } else if app.fit_pending {
            app.fit_view(false);
            app.fit_pending = false;
        }
        let target = app.ed.current.clone();
        app.links.arrival.push(ZoomJump { target, source, object, zoom: app.ed.page().view.zoom });
        smooth = matched.is_some();
    } else {
        // only the last jump counts, and only while it is still where the user is: otherwise the chain is stale
        let top = app.links.arrival.last().map(|j| (j.target == app.ed.current && app.links.back.last() == Some(&j.source), j.zoom));
        match top {
            Some((true, zoom)) if app.ed.page().view.zoom < zoom * ZOOM_OUT_SLACK => {}
            Some((false, _)) => {
                app.links.arrival.clear();
                return;
            }
            _ => return,
        }
        let way = app.links.arrival.pop().map(|j| (j.source, j.object));
        let rest = std::mem::take(&mut app.links.arrival);
        let inner = app.ed.page().view;
        app.link_back();
        // the jumps below the one undone stay, if the page that was reached is the one that was expected (a page deleted meanwhile ends it)
        if way.as_ref().is_some_and(|(source, _)| *source == app.ed.current) {
            app.links.arrival = rest;
        }
        // the way back is the same calculation the other way round
        if let Some((source, object)) = way
            && app.ed.current == source
            && let Some(view) = handover_link(app, &source, &object).and_then(|l| l.view_outside(inner))
        {
            app.set_view(view);
            smooth = true;
        }
    }
    app.links.armed = false;
    app.links.transition = (!smooth).then_some(now);
    app.links.awaiting_frame = true;
}

/// The first frame drawn after a jump by zooming: the zoom input that goes on (a wheel with inertia) is not a new gesture until a pause
/// that starts here, and not at the time the jump was decided, which may be long before the page is on the screen.
pub fn frame_shown(app: &mut App, now: f64) {
    if std::mem::take(&mut app.links.awaiting_frame) {
        app.links.last_zoom_input = Some(app.links.last_zoom_input.map_or(now, |t| t.max(now)));
    }
}

/// The fade over the canvas just after a jump by zooming.
pub fn paint_transition(app: &mut App, ctx: &egui::Context, painter: &egui::Painter, rect: egui::Rect, background: egui::Color32) {
    let Some(start) = app.links.transition else { return };
    let now = ctx.input(|i| i.time);
    frame_shown(app, now);
    let k = (now - start) / TRANSITION_SECS;
    if !(0.0..1.0).contains(&k) {
        return;
    }
    let alpha = inkboard_core::num::to_u8((1.0 - k) * 200.0);
    painter.rect_filled(rect, 0.0, background.gamma_multiply_u8(alpha));
    ctx.request_repaint();
}
/// Side of the mark of a frame, in screen points.
const FRAME_MARK: f32 = 14.0;

/// Where the marks that tell a frame from an ordinary rectangle go: just above its top left corner, on screen only (never exported). None
/// in a presentation or a screenshot, for a frame on a hidden layer, too small on the screen or out of the view.
pub fn frame_marks(app: &App, cam: &Cam) -> Vec<egui::Rect> {
    if app.presenting || app.screenshot.is_some() {
        return Vec::new();
    }
    let page = app.ed.page();
    page.objects
        .iter()
        .filter(|o| o.is_frame() && page.is_visible(o))
        .filter_map(|o| {
            let Kind::Box(b) = &o.kind else { return None };
            let object = cam.rect_s(b.frame.aabb());
            let mark = egui::Rect::from_min_size(object.left_top() - egui::vec2(0.0, FRAME_MARK + 3.0), egui::Vec2::splat(FRAME_MARK));
            (object.width().min(object.height()) >= 3.0 * FRAME_MARK && app.canvas_rect.intersects(mark)).then_some(mark)
        })
        .collect()
}

/// Draws the badges over the canvas and shows their tooltips.
pub fn paint(app: &App, ui: &egui::Ui, painter: &egui::Painter, cam: &Cam) {
    let palette = crate::theme::current(ui.ctx());
    for mark in frame_marks(app, cam) {
        crate::icons::paint(painter, "all", mark, palette.mute);
    }
    for badge in badge_rects(app, cam) {
        // a web address is told from a page link by its color and its globe
        let fill = if badge.inactive {
            palette.mute
        } else if badge.web {
            egui::Color32::from_rgb(0xc2, 0x5e, 0x00)
        } else {
            palette.ac
        };
        painter.rect_filled(badge.rect, 6.0, fill);
        painter.rect_stroke(badge.rect, 6.0, egui::Stroke::new(1.5_f32, egui::Color32::WHITE), egui::StrokeKind::Inside);
        // a cross instead of the arrow when the page is gone
        crate::icons::paint(
            painter,
            if badge.broken {
                "close"
            } else if badge.web {
                "globe"
            } else {
                "arrow"
            },
            badge.rect.shrink(4.0),
            egui::Color32::WHITE,
        );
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

/// Why an address is refused, said in the language of the interface (never quoting it).
fn url_error_text(why: inkboard_core::weburl::UrlError) -> String {
    use inkboard_core::weburl::UrlError;
    t(match why {
        UrlError::Empty => "The address is empty",
        UrlError::TooLong => "The address is too long",
        UrlError::Scheme => "Only addresses that start with http:// or https:// are allowed",
        UrlError::Characters => "The address holds a space, a control character or a character that must be written as %XX",
        UrlError::Credentials => "An address with a user name or a password in it is not allowed",
        UrlError::Host => "The name of the site is not valid",
        UrlError::Port => "The port is not valid",
    })
}
