//! Board templates for "New from template": built here, in the language of the interface, with no resource from outside. A template is
//! a plain board: nothing links it to what it came from.

use crate::i18n::t;
use inkboard_core::{Align, BoxGeom, Color, Document, Editor, Frame, Id, Label, Object, Style, VAlign};

/// What "New from template" offers, in the order of the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Template {
    Blank,
    Kanban,
    Retrospective,
    Swot,
    Flowchart,
    Architecture,
}

impl Template {
    pub const ALL: [Template; 6] = [Self::Blank, Self::Kanban, Self::Retrospective, Self::Swot, Self::Flowchart, Self::Architecture];

    /// The English name, which `t` translates.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Blank => "Blank board",
            Self::Kanban => "Kanban",
            Self::Retrospective => "Retrospective",
            Self::Swot => "SWOT analysis",
            Self::Flowchart => "Flowchart",
            Self::Architecture => "Three-tier architecture",
        }
    }

    /// The board, with its texts in the language of the interface now.
    #[must_use]
    pub fn document(self) -> Document {
        let mut b = Builder { ed: Editor::new(Document::new(&t(self.label()))) };
        match self {
            Self::Blank => {}
            Self::Kanban => b.kanban(),
            Self::Retrospective => b.retrospective(),
            Self::Swot => b.swot(),
            Self::Flowchart => b.flowchart(),
            Self::Architecture => b.architecture(),
        }
        b.ed.doc
    }
}

const WHITE: Color = Color::rgb(0xff, 0xff, 0xff);
const PALE: Color = Color::rgb(0xf1, 0xf3, 0xf5);
/// Outlines, and so the texts, which take their colour: dark enough to be read on every filling below.
const INK: Color = Color::rgb(0x49, 0x50, 0x57);
const YELLOW: Color = Color::rgb(0xff, 0xec, 0x99);
const GREEN: Color = Color::rgb(0xb2, 0xf2, 0xbb);
const BLUE: Color = Color::rgb(0xa5, 0xd8, 0xff);
const PINK: Color = Color::rgb(0xff, 0xc9, 0xc9);
const ORANGE: Color = Color::rgb(0xff, 0xd8, 0xa8);
const TEXT: f64 = 18.0;

struct Builder {
    ed: Editor,
}

impl Builder {
    fn add(&mut self, geom: BoxGeom, (x, y, w, h): (f64, f64, f64, f64), fill: Color, label: Label) -> Id {
        let style = Style { fill: Some(fill), stroke: INK, width: 2.0, ..Style::default() };
        self.ed.insert(Object::new_box(geom, Frame::new(x, y, w, h), style, label))
    }

    /// A rectangle that holds other things, with its title at the top left.
    fn area(&mut self, rect: (f64, f64, f64, f64), fill: Color, title: &str) -> Id {
        let label = Label { align: Align::Left, valign: VAlign::Top, ..Label::new(&t(title), 22.0, Align::Left) };
        self.add(BoxGeom::Rect, rect, fill, label)
    }

    fn note(&mut self, x: f64, y: f64, fill: Color, text: &str) -> Id {
        self.add(BoxGeom::Sticky, (x, y, 240.0, 100.0), fill, Label::new(&t(text), TEXT, Align::Center))
    }

    fn shape(&mut self, geom: BoxGeom, rect: (f64, f64, f64, f64), fill: Color, text: &str) -> Id {
        self.add(geom, rect, fill, Label::new(&t(text), TEXT, Align::Center))
    }

    fn arrow(&mut self, from: &Id, to: &Id, label: Option<&str>) {
        let id = self.ed.connect(from, to);
        if let Some(text) = label {
            let text = t(text);
            self.ed.update(&id, |o| {
                if let inkboard_core::Kind::Connector(c) = &mut o.kind {
                    c.label = Some(Label::new(&text, 16.0, Align::Center));
                }
            });
        }
    }

