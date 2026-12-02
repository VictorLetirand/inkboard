//! The mini-map: the whole board in a small card at the bottom right, with the part in view outlined. Off until the View menu turns it on.
//! It is drawn by the interface only: captures, exports and the presentation never hold it.

use crate::app::App;
use crate::platform::Instant;
use eframe::egui::{self, Context, Sense, pos2, vec2};
use inkboard_core::{Id, Kind, Page, Pt, Rect};
use std::time::Duration;

/// Size of the card, in screen points.
pub const SIZE: egui::Vec2 = egui::vec2(180.0, 120.0);
/// Distance to the window's edge and to the card below.
pub const MARGIN: f32 = 12.0;
/// Narrower windows have no room for it beside the other cards.
pub const MIN_WINDOW_WIDTH: f32 = 640.0;
/// Most rectangles ever drawn: a larger board is sampled, so that its cost does not grow with it.
pub const MAX_RECTS: usize = 1_500;
/// A board that keeps changing (a drag, somebody drawing) is measured again at most this often.
const REFRESH: Duration = Duration::from_millis(250);
/// Cards of the interface that the mini-map must not cover.
const NEIGHBOURS: [&str; 6] = ["help", "pages", "zoom", "tools", "title", "back"];

#[derive(Default)]
pub struct MiniMap {
    pub on: bool,
    /// Where it was drawn on the last frame (none: not drawn).
    pub shown: Option<egui::Rect>,
    /// How many times the board was measured for it.
    pub builds: u32,
    cache: Option<Cache>,
}

struct Cache {
    /// What was measured: the revision of the board and the page.
    key: (u64, Id),
    world: Option<Rect>,
    rects: Vec<Rect>,
    at: Instant,
}

/// The board seen from above: a world rectangle shown in a card.
#[derive(Clone, Copy, Debug)]
pub struct Map {
    pub world: Rect,
    pub card: egui::Rect,
}

impl Map {
    fn scale(self) -> f64 {
        (f64::from(self.card.width()) / self.world.w.max(1e-6)).min(f64::from(self.card.height()) / self.world.h.max(1e-6))
    }

    pub fn to_card(self, p: Pt) -> egui::Pos2 {
        let (s, c, m) = (self.scale(), self.world.center(), self.card.center());
        pos2(m.x + inkboard_core::num::f32((p.x - c.x) * s), m.y + inkboard_core::num::f32((p.y - c.y) * s))
    }

    pub fn to_world(self, p: egui::Pos2) -> Pt {
        let (s, c, m) = (self.scale(), self.world.center(), self.card.center());
        Pt::new(c.x + f64::from(p.x - m.x) / s, c.y + f64::from(p.y - m.y) / s)
    }
}

/// The rectangles of the board (every `n`-th when it is large) and the rectangle that holds all of them. Arrows are left out: they take
/// the place of what they join, and measuring one asks the page for its ends.
pub fn measure(page: &Page) -> (Option<Rect>, Vec<Rect>) {
    let visible = |o: &&inkboard_core::Object| !matches!(o.kind, Kind::Connector(_)) && page.is_visible(o);
    let step = page.objects.len().div_ceil(MAX_RECTS).max(1);
    let (mut all, mut shown) = (None::<Rect>, Vec::new());
    for (i, o) in page.objects.iter().filter(visible).enumerate() {
        let r = page.bounds(o);
        all = Some(all.map_or(r, |a| a.union(&r)));
        if i % step == 0 {
            shown.push(r);
        }
    }
    (all, shown)
}

/// The measure of the page, kept while the board does not change and renewed at most every [`REFRESH`] while it does.
fn refresh(app: &mut App, ctx: &Context) {
    let key = (app.ed.revision(), app.ed.current.clone());
    let stale = match &app.minimap.cache {
        None => true,
        Some(c) if c.key == key => false,
        // another page is shown at once; the same page that changed waits its turn
        Some(c) if c.key.1 != key.1 => true,
        Some(c) => c.at.elapsed() >= REFRESH,
    };
    if stale {
        let (world, rects) = measure(app.ed.page());
        app.minimap.builds += 1;
        app.minimap.cache = Some(Cache { key, world, rects, at: Instant::now() });
    } else if app.minimap.cache.as_ref().is_some_and(|c| c.key != key) {
        ctx.request_repaint_after(REFRESH);
    }
}

