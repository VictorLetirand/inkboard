//! Restore points in the application. Every test points the feature at a throw-away folder: the real data folder is never read or written.

use crate::session_host::{HostAddress, HostTransport, SessionNet};
use crate::tests::T;
use inkboard_core::restore::{self, Kind};
use inkboard_core::{Document, Id};
use inkboard_session::sim::{NetConfig, SimNet};
use std::cell::Cell;
use std::path::{Path, PathBuf};

thread_local! {
    static NOW: Cell<u64> = const { Cell::new(0) };
}

fn clock() -> u64 {
    NOW.with(Cell::get)
}

fn set_now(secs: u64) {
    NOW.with(|n| n.set(secs));
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("inkboard-restore-ui-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
    fn root(&self) -> PathBuf {
        self.0.join("restore")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn app(dir: &TempDir) -> T {
    set_now(1_000);
    let mut t = T::new();
    t.app().restore.dir = Some(dir.root());
    t.app().restore.clock = clock;
    keep_autosave_away(&mut t);
    t.h.step();
    t.h.step();
    t
}

/// The ordinary autosave writes to the real data folder 10 seconds after a change: push it far into the future.
fn keep_autosave_away(t: &mut T) {
    t.app().last_autosave = crate::platform::Instant::now() + std::time::Duration::from_hours(24);
}

fn points_of(dir: &TempDir, path: Option<&Path>) -> Vec<restore::Point> {
    restore::points(&dir.root(), &restore::board_key(path)).unwrap()
}

fn rect_count(t: &mut T) -> usize {
    t.app().ed.doc.pages.iter().map(|p| p.objects.len()).sum()
}

#[test]
fn restore_points_are_off_by_default_in_tests() {
    let mut t = T::new();
    assert!(t.app().restore.dir.is_none());
    assert!(!t.app().restore_available());
    t.app().create_restore_point();
    t.h.step();
}

#[test]
fn a_manual_point_is_a_full_copy_of_the_board() {
    let dir = TempDir::new();
    let mut t = app(&dir);
    t.add_rect(10.0, 10.0, 50.0, 50.0);
    t.add_rect(100.0, 10.0, 50.0, 50.0);
    t.app().create_restore_point();
    let points = points_of(&dir, None);
    assert_eq!(points.len(), 1);
    assert_eq!(points[0].kind, Kind::Manual);
    assert_eq!(points[0].time, 1_000);
    assert_eq!(restore::load(&points[0]).unwrap(), t.app().ed.doc);
}

#[test]
fn a_manual_point_includes_the_text_being_typed() {
    let dir = TempDir::new();
    let mut t = app(&dir);
    let id = t.add_rect(10.0, 10.0, 80.0, 50.0);
    t.app().start_editing(&id, None);
    t.h.step();
    t.app().editing.as_mut().expect("editor").buf.push_str("typed text");
    t.app().create_restore_point();
    let doc = restore::load(&points_of(&dir, None)[0]).unwrap();
    let text = doc.pages[0].get(&id).and_then(|o| if let inkboard_core::Kind::Box(b) = &o.kind { Some(b.label.text.to_plain()) } else { None });
    assert_eq!(text.as_deref(), Some("typed text"));
}

#[test]
fn an_automatic_point_needs_a_change_and_ten_minutes() {
    let dir = TempDir::new();
    let mut t = app(&dir);
    for _ in 0..3 {
        t.h.step();
    }
    set_now(1_000 + 3_600);
    t.h.step();
    assert!(points_of(&dir, None).is_empty(), "an unchanged board gets no point, however long it waits");

    t.add_rect(0.0, 0.0, 40.0, 40.0);
    t.h.step();
    let points = points_of(&dir, None);
    assert_eq!((points.len(), points[0].kind), (1, Kind::Auto), "first change after a long time");

    t.add_rect(60.0, 0.0, 40.0, 40.0);
    set_now(1_000 + 3_600 + 599);
    t.h.step();
    assert_eq!(points_of(&dir, None).len(), 1, "less than ten minutes after the last point");
    set_now(1_000 + 3_600 + 600);
    t.h.step();
    assert_eq!(points_of(&dir, None).len(), 2);

    set_now(1_000 + 3_600 + 5_000);
    t.h.step();
    assert_eq!(points_of(&dir, None).len(), 2, "nothing changed since the last point");
}
#[test]
fn opening_a_point_leaves_the_file_alone_and_keeps_the_current_state() {
    let dir = TempDir::new();
    let file = dir.0.join("board.inkboard.json");
    let mut t = app(&dir);
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    inkboard_core::serial::save(&t.app().ed.doc, &file).unwrap();
    let on_disk = std::fs::read(&file).unwrap();
    t.app().path = Some(file.clone());
    t.app().saved_rev = t.app().ed.revision();
    t.app().create_restore_point();
    let before: Document = t.app().ed.doc.clone();
    t.add_rect(100.0, 0.0, 40.0, 40.0);
    t.add_rect(200.0, 0.0, 40.0, 40.0);
    let current = t.app().ed.doc.clone();
    let manual = points_of(&dir, Some(&file)).into_iter().find(|p| p.kind == Kind::Manual).expect("manual point");

    t.app().open_restore_point(&manual);
    t.h.step();

    assert_eq!(std::fs::read(&file).unwrap(), on_disk, "the original file was written");
    assert_eq!(t.app().path, None, "the point opens as an unsaved board");
    assert!(t.app().dirty());
    assert_eq!(rect_count(&mut t), 1);
    assert_eq!(t.app().ed.doc.pages[0].objects, before.pages[0].objects);
    let auto = points_of(&dir, Some(&file)).into_iter().find(|p| p.kind == Kind::Auto).expect("the current state was kept");
    assert_eq!(restore::load(&auto).unwrap(), current);
}

#[test]
fn nothing_is_opened_when_the_current_board_cannot_be_kept() {
    let dir = TempDir::new();
    let mut t = app(&dir);
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    t.app().create_restore_point();
    let point = points_of(&dir, None).remove(0);
    t.add_rect(100.0, 0.0, 40.0, 40.0);
    let current = t.app().ed.doc.clone();
    let blocker = dir.0.join("not-a-folder");
    std::fs::write(&blocker, "x").unwrap();
    t.app().restore.dir = Some(blocker);
    t.app().open_restore_point(&point);
    assert_eq!(t.app().ed.doc, current, "the board was replaced although it could not be kept");
    assert!(t.app().toast.as_ref().is_some_and(|(m, _)| m.contains("Cannot open")), "{:?}", t.app().toast);
}

#[test]
fn an_unreadable_point_is_reported_and_leaves_the_board_alone() {
    let dir = TempDir::new();
    let mut t = app(&dir);
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    t.app().create_restore_point();
    let point = points_of(&dir, None).remove(0);
    std::fs::write(&point.path, "{ broken").unwrap();
    let current = t.app().ed.doc.clone();
    t.app().open_restore_point(&point);
    assert_eq!(t.app().ed.doc, current);
    assert!(points_of(&dir, None).iter().all(|p| p.kind == Kind::Manual), "no automatic point for a failed open");
    assert!(t.app().restore.dir.is_some());
}

struct FakeNet(SimNet);

impl SessionNet for FakeNet {
    fn start(&mut self) -> Result<(Box<dyn HostTransport>, HostAddress), String> {
        Ok((Box::new(self.0.transport("host")), HostAddress { host: "host".to_owned(), relays: Vec::new() }))
    }
}

#[test]
fn restore_points_are_refused_while_sharing() {
    let dir = TempDir::new();
    let mut t = app(&dir);
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    t.app().create_restore_point();
    let point = points_of(&dir, None).remove(0);
    t.app().share.net = Some(Box::new(FakeNet(SimNet::new(3, NetConfig::ideal()))));
    crate::share_ui::start(t.app());
    for _ in 0..3 {
        t.h.step();
    }
    assert!(t.app().share.is_running(), "setup: the session did not start");
    assert!(!t.app().restore_available());
    let count = points_of(&dir, None).len();
    t.app().create_restore_point();
    t.add_rect(100.0, 0.0, 40.0, 40.0);
    set_now(1_000 + 10_000);
    t.h.step();
    assert_eq!(points_of(&dir, None).len(), count, "a point was written while sharing");
    let current = t.app().ed.doc.clone();
    t.app().open_restore_point(&point);
    assert_eq!(t.app().ed.doc, current);
}

#[test]
fn a_write_failure_is_reported_once_for_automatic_points() {
    let dir = TempDir::new();
    let mut t = app(&dir);
    let blocker = dir.0.join("not-a-folder");
    std::fs::write(&blocker, "x").unwrap();
    t.app().restore.dir = Some(blocker);
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    t.app().toast = None;
    set_now(1_000 + 600);
    t.h.step();
    let first = t.app().toast.clone().map(|(m, _)| m);
    assert!(first.as_deref().is_some_and(|m| m.contains("Automatic restore point failed")), "{first:?}");
    t.app().toast = None;
    set_now(1_000 + 1_300);
    t.h.step();
    assert!(t.app().toast.is_none(), "the failure was reported again: {:?}", t.app().toast);
}

#[test]
fn a_manual_point_that_cannot_be_written_says_so() {
    let dir = TempDir::new();
    let mut t = app(&dir);
    let blocker = dir.0.join("not-a-folder");
    std::fs::write(&blocker, "x").unwrap();
    t.app().restore.dir = Some(blocker);
    t.app().create_restore_point();
    assert!(t.app().toast.as_ref().is_some_and(|(m, _)| m.contains("Cannot create the restore point")), "{:?}", t.app().toast);
}

#[test]
fn the_window_follows_the_board_when_it_is_replaced() {
    let dir = TempDir::new();
    let mut t = app(&dir);
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    t.app().create_restore_point();
    t.app().restore.open = true;
    t.h.step();
    t.h.step();
    let untitled = restore::board_key(None);
    assert_eq!(t.app().restore.listed_key(), Some(untitled.as_str()));
    let file = dir.0.join("other.inkboard.json");
    t.app().path = Some(file.clone());
    t.h.step();
    t.h.step();
    assert_eq!(t.app().restore.listed_key(), Some(restore::board_key(Some(&file)).as_str()), "the list still shows the previous board");
}

fn sized_app(dir: &TempDir, size: (f32, f32)) -> T {
    set_now(1_000);
    let mut h = egui_kittest::Harness::builder().with_size(eframe::egui::vec2(size.0, size.1)).build_eframe(|cc| {
        let mut app = crate::app::App::build(cc, None, None, false);
        app.system_image = || None;
        app
    });
    h.step();
    h.step();
    let mut t = T { h };
    t.app().fit_pending = false;
    t.app().restore.dir = Some(dir.root());
    t.app().restore.clock = clock;
    keep_autosave_away(&mut t);
    t.h.step();
    t
}

fn window_rect(t: &T) -> eframe::egui::Rect {
    t.h.ctx.memory(|m| m.area_rect(eframe::egui::Id::new("restore_points"))).expect("the restore window is not shown")
}

fn fill_window(t: &mut T, dir: &TempDir) {
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    t.app().create_restore_point();
    set_now(1_000 + 700);
    t.add_rect(60.0, 0.0, 40.0, 40.0);
    t.h.step();
    t.h.step();
    let first = points_of(dir, None).remove(0);
    std::fs::write(dir.root().join(restore::board_key(None)).join("manual-000000000005-000.inkboard.json"), "{ broken").unwrap();
    assert!(first.time <= 1_700);
    t.app().restore.open = true;
    for _ in 0..4 {
        t.h.step();
    }
}

#[test]
fn the_window_fits_the_screen_at_1024_and_420_wide_and_closes() {
    for size in [(1024.0, 700.0), (420.0, 700.0)] {
        let dir = TempDir::new();
        let mut t = sized_app(&dir, size);
        fill_window(&mut t, &dir);
        let screen = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(size.0, size.1));
        let rect = window_rect(&t);
        assert!(screen.expand(0.5).contains_rect(rect), "{size:?}: the window leaves the screen: {rect:?}");
        t.app().restore.open = false;
        t.h.step();
        t.h.step();
        assert!(t.app().restore.listed_key().is_some());
    }
}

#[test]
fn a_restored_board_stays_modified_after_an_edit() {
    let dir = TempDir::new();
    let mut t = app(&dir);
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    t.app().create_restore_point();
    let point = points_of(&dir, None).remove(0);
    t.app().open_restore_point(&point);
    assert!(t.app().dirty(), "setup: a restored board is unsaved");
    t.add_rect(100.0, 0.0, 40.0, 40.0);
    assert!(t.app().dirty(), "one edit made the restored board look saved");
    t.add_rect(200.0, 0.0, 40.0, 40.0);
    assert!(t.app().dirty());
}

#[test]
fn automatic_points_resume_when_the_clock_goes_back() {
    let dir = TempDir::new();
    let mut t = app(&dir);
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    set_now(1_000 + 700);
    t.h.step();
    assert_eq!(points_of(&dir, None).len(), 1, "setup");
    set_now(100);
    t.h.step();
    t.add_rect(60.0, 0.0, 40.0, 40.0);
    t.h.step();
    set_now(100 + 600);
    t.h.step();
    assert_eq!(points_of(&dir, None).len(), 2, "no automatic point after the clock went back");
}

#[test]
fn a_replaced_board_does_not_inherit_the_change_flag() {
    let dir = TempDir::new();
    let other = dir.0.join("other.inkboard.json");
    inkboard_core::serial::save(&Document::new("other"), &other).unwrap();
    let mut t = app(&dir);
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    t.h.step();
    t.app().open_path(&other);
    t.h.step();
    set_now(1_000 + 5_000);
    t.h.step();
    assert!(points_of(&dir, None).is_empty() && points_of(&dir, Some(&other)).is_empty(), "the opened board inherited the previous one's changes");
}
#[test]
fn an_opened_point_does_not_trigger_another_automatic_point() {
    let dir = TempDir::new();
    let mut t = app(&dir);
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    t.app().create_restore_point();
    t.add_rect(100.0, 0.0, 40.0, 40.0);
    t.h.step();
    let point = points_of(&dir, None).into_iter().find(|p| p.kind == Kind::Manual).expect("manual");
    t.app().open_restore_point(&point);
    t.h.step();
    let after_open = points_of(&dir, None).len();
    set_now(1_000 + 5_000);
    t.h.step();
    assert_eq!(points_of(&dir, None).len(), after_open, "the restored content is already in the point it came from");
}

#[test]
fn unused_images_are_left_out_of_a_point_but_kept_in_the_board() {
    let dir = TempDir::new();
    let mut t = app(&dir);
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    t.app().ed.doc.add_asset("image/png", vec![1, 2, 3, 4, 5]);
    t.app().create_restore_point();
    assert_eq!(t.app().ed.doc.assets.len(), 1, "the open board lost its image");
    let saved = restore::load(&points_of(&dir, None)[0]).unwrap();
    assert!(saved.assets.is_empty(), "an unused image was copied into the point");
}

#[test]
fn reopening_the_window_reads_the_list_again_and_clears_the_error() {
    let dir = TempDir::new();
    let mut t = app(&dir);
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    t.app().create_restore_point();
    t.app().open_restore_window();
    t.h.step();
    t.h.step();
    assert_eq!(t.app().restore.listed_count(), Some(1));
    t.app().restore.set_open_error_for_test("old error");
    t.app().restore.open = false;
    let doc = Document::new("from another window");
    restore::create(&dir.root(), &restore::board_key(None), &doc, Kind::Manual, 2_000).unwrap();
    t.app().open_restore_window();
    assert_eq!(t.app().restore.open_error_for_test(), None, "the previous error is still shown");
    t.h.step();
    t.h.step();
    assert_eq!(t.app().restore.listed_count(), Some(2), "the list was not read again");
}

#[test]
fn deleting_then_undoing_page_one_keeps_the_change_flag() {
    let dir = TempDir::new();
    let mut t = app(&dir);
    t.app().ed.add_page("Page 2");
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    t.h.step();
    let first = t.app().ed.doc.pages[0].id.clone();
    t.app().ed.remove_page(&first);
    t.h.step();
    t.app().ed.undo();
    t.h.step();
    set_now(1_000 + 700);
    t.h.step();
    assert_eq!(points_of(&dir, None).len(), 1, "removing the first page made the tracker forget the changes");
}

#[test]
fn reopening_the_same_file_resets_the_tracking() {
    let dir = TempDir::new();
    let file = dir.0.join("board.inkboard.json");
    let mut t = app(&dir);
    inkboard_core::serial::save(&t.app().ed.doc, &file).unwrap();
    t.app().path = Some(file.clone());
    t.app().saved_rev = t.app().ed.revision();
    t.h.step();
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    t.h.step();
    t.app().open_path(&file);
    t.h.step();
    set_now(1_000 + 700);
    t.h.step();
    assert!(points_of(&dir, Some(&file)).is_empty(), "the reopened file got a point from the changes that were discarded");
}

#[test]
fn a_new_mermaid_board_resets_the_tracking() {
    let dir = TempDir::new();
    let mut t = app(&dir);
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    t.h.step();
    t.app().import_mermaid("flowchart TD\n  A --> B", true).unwrap();
    t.app().saved_rev = t.app().ed.revision();
    t.h.step();
    set_now(1_000 + 700);
    t.h.step();
    assert!(points_of(&dir, None).is_empty(), "the new board inherited the previous board's changes");
}

#[test]
fn a_new_board_resets_the_tracking() {
    // "New board" deletes the safety copy of the data folder: it only runs in a child process whose data folder is a throw-away one
    crate::tests_ui::isolated_in("tests_restore", "a_new_board_resets_the_tracking", |_| {
        let dir = TempDir::new();
        let mut t = app(&dir);
        t.add_rect(0.0, 0.0, 40.0, 40.0);
        t.h.step();
        t.app().new_document();
        t.h.step();
        set_now(1_000 + 700);
        t.h.step();
        assert!(points_of(&dir, None).is_empty(), "the new board inherited the previous board's changes");
    });
}

fn opened_message(t: &mut T) -> String {
    t.app().toast.clone().map(|(m, _)| m).unwrap_or_default()
}

#[test]
fn the_message_of_a_saved_board_says_to_reopen_its_file() {
    let dir = TempDir::new();
    let file = dir.0.join("board.inkboard.json");
    let mut t = app(&dir);
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    inkboard_core::serial::save(&t.app().ed.doc, &file).unwrap();
    t.app().path = Some(file.clone());
    t.app().create_restore_point();
    let point = points_of(&dir, Some(&file)).remove(0);
    t.app().open_restore_point(&point);
    let message = opened_message(&mut t);
    assert!(message.contains("reopen its file"), "{message}");
}

#[test]
fn the_message_of_an_unsaved_board_points_to_this_list() {
    let dir = TempDir::new();
    let mut t = app(&dir);
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    t.app().create_restore_point();
    let point = points_of(&dir, None).remove(0);
    t.app().open_restore_point(&point);
    let message = opened_message(&mut t);
    assert!(message.contains("in this list") && !message.contains("reopen its file"), "{message}");
}

#[test]
fn successive_openings_with_future_dated_points_keep_what_each_one_saved() {
    let dir = TempDir::new();
    let mut t = app(&dir);
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    let doc = t.app().ed.doc.clone();
    let key = restore::board_key(None);
    restore::create(&dir.root(), &key, &doc, Kind::Manual, 5_000).unwrap();
    for i in 0..20 {
        restore::create(&dir.root(), &key, &doc, Kind::Auto, 6_000 + i).unwrap();
    }
    let manual = points_of(&dir, None).into_iter().find(|p| p.kind == Kind::Manual).expect("manual");
    t.app().open_restore_point(&manual);
    let first = points_of(&dir, None).into_iter().find(|p| p.kind == Kind::Auto && p.time == 1_000).expect("the first kept board");
    set_now(1_001);
    t.add_rect(100.0, 0.0, 40.0, 40.0);
    t.app().open_restore_point(&manual);
    assert!(first.path.exists(), "the board kept by the first opening was purged by the second");
    assert!(points_of(&dir, None).iter().any(|p| p.time == 1_001), "the board kept by the second opening is missing");
}

#[test]
fn opening_the_oldest_point_does_not_purge_it() {
    let dir = TempDir::new();
    let mut t = app(&dir);
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    let doc = t.app().ed.doc.clone();
    let key = restore::board_key(None);
    for i in 0..20 {
        restore::create(&dir.root(), &key, &doc, Kind::Auto, 100 + i).unwrap();
    }
    let oldest = points_of(&dir, None).pop().expect("points");
    assert_eq!(oldest.time, 100);
    t.app().open_restore_point(&oldest);
    assert!(oldest.path.exists(), "the point that was being opened was purged");
    assert!(points_of(&dir, None).iter().any(|p| p.time == 1_000), "the board kept by the opening is missing");
}

#[test]
fn a_board_reloaded_after_an_outside_change_resets_the_tracking() {
    let dir = TempDir::new();
    let file = dir.0.join("watched.inkboard.json");
    let mut t = app(&dir);
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    t.h.step();
    t.app().save_to(&file);
    t.h.step();
    // another program rewrites the file (a different modification time is forced: the filesystem clock can be coarse)
    let mut doc = inkboard_core::serial::load(&file).unwrap();
    doc.name = "changed elsewhere".to_owned();
    inkboard_core::serial::save(&doc, &file).unwrap();
    std::fs::File::options().write(true).open(&file).unwrap().set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5)).unwrap();
    t.app().last_watch = crate::platform::Instant::now().checked_sub(std::time::Duration::from_secs(1)).unwrap();
    t.h.step();
    assert_eq!(t.app().ed.doc.name, "changed elsewhere", "setup: the board was not reloaded");
    set_now(1_000 + 700);
    t.h.step();
    assert!(points_of(&dir, Some(&file)).is_empty(), "the reloaded board inherited the changes of the one it replaced");
}

#[test]
fn the_window_list_uses_the_summaries_it_already_read() {
    let dir = TempDir::new();
    let mut t = app(&dir);
    t.add_rect(0.0, 0.0, 40.0, 40.0);
    t.app().ed.doc.name = "Before".to_owned();
    t.app().create_restore_point();
    t.app().open_restore_window();
    t.h.step();
    t.h.step();
    let point = points_of(&dir, None).remove(0);
    let modified = std::fs::metadata(&point.path).unwrap().modified().unwrap();
    let text = std::fs::read_to_string(&point.path).unwrap().replace("Before", "Behind");
    std::fs::write(&point.path, text).unwrap();
    std::fs::File::options().write(true).open(&point.path).unwrap().set_modified(modified).unwrap();
    t.app().restore.open = false;
    t.app().open_restore_window();
    t.h.step();
    t.h.step();
    assert_eq!(t.app().restore.listed_name(0), Some("Before".to_owned()), "the list read the file again");
}
