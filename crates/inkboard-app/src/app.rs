//! Application state, files, keyboard shortcuts and the main loop.

use crate::fonts::{self, EguiMeasurer};
use crate::i18n::{t, tr};
use crate::keymap::{Action, Keymap};
use crate::platform::{self, Incoming, Instant};
use crate::render::TextureCache;
use crate::tools::{Drag, Editing, Tool};
use crate::ui;
use eframe::egui::{self, Key, Modifiers};
use inkboard_core::editor::Order;
use inkboard_core::num;
use inkboard_core::{Arrowhead, Asset, BgPreset, BoxGeom, Color, Document, Editor, Format, Id, Kind, Label, Object, Page, Pt, Rect, Route, Style, View};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What the export dialog asked for.
pub struct ExportReq {
    pub ext: &'static str,
    /// Page indices, in board order.
    pub pages: Vec<usize>,
    /// Export only the selected objects (of the current page).
    pub selection_only: bool,
    /// PNG scale (1 to 3).
    pub scale: u8,
}

/// A file produced by an export; `Err("")` means "nothing to export" for that file.
pub struct ExportFile {
    pub name: String,
    pub data: Result<Vec<u8>, String>,
}

fn static_ext(ext: &str) -> &'static str {
    ["png", "svg", "pdf", "excalidraw", "canvas", "mmd"].into_iter().find(|e| *e == ext).unwrap_or("drawio")
}

pub enum Dialog {
    Mermaid {
        text: String,
        new_board: bool,
        error: Option<String>,
    },
    RenamePage {
        id: Id,
        name: String,
    },
    Shortcuts {
        filter: String,
        recording: Option<Action>,
    },
    /// Export of `ext` (png, svg, pdf, excalidraw, canvas): the pages ticked, the selection-only option and the PNG scale (1 to 3).
    Export {
        ext: &'static str,
        pages: Vec<bool>,
        selection_only: bool,
        scale: u8,
    },
    /// Confirmation before replacing a board that has unsaved changes with a new one.
    ConfirmNew,
    /// The web address of the object `id`, being typed.
    WebAddress {
        id: Id,
        text: String,
        error: Option<String>,
    },
    /// The question before a web address is opened.
    OpenAddress {
        url: inkboard_core::weburl::WebUrl,
    },
    /// LaTeX formula: insertion, or editing of the object `editing`.
    Formula {
        src: String,
        editing: Option<Id>,
        preview: FormulaPreview,
    },
}

/// Typeset preview of the formula being typed (recomputed when the source changes).
#[derive(Default)]
pub struct FormulaPreview {
    pub src: Option<String>,
    pub tex: Option<egui::TextureHandle>,
    pub error: Option<String>,
}

/// Performance measurement (`--bench`): frame build time, in milliseconds.
#[derive(Default)]
pub struct Bench {
    pub frame_ms: Vec<f64>,
    /// Time of an object lookup under the pointer (hover), in milliseconds.
    pub pick_ms: Vec<f64>,
    /// Close-up view (100 % zoom) instead of "fit all".
    pub close_up: bool,
}

/// Raw image: width, height, RGBA pixels.
pub type RawImage = (usize, usize, Vec<u8>);

/// Caches rebuilt when the document revision changes: positions by id and the spatial index.
pub struct Caches {
    pub rev: u64,
    pub page: Id,
    pub len: usize,
    pub ids: std::collections::HashMap<Id, usize>,
    pub spatial: Option<inkboard_core::spatial::SpatialIndex>,
    /// Duration of the last rebuild (ms).
    pub build_ms: f64,
}

impl Default for Caches {
    fn default() -> Self {
        Self { rev: u64::MAX, page: Id::new(), len: 0, ids: std::collections::HashMap::default(), spatial: None, build_ms: 0.0 }
    }
}

/// Below this many objects a linear scan is simpler and just as fast: no spatial index.
pub(crate) const INDEX_MIN_OBJECTS: usize = 400;

#[expect(clippy::struct_excessive_bools, reason = "independent UI states (panels, modes, pending actions)")]
pub struct App {
    pub caches: Caches,
    pub bench: Option<Bench>,
    /// Scripted large-board session with icons (`--bench-icons`).
    pub icon_bench: Option<crate::bench_icons::IconBench>,
    pub keymap: Keymap,
    /// Last pen pressure received (0..1) during a contact, when the hardware provides it.
    pub pen_force: Option<f32>,
    /// Reads an image from the system clipboard (replaceable in tests).
    pub system_image: fn() -> Option<RawImage>,
    /// Is the pen used on its eraser end? (via `inkboard-pen`); replaceable in tests.
    pub eraser_probe: fn() -> bool,
    /// Pen diagnostics (`--pen-test`).
    pub pen_test: Option<crate::pen_test::PenReport>,
    /// Local server of `inkboard-mcp` live mode (absent in tests and screenshots).
    pub live: Option<crate::live::LiveServer>,
    /// Change reference for the `board_changes` tool (what the user changed since the agent last looked).
    pub tracker: Option<crate::live::Tracker>,
    /// Cursor, halos and setting of the MCP agent's presence (cosmetic only).
    pub agent: crate::presence::AgentPresence,
    /// Shared session (host side): off until the user clicks "Share".
    pub share: crate::share_ui::Share,
    /// Modification time of the open file at the last read or write (see `watch.rs`).
    pub disk_mtime: Option<std::time::SystemTime>,
    pub last_watch: Instant,
    /// World point of the last right click (table context menu).
    pub ctx_pos: Pt,
    pub keymap_path: Option<PathBuf>,
    pub ui_dark: bool,
    /// The style panel shows the layer list.
    pub layers_open: bool,
    /// Find bar (Ctrl+F), when open.
    pub search: Option<crate::search_ui::Search>,
    /// Restore points: folder (empty in tests), clock, window.
    pub restore: crate::restore_ui::RestoreUi,
    /// Links from objects to pages: the pages to go back to.
    pub links: crate::links_ui::Links,
    /// Interface language choice (system language, or forced).
    pub lang_pref: crate::i18n::Pref,
    /// Setting "Use built-in fonts" (the embedded set is also used during any shared session) and the set currently installed.
    pub fonts_pref: bool,
    pub fonts_embedded: bool,
    /// Laser pointer trail: screen positions and instants.
    pub laser: Vec<(egui::Pos2, Instant)>,
    /// Id of the main menu (to open it in `--ui-demo menu` screenshots).
    pub menu_popup: Option<egui::Id>,
    /// Screenshot demo: `menu`, `panel`, `dark` (comma-separated).
    pub ui_demo: String,
    pub edit_demo: bool,
    /// Screenshot demo: inserts a few typeset formulas.
    pub formula_demo: bool,
    pub ed: Editor,
    pub sel: Vec<Id>,
    pub tool: Tool,
    pub tool_lock: bool,
    pub drag: Option<Drag>,
    pub draft: Option<Object>,
    pub clipboard: Vec<Object>,
    pub clipboard_assets: Vec<(Id, Asset)>,
    pub path: Option<PathBuf>,
    pub saved_rev: u64,
    pub textures: TextureCache,
    pub measurer: EguiMeasurer,
    pub editing: Option<Editing>,
    /// Style applied to new objects.
    pub style: Style,
    pub label: Label,
    pub route: Route,
    /// Arrowhead given to the next freehand strokes.
    pub pen_head: Arrowhead,
    pub snap: bool,
    /// The template waiting for the answer to "Unsaved changes", for "New from template".
    pub pending_template: Option<crate::templates::Template>,
    /// The mini-map of the board (View menu).
    pub minimap: crate::minimap::MiniMap,
    /// The PDF being imported (desktop only: the web client has no PDF reader).
    #[cfg(not(target_arch = "wasm32"))]
    pub pdf_job: Option<crate::pdf_ui::PdfJob>,
    pub toast: Option<(String, Instant)>,
    pub dialog: Option<Dialog>,
    /// The open notice (F1), and whether the key has just been pressed: it is opened once the frame is drawn.
    pub help: Option<crate::help::Help>,
    pub help_wanted: bool,
    /// The notice of the current long touch has been asked for (once per press).
    pub help_touch_done: bool,
    pub help_refocus: Option<egui::Id>,
    /// Placement of the text lines by the text editor on the last frame (tests).
    pub editor_probe: Option<crate::rich_edit::EditorProbe>,
    /// Icon library palette.
    pub palette: crate::library::Palette,
    pub prop_edit: Option<Vec<Object>>,
    pub space_down: bool,
    pub screenshot: Option<PathBuf>,
    pub frames: u32,
    pub fit_pending: bool,
    /// Presentation mode: full screen, no interface, page-by-page navigation.
    pub presenting: bool,
    /// Request to enter (`true`) or leave (`false`) presentation mode, handled on the next frame.
    pub present_req: Option<bool>,
    /// Tool that was active before the presentation.
    pub prev_tool: Tool,
    /// Timer: end instant and total duration.
    pub timer: Option<(Instant, Duration)>,
    /// The "time's up" warning of the current timer has been shown.
    pub timer_done: bool,
    pub last_autosave: Instant,
    /// The last automatic backup failed (the error has been shown once).
    pub autosave_failed: bool,
    pub last_title: String,
    pub paste_count: u32,
    /// When the last paste event arrived and when Ctrl / Cmd was last down (see `image_paste_released`).
    pub last_paste_at: Option<Instant>,
    pub command_down_at: Option<Instant>,
    pub canvas_size: (f32, f32),
    /// What the floating cards cover at the top and at the bottom of the canvas, as drawn on the last frame: a fitted view stays clear.
    pub covered: (f32, f32),
    pub fit_selection_next: bool,
    pub pending_open: Option<PathBuf>,
    pub canvas_rect: egui::Rect,
    /// Shared session joined as a guest (see `session_guest.rs`), the state of its mirror, and the "Join" window (`join_ui.rs`).
    pub guest: Option<Box<crate::session_guest::GuestSession>>,
    pub mirror: crate::session_guest::MirrorState,
    pub join: crate::join_ui::JoinUi,
}

