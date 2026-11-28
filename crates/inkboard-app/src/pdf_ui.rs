//! Importing a PDF to annotate it (desktop): the pages are drawn by a thread of their own, with a progress and a way to cancel, and
//! arrive on the board together, as one undo step: one page per PDF page, the picture locked on a locked layer under the annotations.
//! What the file holds is only read as pictures (see `inkboard_formats::pdf_import`): nothing is run, followed or fetched.

use crate::app::App;
use crate::i18n::{t, tr};
use eframe::egui;
use inkboard_core::{Frame, Id, ImageObj, Kind, Layer, Object, Style};
use inkboard_formats::pdf_import::{Pdf, PdfError, PdfLimits, Picture};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

/// Pictures kept in memory for one import, in bytes.
const TOTAL_PICTURE_BYTES: usize = 256 << 20;

/// Why an import ended before the pages were drawn (said by the interface, in its language).
enum Failure {
    Pdf(PdfError),
    Unreadable,
}

enum Msg {
    Opened(Vec<(f64, f64)>),
    Page(usize, Result<Picture, PdfError>),
    Failed(Failure),
    Done,
}

/// An import in progress.
pub struct PdfJob {
    rx: mpsc::Receiver<Msg>,
    cancel: Arc<AtomicBool>,
    name: String,
    sizes: Vec<(f64, f64)>,
    pictures: Vec<Option<Picture>>,
    drawn: usize,
    failed: usize,
    bytes: usize,
    /// Every page is drawn: they are added as soon as nothing is being typed, held or filled in.
    finished: bool,
}

impl PdfJob {
    /// Pages drawn so far, and how many there are (zero until the file is open).
    #[must_use]
    pub fn progress(&self) -> (usize, usize) {
        (self.drawn, self.sizes.len())
    }
}

impl Drop for PdfJob {
    fn drop(&mut self) {
        // the thread stops before its next page; what it still sends goes nowhere
        self.cancel.store(true, Ordering::SeqCst);
    }
}

fn work(path: &Path, tx: &mpsc::Sender<Msg>, cancel: &AtomicBool) {
    let limits = PdfLimits::default();
    let fail = |why: Failure| {
        let _ = tx.send(Msg::Failed(why));
    };
    // the size is looked at before the file is read: a huge one is never loaded
    match std::fs::metadata(path) {
        Ok(found) if found.len() > limits.max_file_bytes as u64 => return fail(Failure::Pdf(PdfError::FileTooLarge { max: limits.max_file_bytes >> 20 })),
        Ok(found) if found.is_file() => {}
        _ => return fail(Failure::Unreadable),
    }
    let Ok(bytes) = std::fs::read(path) else { return fail(Failure::Unreadable) };
    let pdf = match Pdf::open(bytes, limits) {
        Ok(pdf) => pdf,
        Err(why) => return fail(Failure::Pdf(why)),
    };
    let sizes: Vec<(f64, f64)> = (0..pdf.page_count()).map(|i| pdf.page_size(i)).collect();
    if tx.send(Msg::Opened(sizes)).is_err() {
        return;
    }
    for index in 0..pdf.page_count() {
        if cancel.load(Ordering::SeqCst) || tx.send(Msg::Page(index, pdf.render(index))).is_err() {
            return;
        }
    }
    let _ = tx.send(Msg::Done);
}

fn failure_text(why: &Failure) -> String {
    match why {
        Failure::Unreadable => t("The PDF cannot be read."),
        Failure::Pdf(error) => match error {
            PdfError::NotPdf => t("The file is not a PDF."),
            PdfError::FileTooLarge { max } => tr!("The file is larger than {} MB.", max),
            PdfError::Encrypted => t("The PDF is encrypted: remove its password first."),
            PdfError::Damaged => t("The PDF is damaged and cannot be read."),
            PdfError::NoPage => t("The PDF has no page."),
            PdfError::TooManyPages { pages, max } => tr!("The PDF has {} pages: at most {} are imported.", pages, max),
            PdfError::BadPageSize { page } => tr!("Page {} has a size that cannot be drawn.", page),
            PdfError::Crashed { page } => tr!("Page {} could not be drawn.", page),
            PdfError::PictureTooLarge { page } => tr!("The picture of page {} is too large.", page),
        },
    }
}

