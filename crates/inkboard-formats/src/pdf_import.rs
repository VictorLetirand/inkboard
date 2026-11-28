//! Reading the pages of a PDF as pictures, to annotate them (desktop only). Nothing in the file is run or followed: no script, no link, no
//! font or file from outside; what comes back is a PNG of each page. A file that is not a PDF, is damaged, encrypted or too large is
//! refused with a reason, and a page that cannot be drawn is an error of that page: nothing here panics on what a file holds.

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::{LoadPdfError, Pdf as Document};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderSettings, render};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// What a file may ask of the application.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PdfLimits {
    /// Largest file read, in bytes.
    pub max_file_bytes: usize,
    /// Most pages imported.
    pub max_pages: usize,
    /// Largest side of a page, in points (1/72 inch): 200 inches.
    pub max_page_points: f64,
    /// Longest side of the picture of a page, in pixels.
    pub long_side_px: u32,
    /// Largest PNG of one page, in bytes.
    pub max_png_bytes: usize,
}

impl Default for PdfLimits {
    fn default() -> Self {
        Self { max_file_bytes: 64 << 20, max_pages: 200, max_page_points: 14_400.0, long_side_px: 1_600, max_png_bytes: 12 << 20 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PdfError {
    #[error("the file is not a PDF")]
    NotPdf,
    #[error("the file is larger than {max} MB")]
    FileTooLarge { max: usize },
    #[error("the PDF is encrypted: remove its password first")]
    Encrypted,
    #[error("the PDF is damaged and cannot be read")]
    Damaged,
    #[error("the PDF has no page")]
    NoPage,
    #[error("the PDF has {pages} pages: at most {max} are imported")]
    TooManyPages { pages: usize, max: usize },
    #[error("page {page} has a size that cannot be drawn")]
    BadPageSize { page: usize },
    #[error("page {page} could not be drawn")]
    Crashed { page: usize },
    #[error("the picture of page {page} is too large")]
    PictureTooLarge { page: usize },
}

/// An open PDF.
pub struct Pdf {
    inner: Document,
    limits: PdfLimits,
    sizes: Vec<(f64, f64)>,
}

impl std::fmt::Debug for Pdf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pdf").field("pages", &self.sizes.len()).finish_non_exhaustive()
    }
}

/// The picture of one page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub png: Vec<u8>,
    pub width_px: u32,
    pub height_px: u32,
}

/// Runs `work`, turning a panic into `None`: a page of a hostile file may reach a bug of the renderer, and must not end the application.
pub fn guarded<T>(work: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(work)).ok()
}

impl Pdf {
    /// Opens `bytes`, checking what the limits ask: size, encryption, number of pages and their sizes.
    ///
    /// # Errors
    /// Why the file is refused.
    pub fn open(bytes: Vec<u8>, limits: PdfLimits) -> Result<Self, PdfError> {
        if bytes.len() > limits.max_file_bytes {
            return Err(PdfError::FileTooLarge { max: (limits.max_file_bytes >> 20).max(1) });
        }
        // the header may follow a few bytes of anything, as the format allows
        if !bytes.windows(5).take(1024).any(|w| w == b"%PDF-") {
            return Err(PdfError::NotPdf);
        }
        let inner = match guarded(|| Document::new(bytes)) {
            Some(Ok(doc)) => doc,
            Some(Err(LoadPdfError::Decryption(_))) => return Err(PdfError::Encrypted),
            Some(Err(LoadPdfError::Invalid)) | None => return Err(PdfError::Damaged),
        };
        let count = guarded(|| inner.pages().len()).ok_or(PdfError::Damaged)?;
        if count == 0 {
            return Err(PdfError::NoPage);
        }
        if count > limits.max_pages {
            return Err(PdfError::TooManyPages { pages: count, max: limits.max_pages });
        }
        let mut sizes = Vec::with_capacity(count);
        for (i, page) in inner.pages().iter().enumerate() {
            let (w, h) = guarded(|| page.render_dimensions()).map(|(w, h)| (f64::from(w), f64::from(h))).ok_or(PdfError::BadPageSize { page: i + 1 })?;
            let fits = |side: f64| side.is_finite() && side >= 1.0 && side <= limits.max_page_points;
            if !fits(w) || !fits(h) {
                return Err(PdfError::BadPageSize { page: i + 1 });
            }
            sizes.push((w, h));
        }
        Ok(Self { inner, limits, sizes })
    }