    fn columns(&mut self, columns: [(&str, Color, [&str; 3]); 3], notes: [usize; 3]) {
        for (i, (title, fill, items)) in columns.iter().enumerate() {
            let x = inkboard_core::num::f64_of(i) * 320.0;
            self.area((x, 0.0, 300.0, 560.0), PALE, title);
            for (k, item) in items.iter().take(notes[i]).enumerate() {
                self.note(x + 30.0, 70.0 + inkboard_core::num::f64_of(k) * 130.0, *fill, item);
            }
        }
    }

    fn kanban(&mut self) {
        self.columns(
            [
                ("To do", YELLOW, ["Write the plan", "Ask for feedback", "Prepare the demo"]),
                ("Doing", BLUE, ["Build the first version", "Review it", ""]),
                ("Done", GREEN, ["Define the goal", "", ""]),
            ],
            [3, 2, 1],
        );
    }

    fn retrospective(&mut self) {
        self.columns(
            [
                ("What went well", GREEN, ["We shipped on time", "Good teamwork", ""]),
                ("What to improve", PINK, ["Too many meetings", "Unclear priorities", ""]),
                ("Next steps", BLUE, ["Agree on priorities", "Fewer meetings", ""]),
            ],
            [2, 2, 2],
        );
    }

    fn swot(&mut self) {
        let cells = [
            ("Strengths", GREEN, "What we do well", 0.0, 0.0),
            ("Weaknesses", PINK, "What we lack", 480.0, 0.0),
            ("Opportunities", BLUE, "What we could seize", 0.0, 320.0),
            ("Threats", ORANGE, "What could hurt us", 480.0, 320.0),
        ];
        for (title, fill, hint, x, y) in cells {
            self.area((x, y, 460.0, 300.0), PALE, title);
            self.note(x + 30.0, y + 80.0, fill, hint);
        }
    }

    fn flowchart(&mut self) {
        let start = self.shape(BoxGeom::Ellipse, (200.0, 0.0, 200.0, 90.0), GREEN, "Start");
        let step = self.shape(BoxGeom::Rect, (200.0, 160.0, 200.0, 90.0), WHITE, "Do the first step");
        let check = self.shape(BoxGeom::Diamond, (175.0, 320.0, 250.0, 150.0), YELLOW, "Is it done?");
        let again = self.shape(BoxGeom::Rect, (560.0, 340.0, 200.0, 90.0), WHITE, "Fix it");
        let end = self.shape(BoxGeom::Ellipse, (200.0, 550.0, 200.0, 90.0), PINK, "End");
        self.arrow(&start, &step, None);
        self.arrow(&step, &check, None);
        self.arrow(&check, &end, Some("Yes"));
        self.arrow(&check, &again, Some("No"));
        self.arrow(&again, &step, None);
    }

    fn architecture(&mut self) {
        let tiers = [("Presentation", BLUE, 0.0), ("Application layer", GREEN, 260.0), ("Data", ORANGE, 520.0)];
        for (title, _, y) in tiers {
            self.area((0.0, y, 760.0, 200.0), PALE, title);
        }
        let web = self.shape(BoxGeom::Rect, (60.0, 70.0, 240.0, 90.0), BLUE, "Web app");
        let mobile = self.shape(BoxGeom::Rect, (460.0, 70.0, 240.0, 90.0), BLUE, "Mobile app");
        let api = self.shape(BoxGeom::Rect, (60.0, 330.0, 240.0, 90.0), GREEN, "API gateway");
        let services = self.shape(BoxGeom::Rect, (460.0, 330.0, 240.0, 90.0), GREEN, "Business services");
        let database = self.shape(BoxGeom::Rect, (60.0, 590.0, 240.0, 90.0), ORANGE, "Database");
        let cache = self.shape(BoxGeom::Rect, (460.0, 590.0, 240.0, 90.0), ORANGE, "Cache store");
        self.arrow(&web, &api, None);
        self.arrow(&mobile, &services, None);
        self.arrow(&api, &database, None);
        self.arrow(&services, &cache, None);
    }
}
