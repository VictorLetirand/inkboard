//! A PDF import and a session joined meanwhile: the import is cancelled, and nothing reaches the shared board.

use super::*;
use crate::tests_pdf::pdf_file;
use std::time::Duration;

#[test]
fn joining_a_session_cancels_a_running_import_and_nothing_reaches_the_shared_board() {
    let mut w = World::new(100);
    w.app().start_pdf_import(&pdf_file("join.pdf", 60));
    assert!(w.app().pdf_job.is_some());
    w.join(Role::Edit, "Bob");
    assert!(w.app().guest_active());
    assert!(w.app().pdf_job.is_none(), "joining ends the import");
    for _ in 0..20 {
        w.pump(1);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(w.mirrors_host(), "the shared board is the host's, with no page of the PDF");
    assert_eq!(w.host.seqr.doc().pages.len(), 1);
}
