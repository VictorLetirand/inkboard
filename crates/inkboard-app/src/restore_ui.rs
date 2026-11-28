//! Restore points: manual and automatic copies of the board in the data folder, and the window that lists them (see `inkboard_core::restore`).
//!
//! Opening a point never overwrites a file: the content becomes an unsaved board, and the board it replaces is kept as an automatic point first.

use crate::app::App;
use crate::i18n::{t, tr};
use crate::platform;
use eframe::egui;
use inkboard_core::restore::{self, Entry, Kind, Point};
use inkboard_core::serial::LoadError;
use std::path::PathBuf;

/// Seconds between two automatic points.
pub const AUTO_INTERVAL_SECS: u64 = 600;

fn system_clock() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The list of the window, for one board.
struct Listing {
    key: String,
    entries: Vec<Entry>,
    error: Option<String>,
}

pub struct RestoreUi {
    /// Root folder of the restore points. `None` turns the feature off: tests leave it empty (never the real data folder).
    pub dir: Option<PathBuf>,
    /// Seconds since the Unix epoch (replaceable in tests).
    pub clock: fn() -> u64,
    /// The window is shown.
    pub open: bool,
    listing: Option<Listing>,
    /// What was read about the points already listed (the list is read again each time the window opens).
    summaries: restore::SummaryCache,
    /// Time of the last automatic point, or of the first look at the board.
    last_auto: Option<u64>,
    /// Revision and text being typed at the last frame: what tells that the board changed.
    seen: Option<(u64, Option<String>)>,
    /// The board changed (and was left unsaved) since the last point.
    changed: bool,
    /// The failure of an automatic point was already reported (it is reported once).
    auto_failed: bool,
    /// Opening failed: shown in the window.
    open_error: Option<String>,
}

impl RestoreUi {
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self {
            dir,
            clock: system_clock,
            open: false,
            listing: None,
            summaries: restore::SummaryCache::default(),
            last_auto: None,
            seen: None,
            changed: false,
            auto_failed: false,
            open_error: None,
        }
    }

    #[cfg(test)]
    pub fn listed_count(&self) -> Option<usize> {
        self.listing.as_ref().map(|l| l.entries.len())
    }

    #[cfg(test)]
    pub fn set_open_error_for_test(&mut self, message: &str) {
        self.open_error = Some(message.to_owned());
    }

    #[cfg(test)]
    pub fn open_error_for_test(&self) -> Option<&str> {
        self.open_error.as_deref()
    }

    /// Forgets what was tracked about the previous board (called where a board is replaced).
    pub fn reset_tracking(&mut self) {
        self.last_auto = None;
        self.seen = None;
        self.changed = false;
    }

    #[cfg(test)]
    pub fn listed_name(&self, index: usize) -> Option<String> {
        self.listing.as_ref()?.entries.get(index)?.summary.as_ref().ok().map(|s| s.name.clone())
    }

    /// Board the window's list was read for.
    #[cfg(test)]
    pub fn listed_key(&self) -> Option<&str> {
        self.listing.as_ref().map(|l| l.key.as_str())
    }
}

/// "5 min ago".
fn age(now: u64, time: u64) -> String {
    let secs = now.saturating_sub(time);
    match secs {
        0..=59 => t("just now"),
        60..=3599 => tr!("{} min ago", secs / 60),
        3600..=86399 => tr!("{} h ago", secs / 3600),
        _ => tr!("{} d ago", secs / 86400),
    }
}

impl App {
    /// Restore points need a folder, a desktop, and a board of one's own (not somebody else's shared board, nor one being hosted).
    pub fn restore_available(&self) -> bool {
        // a session being started: only the desktop can host one, the web `Share` has no such field
        #[cfg(not(target_arch = "wasm32"))]
        if self.share.starting.is_some() {
            return false;
        }
        self.restore.dir.is_some() && platform::PERSISTS && !self.guest_active() && self.guest.is_none() && self.share.host.is_none()
    }

