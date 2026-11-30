//! The notices: F1 (a command, so it can be changed) on a button or a menu entry says what it is for.
//!
//! Every widget that can be asked about records where it was drawn on the frame ([`mark`]); the key looks for the mark under the
//! pointer. The texts are in [`crate::help_texts`]. While a notice is open the keyboard goes to it and to nothing else, so that what was
//! being typed or filled in is left exactly as it was.

use crate::app::App;
use crate::help_texts::{ENTRIES, Entry};
use crate::i18n::{t, tr};
use crate::keymap::Action;
use eframe::egui::{self, Event, Id, Key, LayerId, Rect, Ui};

/// What a widget recorded: where it is, on which layer, and the key its notice is found by.
#[derive(Clone)]
struct Mark {
    layer: LayerId,
    rect: Rect,
    key: String,
}

/// The open notice: an entry, or the list of all of them with what is typed to narrow it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Help {
    pub shown: Option<&'static str>,
    pub filter: String,
    /// What had the keyboard when the notice opened: it is given back when it closes.
    focus: Option<Id>,
}

fn marks_id() -> Id {
    Id::new("help-marks")
}

/// Records a whole box or window, its title bar included (as drawn on the last frame): what has no notice of its own in it is explained
/// by this one.
pub fn mark_area(ui: &Ui, key: &str) {
    let layer = ui.layer_id();
    let rect = ui.ctx().memory(|m| m.area_rect(layer.id)).unwrap_or_else(|| ui.max_rect());
    push(ui.ctx(), Mark { layer, rect, key: key.to_owned() });
}

fn push(ctx: &egui::Context, mark: Mark) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<Mark>>(marks_id()).push(mark));
}

/// Records that `rect`, on the layer of `ui`, is explained by the notice of `key` (an English label, or the name of an area).
pub fn mark(ui: &Ui, rect: Rect, key: &str) {
    let rect = rect.intersect(ui.clip_rect());
    if !rect.is_positive() {
        return;
    }
    push(ui.ctx(), Mark { layer: ui.layer_id(), rect, key: key.to_owned() });
}

/// The entry a key belongs to.
pub fn entry_for(key: &str) -> Option<&'static Entry> {
    ENTRIES.iter().find(|e| e.keys.contains(&key))
}

pub fn entry(id: &str) -> Option<&'static Entry> {
    ENTRIES.iter().find(|e| e.id == id)
}

/// The notice of what is at `at`: among the marks of the layer that is on top there, the smallest (a button inside a section), and the
/// last drawn among equals.
fn at(ctx: &egui::Context, at: egui::Pos2) -> Option<&'static Entry> {
    let marks: Vec<Mark> = ctx.data(|d| d.get_temp(marks_id())).unwrap_or_default();
    let top = ctx.layer_id_at(at);
    let here = marks.iter().filter(|m| m.rect.contains(at) && top.is_none_or(|t| t == m.layer));
    here.filter_map(|m| entry_for(&m.key).map(|e| (m.rect.area(), e))).min_by(|a, b| a.0.total_cmp(&b.0).then(std::cmp::Ordering::Greater)).map(|f| f.1)
}

/// Every key marked on the last frame with the rectangle it covers (for the tests that check nothing is left unexplained).
#[cfg(test)]
pub fn marked(ctx: &egui::Context) -> Vec<(Rect, String)> {
    ctx.data(|d| d.get_temp::<Vec<Mark>>(marks_id())).unwrap_or_default().into_iter().map(|m| (m.rect, m.key)).collect()
}

/// The start of a frame: the marks of the previous one are dropped; the key of the notices is taken before anything else sees it, and
/// while a notice is open so is the rest of the keyboard.
pub fn begin_frame(app: &mut App, ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(marks_id(), Vec::<Mark>::new()));
    if app.presenting || app.recording_shortcut() {
        return;
    }
    let events = ctx.input(|i| i.events.clone());
    let is_help = |e: &Event| matches!(e, Event::Key { key, pressed: true, modifiers, .. } if app.keymap.action_for(*key, *modifiers) == Some(Action::Help));
    if app.help.is_none() {
        if events.iter().any(is_help) {
            app.help_wanted = true;
            ctx.input_mut(|i| i.events.retain(|e| !is_help(e)));
        }
        return;
    }
    let mut close = false;
    if let Some(help) = app.help.as_mut() {
        for event in &events {
            match event {
                Event::Key { key: Key::Escape, pressed: true, .. } => close = true,
                Event::Key { key: Key::Backspace, pressed: true, .. } if help.shown.is_none() => {
                    help.filter.pop();
                }
                Event::Text(text) | Event::Ime(egui::ImeEvent::Commit(text)) if help.shown.is_none() => help.filter.push_str(text),
                _ => {}
            }
        }
    }
    if close || events.iter().any(is_help) {
        end(app, ctx);
    }
    ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Key { .. } | Event::Text(_) | Event::Ime(_) | Event::Paste(_) | Event::Copy | Event::Cut)));
}