fn autosave_path() -> PathBuf {
    platform::data_dir().join("autosave.inkboard.json")
}

/// An empty board, named in the language of the interface (a file that is opened keeps its own name).
fn blank_board() -> Document {
    Document::new(&t("Untitled"))
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, open: Option<PathBuf>, screenshot: Option<PathBuf>) -> Self {
        Self::build(cc, open, screenshot, true)
    }

    /// `restore`: reloads the last autosave (disabled in tests).
    #[allow(clippy::too_many_lines)] // one flat list of field initialisers
    pub fn build(cc: &eframe::CreationContext<'_>, open: Option<PathBuf>, screenshot: Option<PathBuf>, restore: bool) -> Self {
        // like the language, the font setting is read only for the real application (tests use the system set)
        let fonts_pref = restore && fonts::load_embedded_pref();
        let fonts_embedded = fonts_pref || fonts::ALWAYS_EMBEDDED;
        fonts::apply(&cc.egui_ctx, fonts_embedded);
        // the language is read from the settings only for the real application (tests stay in English)
        let lang_pref = if restore {
            let p = crate::i18n::load_pref();
            crate::i18n::set(crate::i18n::resolve(p));
            p
        } else {
            crate::i18n::Pref::Lang(crate::i18n::Lang::En)
        };
        crate::theme::apply(&cc.egui_ctx, false);
        // Ctrl+= / Ctrl+- / Ctrl+0 zoom the board only, not the whole interface
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let measurer = EguiMeasurer(cc.egui_ctx.clone());
        let mut app = Self {
            caches: Caches::default(),
            bench: None,
            icon_bench: None,
            keymap: Keymap::default(),
            pen_force: None,
            system_image: platform::system_image,
            eraser_probe: inkboard_pen::eraser_active,
            pen_test: None,
            live: None,
            tracker: None,
            agent: crate::presence::AgentPresence::new(!restore || crate::presence::load_animate(), screenshot.is_some()),
            share: crate::share_ui::Share::new(restore),
            disk_mtime: None,
            last_watch: Instant::now(),
            ctx_pos: Pt::ZERO,
            keymap_path: None,
            ui_dark: false,
            layers_open: false,
            search: None,
            links: crate::links_ui::Links::default(),
            restore: crate::restore_ui::RestoreUi::new((restore && platform::PERSISTS).then(|| platform::data_dir().join("restore"))),
            lang_pref,
            fonts_pref,
            fonts_embedded,
            laser: Vec::new(),
            menu_popup: None,
            ui_demo: String::new(),
            edit_demo: false,
            formula_demo: false,
            ed: Editor::new(blank_board()),
            sel: Vec::new(),
            tool: Tool::Select,
            tool_lock: false,
            drag: None,
            draft: None,
            clipboard: Vec::new(),
            clipboard_assets: Vec::new(),
            path: None,
            saved_rev: 0,
            textures: TextureCache::default(),
            measurer,
            editing: None,
            style: Style::default(),
            label: Label::default(),
            route: Route::Straight,
            pen_head: Arrowhead::None,
            snap: false,
            pending_template: None,
            minimap: crate::minimap::MiniMap::default(),
            #[cfg(not(target_arch = "wasm32"))]
            pdf_job: None,
            toast: None,
            dialog: None,
            help: None,
            help_wanted: false,
            help_touch_done: false,
            help_refocus: None,
            prop_edit: None,
            space_down: false,
            screenshot,
            frames: 0,
            fit_pending: true,
            presenting: false,
            present_req: None,
            prev_tool: Tool::Select,
            timer: None,
            palette: crate::library::Palette::default(),
            editor_probe: None,
            timer_done: false,
            last_autosave: Instant::now(),
            autosave_failed: false,
            last_title: String::new(),
            paste_count: 0,
            last_paste_at: None,
            command_down_at: None,
            canvas_size: (1000.0, 700.0),
            covered: (0.0, 0.0),
            fit_selection_next: false,
            pending_open: None,
            canvas_rect: egui::Rect::ZERO,
            guest: None,
            mirror: crate::session_guest::MirrorState::default(),
            join: crate::join_ui::JoinUi::default(),
        };
        if restore && platform::PERSISTS {
            app.load_keymap();
        }
        let mut restored = false;
        match open {
            // fonts only exist after the first frame: opening is deferred
            Some(p) => app.pending_open = Some(p),
            None if restore && platform::PERSISTS && app.screenshot.is_none() => {
                let a = autosave_path();
                if a.exists() && inkboard_core::serial::load(&a).map(|d| app.ed.reset(d)).is_ok() {
                    restored = true;
                    app.toast(&t("Previous board restored"));
                }
            }
            None => {}
        }
        app.saved_rev = app.ed.revision();
        if restored {
            // the safety copy is not a saved file: the board stays "unsaved", so that "New" asks before replacing it
            app.saved_rev = app.saved_rev.wrapping_sub(1);
        }
        app
    }

    /// Custom shortcuts saved next to the autosave (an unreadable file is reported and ignored).
    fn load_keymap(&mut self) {
        let kp = autosave_path().with_file_name("keymap.json");
        match std::fs::read(&kp) {
            Ok(bytes) => match Keymap::decode_text(&bytes).and_then(|text| Keymap::from_json(&text)) {
                Ok((km, ignored)) => {
                    let mut notes = Vec::new();
                    if ignored > 0 {
                        notes.push(tr!("Shortcuts: {} invalid entries ignored", ignored));
                    }
                    notes.extend(km.abandoned_notice());
                    self.keymap = km;
                    if !notes.is_empty() {
                        self.toast(&notes.join(" - "));
                    }
                }
                Err(e) => self.toast(&tr!("Shortcuts file ignored: {}", e)),
            },
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => self.toast(&tr!("Shortcuts file ignored: {}", e)),
            Err(_) => {}
        }
        self.keymap_path = Some(kp);
    }

    /// Updates the caches if the document changed since they were built.
    pub fn refresh_caches(&mut self) {
        let page = self.ed.page();
        if self.caches.rev == self.ed.revision() && self.caches.page == page.id && self.caches.len == page.objects.len() {
            return;
        }
        let t0 = Instant::now();
        let ids = inkboard_core::spatial::id_index(page);
        let spatial = (page.objects.len() >= INDEX_MIN_OBJECTS).then(|| inkboard_core::spatial::SpatialIndex::build(page, &ids));
        self.caches =
            Caches { rev: self.ed.revision(), page: page.id.clone(), len: page.objects.len(), ids, spatial, build_ms: t0.elapsed().as_secs_f64() * 1000.0 };
    }

    /// True during a gesture that modifies objects without going through the history: the spatial index is then stale.
    pub fn objects_moving(&self) -> bool {
        matches!(self.drag, Some(Drag::Move { .. } | Drag::Resize { .. } | Drag::Rotate { .. } | Drag::Endpoint { .. } | Drag::Via { .. }))
            || self.prop_edit.is_some()
    }

    /// Topmost object under `w` (using the spatial index when valid).
    pub fn pick_at(&mut self, w: Pt, tol: f64) -> Option<usize> {
        self.refresh_caches();
        let page = self.ed.page();
        let ids = &self.caches.ids;
        let get = |id: &Id| ids.get(id).map(|&i| &page.objects[i]);
        let cands = if self.objects_moving() { None } else { self.caches.spatial.as_ref().map(|s| s.query_point(w, tol)) };
        page.pick_with(w, tol, &get, cands.as_deref())
    }

    /// Objects in a selection rectangle (marquee).
    pub fn rect_select(&mut self, r: Rect, contain: bool) -> Vec<Id> {
        self.refresh_caches();
        let page = self.ed.page();
        match (&self.caches.spatial, self.objects_moving()) {
            (Some(ix), false) => page.objects_in_rect_idx(r, contain, ix),
            _ => page.objects_in_rect(r, contain),
        }
    }

    /// The fonts every participant of a shared session must have in common (host or guest), plus the user's setting.
    pub fn wants_embedded_fonts(&self) -> bool {
        fonts::ALWAYS_EMBEDDED || self.fonts_pref || self.guest.is_some() || self.share.host.is_some()
    }

    /// Switches between the system and the embedded fonts when a session starts or ends or the setting changes (takes effect next frame).
    pub fn sync_fonts(&mut self, ctx: &egui::Context) {
        let want = self.wants_embedded_fonts();
        if want != self.fonts_embedded {
            fonts::apply(ctx, want);
            self.fonts_embedded = want;
            ctx.request_repaint();
        }
    }

    pub fn toast(&mut self, msg: &str) {
        self.toast = Some((msg.to_owned(), Instant::now()));
    }

    /// Starts (or restarts) the countdown timer.
    pub fn start_timer(&mut self, minutes: u64) {
        let d = Duration::from_secs(minutes * 60);
        self.timer = Some((Instant::now() + d, d));
        self.timer_done = false;
    }

    pub fn dirty(&self) -> bool {
        self.ed.revision() != self.saved_rev || self.editing_pending()
    }

    pub fn title(&self) -> String {
        let name = self.path.as_ref().and_then(|p| p.file_name()).and_then(|n| n.to_str()).map_or_else(|| self.ed.doc.name.clone(), str::to_owned);
        format!("{}{} — Inkboard", if self.dirty() { "● " } else { "" }, name)
    }

    /// "New board": asks first when the current board has content and unsaved changes (the safety copy stays until confirmed).
    pub fn request_new_document(&mut self) {
        self.pending_template = None;
        if self.dirty() && self.ed.doc.pages.iter().any(|p| !p.objects.is_empty()) {
            self.dialog = Some(Dialog::ConfirmNew);
        } else {
            self.new_document();
        }
    }

    /// "New from template": as "New board" (the same question when the board has unsaved changes), then the template instead of an
    /// empty board.
    pub fn request_new_from_template(&mut self, template: crate::templates::Template) {
        self.pending_template = Some(template);
        if self.dirty() && self.ed.doc.pages.iter().any(|p| !p.objects.is_empty()) {
            self.dialog = Some(Dialog::ConfirmNew);
        } else {
            self.start_pending_board();
        }
    }

    /// A new board: the template chosen with the question that is being answered, or an empty one.
    pub fn start_pending_board(&mut self) {
        self.new_document();
        if let Some(template) = self.pending_template.take() {
            self.ed.reset(template.document());
            self.restore.reset_tracking();
            self.saved_rev = self.ed.revision();
            self.fit_pending = true;
        }
    }

    /// Ends the import of a PDF, if one is running (the board it was for is replaced). Nothing on the web.
    pub fn cancel_pdf(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        self.pdf_cancel();
    }

    pub fn new_document(&mut self) {
        self.ed.reset(blank_board());
        self.restore.reset_tracking();
        self.links.clear();
        self.cancel_pdf();
        self.path = None;
        self.sel.clear();
        self.textures.clear();
        self.saved_rev = self.ed.revision();
        self.fit_pending = true;
        let _ = std::fs::remove_file(autosave_path());
    }

    pub fn open_path(&mut self, path: &Path) {
        // a PDF is not a board: its pages are drawn and added, away from the interface
        #[cfg(not(target_arch = "wasm32"))]
        if path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
            return self.start_pdf_import(path);
        }
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let content = match std::fs::read_to_string(path) {
            Ok(c) => c,
            Err(e) => return self.toast(&tr!("Cannot read file: {}", e)),
        };
        self.open_text(name, &content, Some(path));
    }

    /// Opens a file the browser handed over: a name and bytes, no path on disk.
    pub fn open_bytes(&mut self, name: &str, bytes: &[u8]) {
        match std::str::from_utf8(bytes) {
            Ok(content) => self.open_text(name, content, None),
            Err(e) => self.toast(&tr!("Cannot read file: {}", e)),
        }
    }

    fn open_text(&mut self, name: &str, content: &str, path: Option<&Path>) {
        match crate::library::import(name, content, &self.measurer) {
            Ok(imp) => {
                let native = inkboard_formats::detect(name, content) == Some(inkboard_formats::Format::Native);
                let mut doc = imp.doc;
                if !native {
                    Path::new(name).file_stem().and_then(|n| n.to_str()).unwrap_or("Imported").clone_into(&mut doc.name);
                }
                self.ed.reset(doc);
                self.restore.reset_tracking();
                self.links.clear();
                self.cancel_pdf();
                self.sel.clear();
                self.textures.clear();
                self.fit_pending = true;
                self.path = path.filter(|_| native).map(Path::to_path_buf);
                self.disk_mtime = path.and_then(crate::watch::mtime);
                self.saved_rev = self.ed.revision();
                let note = imp.report.summary();
                self.toast(&if note.is_empty() { tr!("\"{}\" opened", name) } else { tr!("\"{}\" opened — {}", name, note) });
            }
            Err(e) => self.toast(&tr!("Cannot open: {}", e)),
        }
    }

    /// On the desktop the chosen file is opened at once; in a browser it arrives later (see `App::poll_platform`).
    pub fn open_dialog(&mut self) {
        if let Some(p) = platform::pick_board() {
            self.open_path(&p);
        }
    }

    pub fn save(&mut self) {
        match self.path.clone() {
            Some(p) => self.save_to(&p),
            None => self.save_as(),
        }
    }

    pub fn save_as(&mut self) {
        let name = crate::names::file_name(&self.ed.doc.name, inkboard_core::serial::NATIVE_EXT);
        if platform::DOWNLOADS {
            return self.download_board(&name);
        }
        if let Some(p) = platform::pick_save_path(&name, "Inkboard", &[inkboard_core::serial::NATIVE_EXT]) {
            // a name typed with an older native extension (.inkboard.json, .tableau.json) is kept as typed
            let p = if inkboard_core::serial::is_native_name(&p.to_string_lossy()) { p } else { p.with_extension(inkboard_core::serial::NATIVE_EXT) };
            self.save_to(&p);
        }
    }

    /// Browser: the board leaves as a downloaded file (there is no path to write to).
    fn download_board(&mut self, name: &str) {
        self.ed.doc.prune_assets();
        let json = inkboard_core::serial::to_json(&self.ed.doc, false);
        match platform::download(name, "application/json", json.as_bytes()) {
            Ok(()) => {
                self.saved_rev = self.ed.revision();
                self.toast(&tr!("Downloaded: {}", name));
            }
            Err(e) => self.toast(&tr!("Cannot save: {}", e)),
        }
    }

    pub fn save_to(&mut self, p: &Path) {
        self.ed.doc.prune_assets();
        match inkboard_core::serial::save(&self.ed.doc, p) {
            Ok(()) => {
                self.path = Some(p.to_path_buf());
                self.disk_mtime = crate::watch::mtime(p);
                self.saved_rev = self.ed.revision();
                self.toast(&t("Saved"));
            }
            Err(e) => self.toast(&tr!("Cannot save: {}", e)),
        }
    }

    /// Exports the whole board to draw.io (a single file); the other formats go through [`Self::open_export`].
    pub fn export(&mut self, ext: &str) {
        let req = ExportReq { ext: static_ext(ext), pages: vec![self.page_index()], selection_only: false, scale: 2 };
        self.run_export(&req);
    }

    /// Opens the export dialog of `ext` (png, svg, pdf, excalidraw, canvas): only the current page is ticked, and "Selection only"
    /// is on when something is selected (the image formats).
    pub fn open_export(&mut self, ext: &'static str) {
        let cur = self.page_index();
        let pages = (0..self.ed.doc.pages.len()).map(|i| i == cur).collect();
        let selection_only = !self.sel.is_empty() && matches!(ext, "png" | "svg" | "pdf");
        self.dialog = Some(Dialog::Export { ext, pages, selection_only, scale: 2 });
    }

    /// Text of one page in the interchange format `ext` (`None`: nothing to export) and the number of elements the format cannot hold.
    fn page_text(&self, ext: &str, page: &Page, ids: Option<&[Id]>) -> (Option<String>, usize) {
        match ext {
            "drawio" => (Some(inkboard_formats::drawio::export(&self.ed.doc, &self.measurer)), 0),
            "excalidraw" => (Some(inkboard_formats::excalidraw::export(&self.ed.doc, page, &self.measurer)), 0),
            "canvas" => {
                let (json, dropped) = inkboard_formats::jsoncanvas::export(page);
                (Some(json), dropped)
            }
            "mmd" => {
                let out = inkboard_formats::mermaid_export::export(page);
                ((out.nodes > 0).then_some(out.text), out.skipped.total())
            }
            "svg" | "png" | "pdf" => (inkboard_core::svg::export(&self.ed.doc, page, ids, &self.measurer, &inkboard_core::svg::SvgOptions::default()), 0),
            _ => (None, 0),
        }
    }

    /// What a Mermaid export leaves out of `page`, in words (`None`: nothing).
    pub fn mermaid_note(page: &Page) -> Option<String> {
        let skipped = inkboard_formats::mermaid_export::export(page).skipped;
        let parts: Vec<String> = [
            (skipped.freehand, "{} freehand stroke(s)"),
            (skipped.images, "{} image(s)"),
            (skipped.tables, "{} table(s)"),
            (skipped.unlinked_arrows, "{} arrow(s) not linked to two shapes"),
            (skipped.hidden, "{} object(s) on hidden layers"),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, text)| crate::i18n::t(text).replacen("{}", &n.to_string(), 1))
        .collect();
        (!parts.is_empty()).then(|| tr!("Mermaid: {} left out ({})", skipped.total(), parts.join(", ")))
    }

    /// Builds the files of an export without writing anything; an empty error means "nothing to export".
    /// One page (or draw.io, or a multi-page PDF) gives one file named like the board; several pages give one file per page.
    /// Also returns the number of elements the format could not hold.
    pub fn export_files(&self, req: &ExportReq) -> (Vec<ExportFile>, usize) {
        let ext = req.ext;
        let ids: Option<Vec<Id>> = (req.selection_only && !self.sel.is_empty()).then(|| self.sel.clone());
        let pages: Vec<usize> = if ext == "drawio" { vec![0] } else { req.pages.iter().copied().filter(|&i| i < self.ed.doc.pages.len()).collect() };
        let board = self.ed.doc.name.as_str();
        let scale = f32::from(req.scale.clamp(1, 3));
        let render = |text: String| -> Result<Vec<u8>, String> {
            match ext {
                "png" => inkboard_formats::raster::svg_to_png(&text, scale).map_err(|e| e.to_string()),
                "pdf" => inkboard_formats::raster::svg_to_pdf(&text).map_err(|e| e.to_string()),
                _ => Ok(text.into_bytes()),
            }
        };
        let mut dropped = 0;
        let mut texts = Vec::new();
        for &i in &pages {
            let (text, d) = self.page_text(ext, &self.ed.doc.pages[i], ids.as_deref());
            dropped += d;
            texts.push((i, text));
        }
        let mut out = Vec::new();
        if pages.len() <= 1 {
            let name = crate::names::file_name(board, ext);
            let data = match texts.pop().and_then(|(_, t)| t) {
                Some(text) => render(text),
                None => Err(String::new()),
            };
            out.push(ExportFile { name, data });
        } else if ext == "pdf" {
            let mut svgs = Vec::new();
            for (i, text) in texts {
                match text {
                    Some(text) => svgs.push(text),
                    None => out.push(ExportFile { name: self.page_label(i), data: Err(String::new()) }),
                }
            }
            let data = if svgs.is_empty() { Err(String::new()) } else { inkboard_formats::raster::svgs_to_pdf(&svgs).map_err(|e| e.to_string()) };
            out.insert(0, ExportFile { name: crate::names::file_name(board, ext), data });
        } else {
            let names: Vec<&str> = self.ed.doc.pages.iter().map(|p| p.name.as_str()).collect();
            let mut texts: std::collections::HashMap<usize, Option<String>> = texts.into_iter().collect();
            for (name, i) in crate::names::page_file_names(board, ext, &names, &pages) {
                let data = match texts.get_mut(&i).and_then(Option::take) {
                    Some(text) => render(text),
                    None => Err(String::new()),
                };
                out.push(ExportFile { name, data });
            }
        }
        (out, dropped)
    }

    /// Position of the current page in the board.
    pub fn page_index(&self) -> usize {
        self.ed.doc.pages.iter().position(|p| p.id == self.ed.current).unwrap_or(0)
    }

    /// "3 (Name)": a page as shown in error messages.
    fn page_label(&self, i: usize) -> String {
        let n = &self.ed.doc.pages[i].name;
        if n.trim().is_empty() { (i + 1).to_string() } else { format!("{} ({n})", i + 1) }
    }

    /// Exports to an interchange format and tells the result in a toast. A save dialog for one file, a folder dialog for several
    /// (the web build downloads each file instead).
    pub fn run_export(&mut self, req: &ExportReq) {
        let (files, dropped) = self.export_files(req);
        let ext = req.ext;
        let mime = match ext {
            "png" => "image/png",
            "pdf" => "application/pdf",
            "svg" => "image/svg+xml",
            _ => "application/octet-stream",
        };
        let nothing = t("Nothing to export");
        if let [f] = files.as_slice() {
            let bytes = match &f.data {
                Ok(b) => b,
                Err(e) if e.is_empty() => return self.toast(&nothing),
                Err(e) => return self.toast(&tr!("Cannot export: {}", e)),
            };
            if platform::DOWNLOADS {
                match platform::download(&f.name, mime, bytes) {
                    Ok(()) => self.report_export(req, dropped, &tr!("Downloaded: {}", f.name)),
                    Err(e) => self.toast(&tr!("Cannot export: {}", e)),
                }
            } else if let Some(p) = platform::pick_save_path(&f.name, ext, &[ext]) {
                match std::fs::write(&p, bytes) {
                    Ok(()) => self.report_export(req, dropped, &tr!("Exported: {}", p.display())),
                    Err(e) => self.toast(&tr!("Cannot export: {}", e)),
                }
            }
            return;
        }
        let folder = if platform::DOWNLOADS {
            None
        } else {
            let Some(dir) = platform::pick_folder() else { return };
            Some(dir)
        };
        let (mut done, mut problems) = (0, Vec::new());
        for f in files {
            let res = match f.data {
                Err(e) if e.is_empty() => Err(nothing.clone()),
                Err(e) => Err(e),
                Ok(bytes) => match &folder {
                    Some(dir) => std::fs::write(dir.join(&f.name), bytes).map_err(|e| e.to_string()),
                    None => platform::download(&f.name, mime, &bytes),
                },
            };
            match res {
                Ok(()) => done += 1,
                Err(e) => problems.push(tr!("{}: {}", f.name, e)),
            }
        }
        let mut msg = match (&folder, done) {
            (_, 0) => t("Nothing exported"),
            (Some(dir), n) => tr!("Exported {} files to {}", n, dir.display()),
            (None, n) => tr!("Downloaded {} files", n),
        };
        if !problems.is_empty() {
            msg = format!("{msg} · {}", problems.join(" · "));
        }
        if problems.is_empty() {
            self.report_export(req, dropped, &msg);
        } else {
            self.toast(&msg);
        }
    }

    /// The final message of a successful export, with what the format could not hold: said after the result, so that nothing covers it.
    pub fn report_export(&mut self, req: &ExportReq, dropped: usize, done: &str) {
        let note = if dropped == 0 {
            None
        } else if req.ext == "mmd" {
            req.pages.first().and_then(|&i| self.ed.doc.pages.get(i)).and_then(Self::mermaid_note)
        } else {
            Some(tr!("JSON Canvas: {} elements that cannot be represented were skipped", dropped))
        };
        let web = self.web_address_note(req);
        let said: Vec<String> = note.into_iter().chain(web).collect();
        self.toast(&if said.is_empty() { done.to_owned() } else { format!("{done}. {}", said.join(". ")) });
    }

    /// What an export of `req` leaves out about web addresses: the formats that are a diagram, not a picture, have no place for them.
    fn web_address_note(&self, req: &ExportReq) -> Option<String> {
        if !matches!(req.ext, "drawio" | "excalidraw" | "canvas" | "mmd") {
            return None;
        }
        let kept: usize = req.pages.iter().filter_map(|&i| self.ed.doc.pages.get(i)).flat_map(|p| p.objects.iter()).filter(|o| o.url.is_some()).count();
        (kept > 0).then(|| tr!("{} web address(es) are not kept by this format", kept))
    }

    pub fn import_mermaid(&mut self, text: &str, new_board: bool) -> Result<(), String> {
        let objs = inkboard_formats::mermaid::to_objects(text, &self.measurer).map_err(|e| e.to_string())?;
        if new_board {
            let mut doc = Document::new("Mermaid");
            doc.pages[0].objects = objs;
            self.ed.reset(doc);
            self.restore.reset_tracking();
            self.links.clear();
            self.cancel_pdf();
            self.path = None;
            self.sel.clear();
            self.fit_pending = true;
            self.saved_rev = self.ed.revision().wrapping_sub(1);
        } else {
            let b = Rect::from_points(objs.iter().flat_map(|o| {
                let r = Page::new("t").bounds(o);
                [Pt::new(r.x, r.y), Pt::new(r.right(), r.bottom())]
            }));
            let view = self.ed.page().view;
            let _ = view;
            let center = self.view_center();
            let (dx, dy) = b.map_or((0.0, 0.0), |r| (center.x - r.center().x, center.y - r.center().y));
            let moved: Vec<Object> = objs
                .into_iter()
                .map(|mut o| {
                    o.translate(Pt::new(dx, dy));
                    o
                })
                .collect();
            let ids = self.ed.insert_all(moved);
            self.sel = ids;
            self.fit_selection_next = true;
        }
        Ok(())
    }

    /// Center of the view in world coordinates (approximated with the last known canvas size).
    pub fn view_center(&self) -> Pt {
        let v = self.ed.page().view;
        let (cx, cy) = (f64::from(self.canvas_size.0) / 2.0, f64::from(self.canvas_size.1) / 2.0);
        Pt::new((cx - v.x) / v.zoom, (cy - v.y) / v.zoom)
    }

    /* --------------------------------------------------- Editing */

    pub fn copy_selection(&mut self) {
        let taken = self.with_frame_contents(&self.sel, true);
        self.copy_ids(&taken);
    }

    /// Cut: what a copy takes, except the locked content of a frame, which stays on the board; what goes to the clipboard leaves the
    /// board in one undo step. A locked object that is itself selected is copied and stays, as before.
    pub fn cut_selection(&mut self) {
        let taken = self.with_frame_contents(&self.sel, false);
        self.copy_ids(&taken);
        let page = self.ed.page();
        let gone: Vec<Id> = taken.into_iter().filter(|i| page.get(i).is_some_and(|o| !page.is_locked(o))).collect();
        if !gone.is_empty() {
            self.ed.remove(&gone);
        }
        self.sel.clear();
    }

    fn copy_ids(&mut self, taken: &[Id]) {
        let page = self.ed.page();
        let taken: HashSet<&Id> = taken.iter().collect();
        self.clipboard = page.objects.iter().filter(|o| taken.contains(&o.id)).cloned().collect();
        self.clipboard_assets = self
            .clipboard
            .iter()
            .filter_map(|o| if let Kind::Image(i) = &o.kind { self.ed.doc.assets.get(&i.asset).map(|a| (i.asset.clone(), a.clone())) } else { None })
            .collect();
        self.paste_count = 0;
    }

    pub fn paste(&mut self) {
        if self.clipboard.is_empty() {
            return;
        }
        self.paste_count += 1;
        let d = 24.0 * f64::from(self.paste_count);
        let mut page = Page::new("clip");
        page.objects.clone_from(&self.clipboard);
        let ids: Vec<Id> = page.objects.iter().map(|o| o.id.clone()).collect();
        let copies = Editor::clone_objects(&page, &ids, Pt::new(d, d));
        for (id, a) in &self.clipboard_assets {
            self.ed.doc.assets.entry(id.clone()).or_insert_with(|| a.clone());
        }
        self.sel = self.ed.insert_all(copies);
    }

    pub fn delete_selection(&mut self) {
        let ids: Vec<Id> = self.sel.iter().filter(|i| self.ed.page().get(i).is_some_and(|o| !self.ed.page().is_locked(o))).cloned().collect();
        if !ids.is_empty() {
            self.ed.remove(&ids);
        }
        self.sel.clear();
    }

    pub fn select_all(&mut self) {
        self.sel = self.ed.page().objects.iter().filter(|o| self.ed.page().is_visible(o)).map(|o| o.id.clone()).collect();
    }

    pub fn reorder(&mut self, m: Order) {
        let sel = self.sel.clone();
        self.ed.reorder(&sel, m);
    }

    pub fn set_tool(&mut self, t: Tool) {
        // a read-only guest can only look around and point
        if self.view_only() && !matches!(t, Tool::Hand | Tool::Laser) {
            return;
        }
        if self.editing.is_some() {
            self.commit_editing();
        }
        self.tool = t;
        if !matches!(t, Tool::Select | Tool::Hand) {
            self.sel.clear();
        }
        match t {
            Tool::Highlighter => {
                self.style.width = 18.0;
                self.style.opacity = 0.4;
                self.style.stroke = Color::rgb(0xf2, 0xc6, 0x00);
            }
            Tool::Pen if self.style.opacity < 1.0 && self.style.width >= 18.0 => {
                self.style.width = 3.0;
                self.style.opacity = 1.0;
                self.style.stroke = Color::Ink;
            }
            _ => {}
        }
    }

    pub fn fit_view(&mut self, only_selection: bool) {
        let page = self.ed.page();
        let b = if only_selection && !self.sel.is_empty() { page.bounds_of(&self.sel) } else { page.content_bounds() };
        let (w, h) = (f64::from(self.canvas_size.0.max(100.0)), f64::from(self.canvas_size.1.max(100.0)));
        // a margin all around, and more where cards float over the canvas (none in a presentation or a capture)
        let (top, bottom) = if self.presenting || self.screenshot.is_some() { (0.0, 0.0) } else { self.covered };
        let (top, bottom) = ((f64::from(top) + 8.0).max(70.0), (f64::from(bottom) + 8.0).max(70.0));
        let view = match b {
            Some(b) => {
                let z = ((w - 140.0) / b.w.max(1.0)).min((h - top - bottom).max(50.0) / b.h.max(1.0)).clamp(0.05, 2.0);
                View { x: w / 2.0 - b.center().x * z, y: (top + h - bottom) / 2.0 - b.center().y * z, zoom: z }
            }
            None => View { x: w / 2.0, y: h / 2.0, zoom: 1.0 },
        };
        self.set_view(view);
    }

    pub fn set_view(&mut self, v: View) {
        let id = self.ed.current.clone();
        if let Some(p) = self.ed.doc.pages.iter_mut().find(|p| p.id == id) {
            p.view = v;
        }
    }

    pub(crate) fn recording_shortcut(&self) -> bool {
        matches!(self.dialog, Some(Dialog::Shortcuts { recording: Some(_), .. }))
    }

    /// Goes to the next (`+1`) or previous (`-1`) page; no effect at the ends.
    pub fn step_page(&mut self, d: isize) {
        let i = self.ed.doc.pages.iter().position(|p| p.id == self.ed.current).unwrap_or(0).checked_add_signed(d);
        if let Some(next) = i.and_then(|i| self.ed.doc.pages.get(i)).map(|p| p.id.clone()) {
            self.commit_editing();
            self.links.went_to(&next);
            self.ed.current = next;
            self.sel.clear();
            self.fit_pending = true;
        }
    }

    fn apply_present_request(&mut self, ctx: &egui::Context) {
        let Some(on) = self.present_req.take() else { return };
        if on == self.presenting {
            return;
        }
        self.presenting = on;
        self.commit_editing();
        self.sel.clear();
        self.drag = None;
        self.fit_pending = true;
        if on {
            self.prev_tool = self.tool;
            self.tool = Tool::Hand;
        } else {
            self.tool = self.prev_tool;
        }
        platform::set_fullscreen(ctx, on);
    }

    /// Presentation-mode keys: arrows / space / page keys to navigate, Escape or F5 to quit.
    fn present_keys(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.key_pressed(Key::F)) {
            self.tool = if self.tool == Tool::Laser { Tool::Hand } else { Tool::Laser };
        }
        let (next, prev, quit) = ctx.input(|i| {
            (
                i.key_pressed(Key::ArrowRight) || i.key_pressed(Key::PageDown) || i.key_pressed(Key::Space) || i.key_pressed(Key::Enter),
                i.key_pressed(Key::ArrowLeft) || i.key_pressed(Key::PageUp) || i.key_pressed(Key::Backspace),
                i.key_pressed(Key::Escape) || i.key_pressed(Key::F5),
            )
        });
        if quit {
            self.present_req = Some(false);
        } else if next {
            self.step_page(1);
        } else if prev {
            self.step_page(-1);
        }
    }

    /// Ctrl+V with only an image on the clipboard sends no paste event at all: the window layer drops the key press when the clipboard has no
    /// text. The release of V is still delivered, so it counts as a paste unless a paste event has just happened (text on the clipboard).
    fn image_paste_released(&self, key: Key, m: Modifiers) -> bool {
        let recent = |t: Option<Instant>, ms: u64| t.is_some_and(|t| t.elapsed() < Duration::from_millis(ms));
        let chord = (key == Key::V && (m.command || recent(self.command_down_at, 250))) || (key == Key::Insert && m.shift);
        chord && !recent(self.last_paste_at, 1000)
    }

    /// Image files dropped on the window from the file manager: inserted at the center of the view (other files are refused with a message).
    fn dropped_files(&mut self, ctx: &egui::Context) {
        let files: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        // a browser gives no path, only the name and the content of the file
        let blobs: Vec<(Option<String>, Vec<u8>)> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter(|f| f.path.is_none() && crate::tools::is_image_file(Path::new(&f.name)))
                .filter_map(|f| Some((Path::new(&f.name).extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase), f.bytes.as_ref()?.to_vec())))
                .collect()
        });
        let other_blobs = ctx.input(|i| i.raw.dropped_files.iter().any(|f| f.path.is_none() && !crate::tools::is_image_file(Path::new(&f.name))));
        if (files.is_empty() && blobs.is_empty() && !other_blobs) || self.presenting || self.dialog.is_some() {
            return;
        }
        if self.view_only() {
            return self.toast(&t("You have read-only access: this change was refused."));
        }
        self.commit_editing();
        let (images, others): (Vec<PathBuf>, Vec<PathBuf>) = files.into_iter().partition(|f| crate::tools::is_image_file(f));
        if !others.is_empty() {
            self.toast(&t("Only images can be dropped here"));
        }
        let at = self.view_center();
        self.insert_image_files(&images, at);
        if other_blobs {
            self.toast(&t("Only images can be dropped here"));
        }
        self.insert_image_bytes(blobs, at);
    }

    /// Takes what the browser delivered since the last frame (a picked board or images, a pasted image); empty on the desktop.
    fn poll_platform(&mut self) {
        for incoming in platform::poll() {
            if self.view_only() && !matches!(incoming, Incoming::Board { .. } | Incoming::JoinLink(_)) {
                self.toast(&t("You have read-only access: this change was refused."));
                continue;
            }
            match incoming {
                Incoming::Board { name, bytes } => self.open_bytes(&name, &bytes),
                Incoming::Images(items) => {
                    let at = self.view_center();
                    self.insert_image_bytes(items, at);
                }
                Incoming::JoinLink(link) => self.join_link_received(link),
                Incoming::PastedImage((w, h, rgba)) => {
                    // the key release that follows must not paste the board's own clipboard as well
                    self.last_paste_at = Some(Instant::now());
                    let at = self.view_center();
                    self.insert_rgba(w, h, &rgba, at);
                }
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.modifiers.command) {
            self.command_down_at = Some(Instant::now());
        }
        if self.presenting {
            return self.present_keys(ctx);
        }
        if ctx.wants_keyboard_input() || self.editing.is_some() || self.recording_shortcut() || self.help.is_some() {
            return;
        }
        let events = ctx.input(|i| i.events.clone());
        for ev in events {
            match ev {
                egui::Event::Copy => self.copy_to_system(ctx),
                egui::Event::Cut => self.cut_to_system(ctx),
                egui::Event::Paste(text) => {
                    self.last_paste_at = Some(Instant::now());
                    self.paste_event(&text);
                }
                egui::Event::Key { key, pressed: false, modifiers, .. } if self.image_paste_released(key, modifiers) => self.paste_event(""),
                egui::Event::Key { key, pressed: true, modifiers, repeat: false, .. } => self.on_key(key, modifiers),
                _ => {}
            }
        }
        self.space_down = ctx.input(|i| i.key_down(Key::Space));
    }

    fn on_key(&mut self, key: Key, m: Modifiers) {
        if let Some(a) = self.keymap.action_for(key, m) {
            self.run_action(a);
        } else {
            match key {
                Key::Escape => {
                    self.sel.clear();
                    self.drag = None;
                    self.draft = None;
                    self.tool = Tool::Select;
                }
                Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown if !self.sel.is_empty() => {
                    let step = if m.shift { 10.0 } else { 1.0 };
                    let d = match key {
                        Key::ArrowLeft => Pt::new(-step, 0.0),
                        Key::ArrowRight => Pt::new(step, 0.0),
                        Key::ArrowUp => Pt::new(0.0, -step),
                        _ => Pt::new(0.0, step),
                    };
                    let mut sel: Vec<Id> = self.sel.iter().filter(|i| self.ed.page().get(i).is_some_and(|o| !self.ed.page().is_locked(o))).cloned().collect();
                    // a frame takes its content along, unless Ctrl is held
                    if !m.command {
                        sel = self.with_frame_contents(&sel, false);
                    }
                    self.ed.translate(&sel, d);
                }
                _ => {}
            }
        }
        self.sel.retain(|id| self.ed.page().get(id).is_some());
    }

    /// Runs a command (keyboard shortcut, menu or button).
    pub fn run_action(&mut self, a: Action) {
        // what is being typed is validated before any other command (saving, exporting, undoing, deleting…), except text formatting
        if self.editing.is_some() && !matches!(a, Action::Bold | Action::Italic | Action::Underline | Action::Strike) {
            self.commit_editing();
        }
        let sel = self.sel.clone();
        match a {
            Action::New => self.request_new_document(),
            Action::Open => self.open_dialog(),
            Action::Save => self.save(),
            Action::SaveAs => self.save_as(),
            Action::Undo => self.undo(),
            Action::Redo => self.redo(),
            Action::SelectAll => self.select_all(),
            Action::Find => self.open_search(),
            // taken before the shortcuts are read (it must work while typing): this is for the command run another way
            Action::Help => self.help_wanted = true,
            Action::Duplicate => {
                let all = self.with_frame_contents(&sel, true);
                self.sel = self.ed.duplicate(&all, Pt::new(24.0, 24.0));
            }
            Action::Delete => self.delete_selection(),
            Action::Group => self.ed.group(&sel),
            Action::Ungroup => self.ed.ungroup(&sel),
            Action::Front => self.reorder(Order::Front),
            Action::Forward => self.reorder(Order::Forward),
            Action::Backward => self.reorder(Order::Backward),
            Action::Back => self.reorder(Order::Back),
            Action::Zoom100 => {
                let v = self.ed.page().view;
                self.set_view(View { zoom: 1.0, ..v });
            }
            Action::ZoomFit => self.fit_view(false),
            Action::Present => self.present_req = Some(!self.presenting),
            Action::ZoomIn => self.zoom_by(1.25),
            Action::ZoomOut => self.zoom_by(0.8),
            Action::EditText => {
                if let [id] = sel.as_slice() {
                    self.start_editing(id, None);
                }
            }
            Action::Bold => self.apply_format(Format::Bold),
            Action::Italic => self.apply_format(Format::Italic),
            Action::Underline => self.apply_format(Format::Underline),
            Action::Strike => self.apply_format(Format::Strike),
            Action::ToolLock => self.tool_lock = !self.tool_lock,
            tool_action => {
                if let Some(t) = tool_action.tool() {
                    self.set_tool(t);
                }
            }
        }
        self.sel.retain(|id| self.ed.page().get(id).is_some());
    }

    /// Zoom centered on the middle of the canvas.
    pub fn zoom_by(&mut self, k: f64) {
        let v = self.ed.page().view;
        let (cx, cy) = (f64::from(self.canvas_size.0) / 2.0, f64::from(self.canvas_size.1) / 2.0);
        let nz = (v.zoom * k).clamp(0.05, 8.0);
        self.set_view(View { x: cx - (cx - v.x) * nz / v.zoom, y: cy - (cy - v.y) * nz / v.zoom, zoom: nz });
    }

    /// Saves the custom shortcuts (no effect in tests: no file).
    pub fn save_keymap(&mut self) {
        let Some(p) = self.keymap_path.clone() else { return };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(&p, self.keymap.to_json()) {
            self.toast(&tr!("Shortcuts not saved: {}", e));
        }
    }

    fn autosave(&mut self) {
        // the mirror of somebody else's board is never the user's autosave
        if !platform::PERSISTS || self.guest_active() {
            return;
        }
        if self.dirty() && self.last_autosave.elapsed() > Duration::from_secs(10) {
            let p = autosave_path();
            let dir_made = match p.parent() {
                Some(dir) => std::fs::create_dir_all(dir).map_err(|e| e.to_string()),
                None => Ok(()),
            };
            // text being typed is part of the safety copy even though it is not validated yet
            let saved = dir_made.and_then(|()| {
                match self.pending_document() {
                    Some(doc) => inkboard_core::serial::save(&doc, &p),
                    None => inkboard_core::serial::save(&self.ed.doc, &p),
                }
                .map_err(|e| e.to_string())
            });
            match saved {
                Ok(()) => self.autosave_failed = false,
                // said once: the same error is not repeated every 10 seconds while it lasts
                Err(e) if !self.autosave_failed => {
                    self.autosave_failed = true;
                    self.toast(&tr!("Automatic backup failed: {}", e));
                }
                Err(_) => {}
            }
            self.last_autosave = Instant::now();
        }
    }

    fn bench_step(&mut self, ctx: &egui::Context, started: Instant) {
        if self.bench.is_some() {
            let v = self.ed.page().view;
            let t0 = Instant::now();
            for k in 0..20 {
                let w =
                    Pt::new((f64::from(self.canvas_size.0) * (0.2 + 0.03 * f64::from(k)) - v.x) / v.zoom, (f64::from(self.canvas_size.1) * 0.5 - v.y) / v.zoom);
                let _ = self.pick_at(w, 6.0 / v.zoom);
            }
            let per = t0.elapsed().as_secs_f64() * 1000.0 / 20.0;
            if let Some(b) = self.bench.as_mut() {
                b.pick_ms.push(per);
            }
        }
        let Some(b) = self.bench.as_mut() else { return };
        b.frame_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        let n = b.frame_ms.len();
        let close_up = b.close_up;
        let _ = &b;
        let report = (n >= 126).then(|| {
            let mut t: Vec<f64> = b.frame_ms[6..].to_vec();
            t.sort_by(f64::total_cmp);
            (t.iter().sum::<f64>() / num::f64_of(t.len()), t[t.len() / 2], t[(t.len() * 95) / 100], t[t.len() - 1])
        });
        if n == 3 {
            self.fit_pending = true;
        }
        if n == 5 && close_up {
            // close-up view: 100 % zoom centered on the middle of the content
            if let Some(b) = self.ed.page().content_bounds() {
                let (w, h) = (f64::from(self.canvas_size.0), f64::from(self.canvas_size.1));
                self.set_view(View { x: w / 2.0 - b.center().x, y: h / 2.0 - b.center().y, zoom: 1.0 });
            }
        }
        if n > 6 {
            let v = self.ed.page().view;
            let k = if close_up {
                1.0
            } else if (n / 40) % 2 == 0 {
                1.01
            } else {
                0.99
            };
            self.set_view(View { x: v.x + 9.0, y: v.y + 5.0, zoom: (v.zoom * k).clamp(0.05, 4.0) });
        }
        ctx.request_repaint();
        if let Some((avg, med, p95, worst)) = report {
            println!("objects: {}", self.ed.page().objects.len());
            println!("frame (CPU): mean {avg:.2} ms · median {med:.2} ms · p95 {p95:.2} ms · worst {worst:.2} ms");
            println!("cache rebuild (once per modification): {:.1} ms", self.caches.build_ms);
            let picks = self.bench.as_ref().map_or_default(|b| b.pick_ms.clone());
            if !picks.is_empty() {
                println!("hover (lookup under the pointer): mean {:.3} ms", picks.iter().sum::<f64>() / num::f64_of(picks.len()));
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    #[allow(clippy::too_many_lines, reason = "one linear sequence of capture steps")]
    fn screenshot_step(&mut self, ctx: &egui::Context) {
        let Some(path) = self.screenshot.clone() else { return };
        self.frames += 1;
        if !self.ui_demo.is_empty() && self.frames == 3 {
            let demo = self.ui_demo.clone();
            if demo.contains("dark") {
                let mut bg = self.ed.doc.background;
                bg.preset = BgPreset::Slate;
                self.ed.set_background(bg);
            }
            if let Some(spec) = demo.split('|').find_map(|t| t.strip_prefix("iconboard="))
                && let Some(pack) = platform::icon_pack()
                && let Ok(lib) = inkboard_icons::Library::open(pack)
            {
                // e.g. `--ui-demo "iconboard=3000"`: a board of that many icons, fitted in the window
                let n: usize = spec.parse().unwrap_or(500);
                self.ed = Editor::new(crate::bench_icons::document(&lib, n, n.min(1500)));
                self.fit_pending = true;
            }
            if demo.contains("agent") {
                self.agent_demo();
            }
            if demo.contains("code") {
                self.insert_code_block();
            }
            if demo.contains("icons") {
                // e.g. `--ui-demo "icons|group=Diagram shapes"` or `"icons|q=router"`
                self.palette.open = true;
                for tok in demo.split('|') {
                    if let Some(g) = tok.strip_prefix("group=") {
                        self.palette.group = Some(g.to_owned());
                    } else if let Some(q) = tok.strip_prefix("q=") {
                        q.clone_into(&mut self.palette.query);
                    }
                }
            }
            if demo.contains("panel") {
                self.set_tool(Tool::Shape(BoxGeom::Rect));
                if let Some(id) = self.ed.page().objects.iter().find(|o| matches!(o.kind, Kind::Box(_))).map(|o| o.id.clone()) {
                    self.sel = vec![id];
                }
            }
        }
        if self.ui_demo.contains("menu")
            && self.frames == 6
            && let Some(id) = self.menu_popup
        {
            egui::Popup::open_id(ctx, id);
        }
        if self.formula_demo && self.frames == 3 {
            let demo = [
                r"\int_0^\infty e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2}",
                r"\sum_{n=1}^{\infty} \frac{1}{n^2} = \frac{\pi^2}{6}",
                r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}^{-1} = \frac{1}{ad-bc}\begin{pmatrix} d & -b \\ -c & a \end{pmatrix}",
            ];
            for (i, f) in demo.iter().enumerate() {
                let before = self.ed.page().objects.len();
                let _ = self.insert_formula(f, None);
                if self.ed.page().objects.len() > before {
                    let id = self.ed.page().objects[before].id.clone();
                    self.ed.translate(&[id], Pt::new(0.0, (num::f64_of(i) - 1.0) * 110.0));
                }
            }
            self.sel.clear();
            self.fit_pending = true;
        }
        if self.edit_demo && self.frames == 3 {
            // screenshot demo: opens editing of the first text and formats a few words
            let first = self.ed.page().objects.iter().find(|o| matches!(&o.kind, Kind::Box(b) if !b.label.text.is_empty())).map(|o| o.id.clone());
            if let Some(id) = first {
                self.sel = vec![id.clone()];
                self.start_editing(&id, None);
                if let Some(e) = self.editing.as_mut() {
                    e.sel = (0, 2);
                }
                self.apply_format(inkboard_core::Format::Bold);
                if let Some(e) = self.editing.as_mut() {
                    e.sel = (2, 5);
                }
                self.apply_format(inkboard_core::Format::Highlight(Some(Color::rgb(0xff, 0xec, 0x99))));
                self.apply_format(inkboard_core::Format::Color(Some(Color::rgb(0xe0, 0x31, 0x31))));
            }
        }
        ctx.request_repaint();
        if self.frames
            == if self.ui_demo.contains("icons") {
                40
            } else if self.ui_demo.contains("menu") || self.ui_demo.contains("code") {
                18
            } else {
                8
            }
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        let shot = ctx.input(|i| i.events.iter().find_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None }));
        if let Some(img) = shot {
            let raw: Vec<u8> = img.pixels.iter().flat_map(eframe::egui::Color32::to_array).collect();
            if let (Ok(w), Ok(h)) = (u32::try_from(img.width()), u32::try_from(img.height()))
                && let Some(buf) = image::RgbaImage::from_raw(w, h, raw)
            {
                let _ = buf.save(&path);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl App {
    /// Closing the application ends the shared session cleanly: guests are told, the network threads and sockets are released.
    fn shutdown(&mut self) {
        crate::share_ui::stop(self);
        self.leave_guest();
        // the sockets close on threads of their own (no freeze); the last `Bye` gets a short chance to leave before the process ends
        crate::session_net::wait_background_closes(std::time::Duration::from_millis(1500));
    }
}

impl eframe::App for App {
    // eframe passes the OpenGL context to `on_exit` only when its `glow` feature is on (not in a `web-wgpu` build)
    #[cfg(not(all(target_arch = "wasm32", feature = "web-wgpu", not(feature = "web-glow"))))]
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.shutdown();
    }

    #[cfg(all(target_arch = "wasm32", feature = "web-wgpu", not(feature = "web-glow")))]
    fn on_exit(&mut self) {
        self.shutdown();
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let started = Instant::now();
        self.sync_fonts(ctx);
        if let Some(p) = self.pending_open.take() {
            self.open_path(&p);
        }
        let dark = self.ed.doc.background.preset.is_dark();
        if dark != self.ui_dark {
            crate::theme::apply(ctx, dark);
            self.ui_dark = dark;
        }
        self.poll_platform();
        self.apply_present_request(ctx);
        crate::help::begin_frame(self, ctx);
        self.guest_frame(ctx);
        #[cfg(all(target_arch = "wasm32", feature = "web-test"))]
        crate::web_test::frame(self);
        if self.guest.is_none() {
            self.watch_file();
            self.poll_live();
            crate::share_ui::tick(self, ctx);
        }
        crate::presence::follow_frame(self, ctx);
        self.shortcuts(ctx);
        self.dropped_files(ctx);
        self.minimap.shown = None;
        if self.presenting {
            ui::present_overlay(self, ctx);
        } else {
            crate::chrome::show(self, ctx);
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| crate::tools::canvas(self, ui));
        ui::empty_hint(self, ctx);
        ui::dialogs(self, ctx);
        crate::search_ui::show(self, ctx);
        crate::restore_ui::show(self, ctx);
        #[cfg(not(target_arch = "wasm32"))]
        self.poll_pdf(ctx);
        crate::join_ui::show(self, ctx);
        if !self.presenting {
            crate::share_ui::show(self, ctx);
            crate::presence::follow_ui(self, ctx);
        }
        if let Some(r) = self.pen_test.as_mut() {
            r.feed(inkboard_pen::last_sample(), self.pen_force);
            crate::pen_test::panel(r, ctx, self.pen_force);
        }
        ui::toast(self, ctx);
        crate::help::show(self, ctx);
        let title = self.title();
        if title != self.last_title {
            platform::set_title(ctx, &title);
            self.last_title = title;
        }
        self.autosave();
        self.restore_tick();
        self.screenshot_step(ctx);
        if ctx.input(|i| i.viewport().close_requested()) && self.screenshot.is_none() {
            // what is being typed is validated first, then the autosave keeps the work: we let the window close
            self.commit_editing();
            if self.dirty() && !self.guest_active() {
                let _ = inkboard_core::serial::save(&self.ed.doc, &autosave_path());
            }
        }
        ctx.request_repaint_after(Duration::from_millis(500));
        self.bench_step(ctx, started);
        self.icon_bench_step(ctx, started);
    }
}