    /// Shows the window with a fresh list.
    pub fn open_restore_window(&mut self) {
        self.restore.open = true;
        self.restore.listing = None;
        self.restore.open_error = None;
    }

    fn restore_key(&self) -> String {
        restore::board_key(self.path.as_deref())
    }

    /// The board as it is now, text being typed included.
    fn restore_snapshot(&self) -> inkboard_core::Document {
        self.pending_document().unwrap_or_else(|| self.ed.doc.clone())
    }

    /// Writes a point of the current board. The error is returned, not shown.
    fn write_restore_point(&mut self, kind: Kind) -> Result<Point, LoadError> {
        self.write_restore_point_sparing(kind, None)
    }

    /// [`Self::write_restore_point`], without purging `spare` (the point about to be opened).
    fn write_restore_point_sparing(&mut self, kind: Kind, spare: Option<&Point>) -> Result<Point, LoadError> {
        let Some(root) = self.restore.dir.clone() else {
            return Err(LoadError::Io(std::io::Error::other("restore points are off")));
        };
        let mut doc = self.restore_snapshot();
        // a copy of the board, never the open board itself
        doc.prune_assets();
        let now = (self.restore.clock)();
        let point = restore::create_sparing(&root, &self.restore_key(), &doc, kind, now, spare)?;
        self.restore.changed = false;
        self.restore.listing = None;
        Ok(point)
    }

    /// "Create restore point".
    pub fn create_restore_point(&mut self) {
        if !self.restore_available() {
            return;
        }
        match self.write_restore_point(Kind::Manual) {
            Ok(_) => self.toast(&t("Restore point created")),
            Err(e) => self.toast(&tr!("Cannot create the restore point: {}", e)),
        }
    }

    /// Called every frame: an automatic point when the board changed and ten minutes passed since the last one.
    pub fn restore_tick(&mut self) {
        if !self.restore_available() {
            return;
        }
        let now = (self.restore.clock)();
        let seen = (self.ed.revision(), self.editing.as_ref().filter(|_| self.editing_pending()).map(|e| e.buf.clone()));
        if self.restore.seen.as_ref() != Some(&seen) {
            // opening or creating a board changes the revision too, but leaves it saved: not a change to protect
            if self.restore.seen.is_some() && self.dirty() {
                self.restore.changed = true;
            }
            self.restore.seen = Some(seen);
        }
        // a clock that went back starts the countdown again from now
        let last = self.restore.last_auto.filter(|last| *last <= now).unwrap_or(now);
        self.restore.last_auto = Some(last);
        if !self.restore.changed || now.saturating_sub(last) < AUTO_INTERVAL_SECS {
            return;
        }
        self.restore.last_auto = Some(now);
        match self.write_restore_point(Kind::Auto) {
            Ok(_) => self.restore.auto_failed = false,
            Err(e) if !self.restore.auto_failed => {
                self.restore.auto_failed = true;
                self.toast(&tr!("Automatic restore point failed: {}", e));
            }
            Err(_) => {}
        }
    }

    /// Opens a point as an unsaved board. Nothing changes when the point cannot be read or the current board cannot be kept first.
    pub fn open_restore_point(&mut self, point: &Point) {
        if !self.restore_available() {
            return;
        }
        let doc = match restore::load(point) {
            Ok(doc) if !doc.pages.is_empty() => doc,
            Ok(_) => return self.restore_open_failed(&t("the restore point has no page")),
            Err(e) => return self.restore_open_failed(&e.to_string()),
        };
        self.commit_editing();
        if let Err(e) = self.write_restore_point_sparing(Kind::Auto, Some(point)) {
            return self.restore_open_failed(&tr!("the current board could not be kept first: {}", e));
        }
        let was_saved = self.path.is_some();
        self.ed.reset(doc);
        self.sel.clear();
        self.textures.clear();
        self.fit_pending = true;
        self.path = None;
        self.disk_mtime = None;
        self.saved_rev = self.ed.revision().wrapping_sub(1);
        self.restore.reset_tracking();
        self.links.clear();
        self.cancel_pdf();
        self.restore.open = false;
        self.restore.open_error = None;
        self.toast(&if was_saved {
            t("Restore point opened as a new board. The previous board was kept as an automatic point: reopen its file to find it.")
        } else {
            t("Restore point opened as a new board. The previous board was kept as an automatic point in this list.")
        });
    }