impl App {
    /// Starts importing `path`: the pages are added to the board when they are all drawn. Refused for a read-only board, in a shared
    /// session, and while another import runs.
    pub fn start_pdf_import(&mut self, path: &Path) {
        if self.view_only() || self.ed.is_read_only() {
            return self.toast(&t("You have read-only access: this change was refused."));
        }
        if self.guest_active() || self.guest.is_some() {
            return self.toast(&t("A PDF cannot be imported in a shared session."));
        }
        if self.pdf_job.is_some() {
            return self.toast(&t("A PDF is already being imported."));
        }
        self.commit_editing();
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let name = path.file_stem().and_then(|n| n.to_str()).unwrap_or("PDF").to_owned();
        let (file, flag) = (path.to_path_buf(), cancel.clone());
        if std::thread::Builder::new().name("inkboard-pdf".to_owned()).spawn(move || work(&file, &tx, &flag)).is_err() {
            return self.toast(&t("The PDF cannot be read."));
        }
        self.pdf_job = Some(PdfJob { rx, cancel, name, sizes: Vec::new(), pictures: Vec::new(), drawn: 0, failed: 0, bytes: 0, finished: false });
    }

    /// Ends the import, if there is one: nothing of it reaches the board. Called when the board it was for is replaced.
    pub fn pdf_cancel(&mut self) {
        self.pdf_job = None;
    }

    /// Takes what the thread has drawn, shows the progress and, once the pages are all there, adds them to the board.
    pub fn poll_pdf(&mut self, ctx: &egui::Context) {
        let Some(mut job) = self.pdf_job.take() else { return };
        let mut failure = None;
        while let Ok(message) = job.rx.try_recv() {
            match message {
                Msg::Opened(sizes) => {
                    job.pictures = vec![None; sizes.len()];
                    job.sizes = sizes;
                }
                Msg::Page(index, Ok(picture)) => {
                    job.bytes += picture.png.len();
                    job.drawn += 1;
                    if job.bytes > TOTAL_PICTURE_BYTES {
                        failure = Some(Failure::Pdf(PdfError::PictureTooLarge { page: index + 1 }));
                    } else if let Some(slot) = job.pictures.get_mut(index) {
                        *slot = Some(picture);
                    }
                }
                Msg::Page(_, Err(_)) => {
                    job.drawn += 1;
                    job.failed += 1;
                }
                Msg::Failed(why) => failure = Some(why),
                Msg::Done => job.finished = true,
            }
        }
        if let Some(why) = failure {
            return self.toast(&failure_text(&why));
        }
        // The pages wait for the end of what the user is doing: they change the current page, so a text being typed, an open box or a
        // style value being slid would lose what it holds.
        let holding = self.prop_edit.is_some() && ctx.input(|i| i.pointer.any_down());
        if job.finished && self.editing.is_none() && self.drag.is_none() && self.dialog.is_none() && self.help.is_none() && !holding {
            // a value let go but not yet recorded is recorded first, on the page it was set on
            self.live_end();
            return self.apply_pdf(&job);
        }
        let mut cancelled = false;
        let (drawn, total) = job.progress();
        egui::Window::new(t("Importing a PDF")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).show(ctx, |ui| {
            ui.label(&job.name);
            let shown = if total == 0 { 0.0 } else { inkboard_core::num::f32_of(drawn) / inkboard_core::num::f32_of(total) };
            ui.add(egui::ProgressBar::new(shown).text(if total == 0 { t("Opening the file...") } else { tr!("{} / {}", drawn, total) }));
            cancelled = ui.button(t("Cancel")).clicked();
        });
        if cancelled {
            return;
        }
        self.pdf_job = Some(job);
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }

    /// The pages of the PDF, added to the board in one step, each with its picture locked on a locked layer.
    fn apply_pdf(&mut self, job: &PdfJob) {
        // what was true when the import began may not be any more
        if self.view_only() || self.ed.is_read_only() || self.guest_active() || self.guest.is_some() {
            return self.toast(&t("You have read-only access: this change was refused."));
        }
        let first = self.ed.doc.pages.len();
        let layer = Id::from("pdf");
        let label = t("PDF page");
        self.ed.transact(|ed| {
            for (index, (w, h)) in job.sizes.iter().enumerate() {
                ed.add_page(&tr!("{} - {}", job.name, index + 1));
                ed.set_layers(vec![Layer::main(), Layer { id: layer.clone(), name: label.clone(), visible: true, locked: true }]);
                if let Some(picture) = &job.pictures[index] {
                    let asset = ed.doc.add_asset("image/png", picture.png.clone());
                    let image = ImageObj { frame: Frame::new(0.0, 0.0, *w, *h), asset, latex: None, mono: false, recolor: Vec::new() };
                    let mut object = Object::new(Kind::Image(image), Style { width: 0.0, fill: None, ..Style::default() });
                    object.locked = true;
                    object.layer = layer.clone();
                    ed.insert(object);
                }
            }
        });
        if let Some(page) = self.ed.doc.pages.get(first) {
            self.ed.current = page.id.clone();
        }
        self.sel.clear();
        self.fit_pending = true;
        let said = tr!("PDF imported: {} page(s)", job.sizes.len());
        self.toast(&if job.failed > 0 { format!("{said}. {}", tr!("{} page(s) could not be drawn", job.failed)) } else { said });
    }
}