    #[must_use]
    pub fn page_count(&self) -> usize {
        self.sizes.len()
    }

    /// Width and height of page `index` (from 0), in points.
    #[must_use]
    pub fn page_size(&self, index: usize) -> (f64, f64) {
        self.sizes.get(index).copied().unwrap_or((0.0, 0.0))
    }

    /// Draws page `index` (from 0) on a white background.
    ///
    /// # Errors
    /// When the page cannot be drawn.
    pub fn render(&self, index: usize) -> Result<Picture, PdfError> {
        let page_number = index + 1;
        let (Some(&(w, h)), Some(page)) = (self.sizes.get(index), self.inner.pages().get(index)) else {
            return Err(PdfError::Crashed { page: page_number });
        };
        // the longest side as asked; no side under one pixel
        let long = f64::from(self.limits.long_side_px);
        let scale = long / w.max(h);
        #[allow(clippy::cast_possible_truncation, reason = "a scale between 0.0001 and 1600")]
        let (x_scale, y_scale) = ((scale * w).max(1.0) / w, (scale * h).max(1.0) / h);
        #[allow(clippy::cast_possible_truncation, reason = "scales between 0.0001 and 1600, far inside what an f32 holds")]
        let settings = PixmapSettings { x_scale: x_scale as f32, y_scale: y_scale as f32, bg_color: WHITE };
        let drawn = guarded(|| {
            let cache = hayro::RenderCache::new();
            let pixmap = render(page, &cache, &InterpreterSettings::default(), &RenderSettings::default(), &settings);
            let (width_px, height_px) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
            pixmap.into_png().ok().map(|png| Picture { png, width_px, height_px })
        });
        let picture = drawn.flatten().ok_or(PdfError::Crashed { page: page_number })?;
        if picture.png.len() > self.limits.max_png_bytes {
            return Err(PdfError::PictureTooLarge { page: page_number });
        }
        Ok(picture)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use pdf_writer::{Content, Name, Pdf as Writer, Rect, Ref};

    /// A PDF of `n` pages of `w` x `h` points, each with a red rectangle.
    fn pdf(n: usize, w: f32, h: f32) -> Vec<u8> {
        let mut out = Writer::new();
        let (catalog, tree) = (Ref::new(1), Ref::new(2));
        out.catalog(catalog).pages(tree);
        let ids: Vec<Ref> = (0..n).map(|i| Ref::new(i32::try_from(10 + 2 * i).unwrap())).collect();
        out.pages(tree).kids(ids.iter().copied()).count(i32::try_from(n).unwrap());
        for id in ids {
            let content = Ref::new(id.get() + 1);
            out.page(id).parent(tree).media_box(Rect::new(0.0, 0.0, w, h)).contents(content);
            let mut c = Content::new();
            c.set_fill_rgb(1.0, 0.0, 0.0);
            c.rect(w / 4.0, h / 4.0, w / 2.0, h / 2.0);
            c.fill_nonzero();
            out.stream(content, &c.finish());
        }
        out.finish()
    }

    fn open(bytes: Vec<u8>) -> Result<Pdf, PdfError> {
        Pdf::open(bytes, PdfLimits::default())
    }

    #[test]
    fn a_pdf_gives_one_picture_per_page_at_the_size_of_the_page() {
        let doc = open(pdf(3, 612.0, 792.0)).unwrap();
        assert_eq!(doc.page_count(), 3);
        assert_eq!(doc.page_size(0), (612.0, 792.0));
        let picture = doc.render(1).unwrap();
        assert!(picture.png.starts_with(b"\x89PNG"), "a PNG");
        // the longest side is the one the limits ask for, and the proportions are the page's
        assert!(picture.height_px.abs_diff(1_600) <= 1, "{}", picture.height_px);
        assert!((f64::from(picture.width_px) - 1_600.0 * 612.0 / 792.0).abs() <= 1.0, "{}", picture.width_px);
        // the page is drawn: white around a red rectangle
        let decoded = decode(&picture.png);
        assert_eq!(decoded.pixel(0, 0), [255, 255, 255, 255]);
        let (cx, cy) = (decoded.width / 2, decoded.height / 2);
        let center = decoded.pixel(cx, cy);
        assert!(center[0] > 200 && center[1] < 60 && center[2] < 60, "the rectangle is red: {center:?}");
    }

    struct Raster {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    }

    impl Raster {
        fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
            let i = ((y * self.width + x) * 4) as usize;
            [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2], self.rgba[i + 3]]
        }
    }

    fn decode(png: &[u8]) -> Raster {
        let image = resvg::tiny_skia::Pixmap::decode_png(png).expect("a PNG that can be read");
        Raster { width: image.width(), height: image.height(), rgba: image.data().to_vec() }
    }

    #[test]
    fn what_is_not_a_pdf_is_refused_and_never_panics() {
        let mut state = 0x9e37_79b9_u32;
        let mut noise = |n: usize| -> Vec<u8> {
            (0..n)
                .map(|_| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (state >> 24) as u8
                })
                .collect()
        };
        let valid = pdf(2, 200.0, 200.0);
        let mut cases: Vec<Vec<u8>> =
            vec![Vec::new(), b"%PDF-".to_vec(), b"%PDF-1.7\n".to_vec(), b"not a pdf at all".to_vec(), noise(10_000), b"%PDF-1.7\n1 0 obj\n<<".to_vec()];
        // truncated, and with a damaged middle
        cases.push(valid[..valid.len() / 2].to_vec());
        cases.push(valid[..40].to_vec());
        let mut damaged = valid.clone();
        for b in damaged.iter_mut().skip(60).step_by(7) {
            *b = b'#';
        }
        cases.push(damaged);
        let mut with_noise = b"%PDF-1.7\n".to_vec();
        with_noise.extend(noise(5_000));
        cases.push(with_noise);
        for (i, bytes) in cases.into_iter().enumerate() {
            // whatever happens, it is an answer: an error, or pages that can each be asked for
            let outcome = guarded(|| open(bytes).map(|doc| (0..doc.page_count()).filter(|p| doc.render(*p).is_ok()).count()));
            assert!(outcome.is_some(), "case {i} panicked");
        }
        assert_eq!(open(Vec::new()).err(), Some(PdfError::NotPdf));
        assert_eq!(open(b"hello".to_vec()).err(), Some(PdfError::NotPdf));
        assert!(open(noise(10_000)).is_err());
    }

    #[test]
    fn the_size_the_pages_and_their_dimensions_are_bounded() {
        let limits = PdfLimits { max_file_bytes: 100, ..PdfLimits::default() };
        assert_eq!(Pdf::open(pdf(2, 200.0, 200.0), limits).err(), Some(PdfError::FileTooLarge { max: 1 }), "the limit is said in megabytes, at least one");
        assert_eq!(open(pdf(201, 100.0, 100.0)).err(), Some(PdfError::TooManyPages { pages: 201, max: 200 }));
        assert!(open(pdf(200, 100.0, 100.0)).is_ok());
        assert_eq!(open(pdf(1, 20_000.0, 100.0)).err(), Some(PdfError::BadPageSize { page: 1 }));
        // a page with no height is given a size by the reader, or refused: never drawn at a size that is not sane
        match open(pdf(2, 100.0, 0.0)) {
            Err(why) => assert_eq!(why, PdfError::BadPageSize { page: 1 }),
            Ok(doc) => assert!((0..doc.page_count()).all(|p| doc.page_size(p).0 >= 1.0 && doc.page_size(p).1 >= 1.0)),
        }
        if let Ok(doc) = open(pdf(1, f32::INFINITY, 100.0)) {
            let (w, h) = doc.page_size(0);
            assert!(w.is_finite() && h.is_finite() && w >= 1.0 && h >= 1.0 && w <= 14_400.0 && h <= 14_400.0, "{w} x {h}");
        }
        // an extreme proportion still gives a picture of at least one pixel on each side
        let strip = open(pdf(1, 14_000.0, 2.0)).unwrap();
        let picture = strip.render(0).unwrap();
        assert!(picture.width_px >= 1 && picture.height_px >= 1, "{}x{}", picture.width_px, picture.height_px);
        assert!(picture.width_px <= 1_600 && picture.height_px <= 1_600);
    }

    /// A PDF written by hand, with the offsets its cross-reference table needs, whose trailer names an encryption dictionary.
    fn encrypted_pdf() -> Vec<u8> {
        let o = "a".repeat(32);
        let objects = [
            "<</Type/Catalog/Pages 2 0 R>>".to_owned(),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_owned(),
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]>>".to_owned(),
            format!("<</Filter/Standard/V 1/R 2/O({o})/U({o})/P -4>>"),
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n{body}\nendobj\n", i + 1).into_bytes());
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).into_bytes());
        for offset in offsets {
            out.extend(format!("{offset:010} 00000 n \n").into_bytes());
        }
        out.extend(
            format!("trailer\n<</Root 1 0 R/Size {}/Encrypt 4 0 R/ID[(aaaaaaaaaaaaaaaa)(aaaaaaaaaaaaaaaa)]>>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1)
                .into_bytes(),
        );
        out
    }

    #[test]
    fn an_encrypted_pdf_is_refused_with_its_reason() {
        assert_eq!(open(encrypted_pdf()).err(), Some(PdfError::Encrypted));
    }

    #[test]
    fn nothing_in_the_file_is_run_or_followed() {
        // a script run when the file opens, a link to the network, a link to a file: all are only data
        let mut out = Writer::new();
        let (catalog, tree, page, content, action, annotation) = (Ref::new(1), Ref::new(2), Ref::new(3), Ref::new(4), Ref::new(5), Ref::new(6));
        out.catalog(catalog).pages(tree).pair(Name(b"OpenAction"), action);
        out.pages(tree).kids([page]).count(1);
        out.page(page).parent(tree).media_box(Rect::new(0.0, 0.0, 200.0, 200.0)).contents(content).annotations([annotation]);
        out.stream(content, &Content::new().finish());
        out.indirect(action).dict().pair(Name(b"S"), Name(b"JavaScript")).pair(Name(b"JS"), pdf_writer::Str(b"app.launchURL('http://127.0.0.1:9/x')"));
        out.annotation(annotation)
            .subtype(pdf_writer::types::AnnotationType::Link)
            .rect(Rect::new(0.0, 0.0, 200.0, 200.0))
            .action()
            .action_type(pdf_writer::types::ActionType::Uri)
            .uri(pdf_writer::Str(b"http://127.0.0.1:9/click"));
        let doc = open(out.finish()).unwrap();
        assert_eq!(doc.page_count(), 1);
        assert!(doc.render(0).is_ok());
    }

    #[test]
    fn a_panic_while_drawing_is_an_error_and_not_the_end_of_the_application() {
        assert_eq!(guarded(|| 1 + 1), Some(2));
        let outcome = guarded(|| -> u32 { panic!("a bug in a renderer") });
        assert_eq!(outcome, None);
    }

    #[test]
    fn a_page_that_does_not_exist_is_an_error() {
        let doc = open(pdf(1, 100.0, 100.0)).unwrap();
        assert_eq!(doc.render(5).err(), Some(PdfError::Crashed { page: 6 }));
    }
}