pub fn show(app: &mut App, ctx: &Context) {
    app.minimap.shown = None;
    let screen = ctx.content_rect();
    if !app.minimap.on || app.presenting || app.screenshot.is_some() || screen.width() < MIN_WINDOW_WIDTH {
        return;
    }
    refresh(app, ctx);
    let Some(cache) = &app.minimap.cache else { return };
    let Some(content) = cache.world else { return };
    // above the card at the bottom right, whatever its height
    let area = |id: &str| ctx.memory(|m| m.area_rect(egui::Id::new(id)));
    let bottom = area("help").map_or(screen.bottom() - MARGIN - 42.0, |r| r.top()) - 8.0;
    let card = egui::Rect::from_min_size(pos2(screen.right() - MARGIN - SIZE.x, bottom - SIZE.y), SIZE);
    if !screen.contains_rect(card) || NEIGHBOURS.iter().filter_map(|id| area(id)).any(|other| other.intersects(card.expand(4.0))) {
        return;
    }
    let (view, canvas) = (app.ed.page().view, app.canvas_size);
    let zoom = view.zoom.max(1e-6);
    let seen = Rect::new(-view.x / zoom, -view.y / zoom, f64::from(canvas.0) / zoom, f64::from(canvas.1) / zoom);
    let map = Map { world: content.union(&seen).expand(20.0), card };
    let rects: Vec<Rect> = cache.rects.clone();
    let p = crate::theme::current(ctx);
    let mut moved_to = None;
    let response = egui::Area::new(egui::Id::new("minimap")).fixed_pos(card.min).order(egui::Order::Middle).fade_in(false).show(ctx, |ui| {
        crate::help::mark_area(ui, "area.minimap");
        crate::theme::card_frame(&p, 0)
            .show(ui, |ui| {
                let (inner, response) = ui.allocate_exact_size(SIZE, Sense::click_and_drag());
                let painter = ui.painter_at(inner);
                for r in &rects {
                    let (a, b) = (map.to_card(Pt::new(r.x, r.y)), map.to_card(Pt::new(r.x + r.w, r.y + r.h)));
                    let r = egui::Rect::from_two_pos(a, b);
                    let r = if r.width() < 1.5 || r.height() < 1.5 {
                        egui::Rect::from_center_size(r.center(), vec2(r.width().max(1.5), r.height().max(1.5)))
                    } else {
                        r
                    };
                    painter.rect_filled(r, 0.0, p.mute.gamma_multiply(0.55));
                }
                let (a, b) = (map.to_card(Pt::new(seen.x, seen.y)), map.to_card(Pt::new(seen.x + seen.w, seen.y + seen.h)));
                painter.rect_stroke(egui::Rect::from_two_pos(a, b), 0.0, egui::Stroke::new(1.5_f32, p.ac), egui::StrokeKind::Inside);
                if (response.clicked() || response.dragged() || response.drag_started())
                    && let Some(at) = response.interact_pointer_pos()
                {
                    moved_to = Some(map.to_world(at.clamp(inner.min, inner.max)));
                }
                response
            })
            .inner
    });
    app.minimap.shown = Some(card);
    drop(response);
    // the view is centered on the point: the same arithmetic as everywhere else (screen = origin + world * zoom)
    if let Some(at) = moved_to {
        let v = app.ed.page().view;
        app.set_view(inkboard_core::View { x: f64::from(canvas.0) / 2.0 - at.x * v.zoom, y: f64::from(canvas.1) / 2.0 - at.y * v.zoom, zoom: v.zoom });
    }
}