/// A finger or a pen held still on a widget that has a notice for longer than a click lasts: asks for that notice, once per press. Such a
/// press is no longer a click, so nothing is triggered when it ends. Anywhere else (the board) a long touch keeps its usual meaning.
fn long_touch(app: &mut App, ctx: &egui::Context) -> bool {
    let click = ctx.options(|o| o.input_options.max_click_duration);
    let (held, start, origin, now, time) =
        ctx.input(|i| (i.pointer.primary_down() && i.any_touches(), i.pointer.press_start_time(), i.pointer.press_origin(), i.pointer.latest_pos(), i.time));
    if !held {
        app.help_touch_done = false;
        return false;
    }
    let (Some(start), Some(origin), Some(now)) = (start, origin, now) else { return false };
    // moved: it is a drag
    if app.help_touch_done || now.distance(origin) > 6.0 {
        return false;
    }
    if time - start <= click {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        return false;
    }
    app.help_touch_done = true;
    at(ctx, origin).is_some()
}

/// The end of a frame, everything being drawn: opens the notice that was asked for and draws the open one.
pub fn show(app: &mut App, ctx: &egui::Context) {
    // the marks of this frame are all there now: a long touch can tell whether it landed on something that has a notice
    if app.help.is_none() && !app.help_wanted && !app.presenting && !app.recording_shortcut() && long_touch(app, ctx) {
        app.help_wanted = true;
    }
    if std::mem::take(&mut app.help_wanted) {
        let found = ctx.input(|i| i.pointer.hover_pos()).and_then(|p| at(ctx, p));
        egui::Popup::close_all(ctx);
        app.help = Some(Help { shown: found.map(|e| e.id), filter: String::new(), focus: ctx.memory(egui::Memory::focused) });
    }
    let Some(mut help) = app.help.take() else {
        if let Some(id) = app.help_refocus.take() {
            ctx.memory_mut(|m| m.request_focus(id));
        }
        return;
    };
    let mut open = true;
    let width = (ctx.content_rect().width() - 48.0).clamp(240.0, 440.0);
    let height = (ctx.content_rect().height() - 160.0).max(160.0);
    let modal = egui::Modal::new(Id::new("help-notice")).show(ctx, |ui| {
        ui.set_width(width);
        egui::ScrollArea::vertical().max_height(height).show(ui, |ui| match help.shown.and_then(entry) {
            Some(found) => notice(app, ui, found, &mut help),
            None => list(ui, &mut help),
        });
        ui.separator();
        ui.horizontal(|ui| {
            if help.shown.is_some() && ui.button(t("All notices")).clicked() {
                help.shown = None;
                help.filter.clear();
            }
            if ui.button(t("Close")).clicked() {
                open = false;
            }
        });
    });
    // a click beside the box closes it
    app.help = Some(help);
    if !open || modal.backdrop_response.clicked() {
        end(app, ctx);
    }
    ctx.request_repaint();
}

/// Closes the notice and gives the keyboard back to what had it.
fn end(app: &mut App, ctx: &egui::Context) {
    if let Some(id) = app.help.take().and_then(|h| h.focus) {
        app.help_refocus = Some(id);
        ctx.request_repaint();
    }
}

fn notice(app: &App, ui: &mut Ui, found: &Entry, help: &mut Help) {
    ui.heading(t(found.title));
    ui.add_space(4.0);
    ui.label(t(found.body));
    // the shortcut in force, never one written in the text
    if let Some(action) = found.action {
        let keys = app.keymap.label(action);
        if !keys.is_empty() {
            ui.add_space(4.0);
            ui.label(egui::RichText::new(tr!("Shortcut: {}", keys)).strong());
        }
    }
    if !found.see.is_empty() {
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(t("See also:"));
            for other in found.see.iter().filter_map(|id| entry(id)) {
                if ui.link(t(other.title)).clicked() {
                    help.shown = Some(other.id);
                }
            }
        });
    }
}

fn list(ui: &mut Ui, help: &mut Help) {
    ui.heading(t("Notices"));
    let typed = if help.filter.is_empty() { t("Type to filter") } else { help.filter.clone() };
    ui.label(egui::RichText::new(typed).weak());
    ui.add_space(4.0);
    let wanted = help.filter.trim().to_lowercase();
    for found in ENTRIES {
        let title = t(found.title);
        let matches = wanted.is_empty() || title.to_lowercase().contains(&wanted) || t(found.body).to_lowercase().contains(&wanted);
        if matches && ui.link(title).clicked() {
            help.shown = Some(found.id);
        }
    }
}