    fn restore_open_failed(&mut self, why: &str) {
        let message = tr!("Cannot open the restore point: {}", why);
        self.restore.open_error = Some(message.clone());
        self.toast(&message);
    }

    fn restore_refresh(&mut self) {
        let (Some(root), key) = (self.restore.dir.clone(), self.restore_key()) else { return };
        self.restore.listing = Some(match restore::list_cached(&root, &key, &mut self.restore.summaries) {
            Ok(entries) => Listing { key, entries, error: None },
            Err(e) => Listing { key, entries: Vec::new(), error: Some(e.to_string()) },
        });
    }
}

/// The window listing the points of the current board.
pub fn show(app: &mut App, ctx: &egui::Context) {
    if !app.restore.open {
        return;
    }
    if !app.restore_available() || app.presenting {
        app.restore.open = false;
        return;
    }
    // the board may have been replaced since the list was read (another file opened, saved under another name)
    if app.restore.listing.as_ref().is_none_or(|l| l.key != app.restore_key()) {
        app.restore_refresh();
    }
    let now = (app.restore.clock)();
    let mut create = false;
    let mut close = false;
    let mut chosen: Option<Point> = None;
    let width = (ctx.content_rect().width() - 24.0 - 30.0).clamp(180.0, 400.0);
    let max_height = (ctx.content_rect().height() - 120.0).max(120.0);
    egui::Window::new("restore_points").title_bar(false).resizable(false).collapsible(false).anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0)).show(
        ctx,
        |ui| {
            crate::help::mark_area(ui, "area.restore");
            ui.set_width(width);
            ui.horizontal(|ui| {
                ui.heading(t("Restore points"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::theme::icon_button(ui, "close", false, true).on_hover_text(t("Close")).clicked() {
                        close = true;
                    }
                });
            });
            if ui.button(t("Create restore point")).clicked() {
                create = true;
            }
            if let Some(e) = &app.restore.open_error {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            ui.separator();
            let Some(listing) = app.restore.listing.as_ref() else { return };
            if let Some(e) = &listing.error {
                ui.colored_label(ui.visuals().error_fg_color, tr!("Cannot read the restore points: {}", e));
            } else if listing.entries.is_empty() {
                ui.label(t("No restore point for this board yet."));
            }
            egui::ScrollArea::vertical().max_height(max_height).auto_shrink([false, true]).show(ui, |ui| {
                for entry in &listing.entries {
                    ui.horizontal_wrapped(|ui| {
                        let kind = if entry.point.kind == Kind::Manual { t("Manual") } else { t("Automatic") };
                        match &entry.summary {
                            Ok(s) => {
                                ui.label(format!("{} - {} - {} - {}", s.name, age(now, entry.point.time), kind, tr!("{} page(s)", s.pages)));
                                if ui.button(t("Open")).clicked() {
                                    chosen = Some(entry.point.clone());
                                }
                            }
                            Err(e) => {
                                ui.colored_label(ui.visuals().error_fg_color, tr!("{} - {} - unreadable: {}", age(now, entry.point.time), kind, e));
                            }
                        }
                    });
                }
            });
        },
    );
    if create {
        app.create_restore_point();
    }
    if let Some(point) = chosen {
        app.open_restore_point(&point);
    }
    if close {
        app.restore.open = false;
    }
}
