//! `point_to_page`: an object leads to another page (the link the application follows and zooms into), set and removed by an agent, and
//! read back by `describe_board` with detail "full". Run with the real `inkboard-mcp` binary.

mod common;

use common::{Client, temp_dir};
use inkboard_core::serial;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn setup(tag: &str) -> (Client, PathBuf) {
    let dir = temp_dir(tag);
    let mut c = Client::start(&dir);
    let board = dir.join("b.inkboard");
    c.tool("create_board", json!({"path": board.display().to_string()})).unwrap();
    (c, board)
}

fn call(c: &mut Client, board: &Path, tool: &str, mut args: Value) -> Result<Value, String> {
    args["path"] = json!(board.display().to_string());
    c.tool(tool, args)
}

fn ok(c: &mut Client, board: &Path, tool: &str, args: Value) -> Value {
    call(c, board, tool, args).unwrap_or_else(|e| panic!("{tool}: {e}"))
}

/// A board of three pages ("Overview", "Detail", "Notes") and a shape on the first one; returns the shape's id.
fn three_pages(c: &mut Client, board: &Path) -> String {
    ok(c, board, "manage_pages", json!({"action": "rename", "page": 1, "name": "Overview"}));
    ok(c, board, "add_page", json!({"name": "Detail"}));
    ok(c, board, "add_page", json!({"name": "Notes"}));
    let r = ok(c, board, "add_shape", json!({"page": 1, "geom": "rect", "text": "Open the detail", "x": 0, "y": 0, "w": 200, "h": 100}));
    r["id"].as_str().expect("id").to_owned()
}

fn link_of(board: &Path, id: &str) -> Option<String> {
    let doc = serial::load(board).expect("board");
    doc.pages.iter().flat_map(|p| p.objects.iter()).find(|o| o.id.0 == id).and_then(|o| o.link.as_ref().map(|l| l.0.clone()))
}

fn page_id(board: &Path, number: usize) -> String {
    serial::load(board).expect("board").pages[number - 1].id.0.clone()
}

fn described(c: &mut Client, board: &Path, id: &str) -> Value {
    let r = ok(c, board, "describe_board", json!({"page": 1, "detail": "full"}));
    r["page"]["objects"].as_array().expect("objects").iter().find(|o| o["id"] == id).cloned().unwrap_or_else(|| panic!("{id} not in {r}"))
}

#[test]
fn an_object_is_linked_to_a_page_by_number_or_by_name_and_it_is_read_back() {
    let (mut c, board) = setup("link-set");
    let id = three_pages(&mut c, &board);

    let r = ok(&mut c, &board, "point_to_page", json!({"page": 1, "id": id, "to": 2}));
    assert_eq!(r["id"], id.as_str());
    assert_eq!(r["linked_to"], json!({"number": 2, "name": "Detail"}), "{r}");
    assert_eq!(link_of(&board, &id), Some(page_id(&board, 2)), "the file holds the link to the second page");
    assert_eq!(described(&mut c, &board, &id)["link"], json!({"page": 2, "name": "Detail"}));

    // by name, and a link replaced
    ok(&mut c, &board, "point_to_page", json!({"page": 1, "id": id, "to": "Notes"}));
    assert_eq!(link_of(&board, &id), Some(page_id(&board, 3)));
    assert_eq!(described(&mut c, &board, &id)["link"], json!({"page": 3, "name": "Notes"}));
}

#[test]
fn a_link_is_removed_and_an_object_without_link_says_nothing() {
    let (mut c, board) = setup("link-remove");
    let id = three_pages(&mut c, &board);
    assert!(described(&mut c, &board, &id).get("link").is_none(), "no link key on an object that has none");

    ok(&mut c, &board, "point_to_page", json!({"page": 1, "id": id, "to": 2}));
    let r = ok(&mut c, &board, "point_to_page", json!({"page": 1, "id": id, "remove": true}));
    assert_eq!(r["linked_to"], Value::Null, "{r}");
    assert_eq!(link_of(&board, &id), None);
    assert!(described(&mut c, &board, &id).get("link").is_none());
    // removing what is not there is not an error
    ok(&mut c, &board, "point_to_page", json!({"page": 1, "id": id, "remove": true}));
}

#[test]
fn what_cannot_be_linked_is_refused_and_changes_nothing() {
    let (mut c, board) = setup("link-refused");
    let id = three_pages(&mut c, &board);
    let err = |c: &mut Client, args: Value| call(c, &board, "point_to_page", args).expect_err("must be refused");

    assert!(err(&mut c, json!({"page": 1, "id": id, "to": 9})).contains("page not found"), "unknown page");
    assert!(err(&mut c, json!({"page": 1, "id": id, "to": 1})).contains("same page"), "the page of the object itself");
    assert!(err(&mut c, json!({"page": 1, "id": id})).contains("`to` or `remove`"), "neither a target nor a removal");
    assert!(err(&mut c, json!({"page": 1, "id": id, "to": 2, "remove": true})).contains("not both"), "both");
    assert!(err(&mut c, json!({"page": 1, "id": "nope", "to": 2})).contains("nope"), "unknown object");
    assert_eq!(link_of(&board, &id), None, "nothing was linked");

    ok(&mut c, &board, "update_object", json!({"page": 1, "id": id, "locked": true}));
    assert!(err(&mut c, json!({"page": 1, "id": id, "to": 2})).contains("locked"), "a locked object keeps its state");
    assert_eq!(link_of(&board, &id), None);
}

#[test]
fn a_link_to_a_deleted_page_is_reported_broken() {
    let (mut c, board) = setup("link-broken");
    let id = three_pages(&mut c, &board);
    ok(&mut c, &board, "point_to_page", json!({"page": 1, "id": id, "to": 3}));
    ok(&mut c, &board, "manage_pages", json!({"action": "delete", "page": 3}));
    let d = described(&mut c, &board, &id);
    assert_eq!(d["link"], json!({"page": null, "broken": true}), "{d}");
    // it can be linked again, or removed
    ok(&mut c, &board, "point_to_page", json!({"page": 1, "id": id, "to": 2}));
    assert_eq!(described(&mut c, &board, &id)["link"], json!({"page": 2, "name": "Detail"}));
}

#[test]
fn the_tool_is_listed_and_documented() {
    let (mut c, _board) = setup("link-listed");
    let tools = c.request("tools/list", json!({}));
    let list = tools["result"]["tools"].as_array().expect("tools");
    let tool = list.iter().find(|t| t["name"] == "point_to_page").expect("point_to_page is listed");
    let text = tool["description"].as_str().unwrap_or_default();
    assert!(text.contains("zoom"), "the description says what a link is for: {text}");
}

fn link_issues(c: &mut Client, board: &Path, page: u32) -> Vec<(String, String)> {
    let r = ok(c, board, "check_layout", json!({"page": page}));
    r["issues"]
        .as_array()
        .expect("issues")
        .iter()
        .filter(|i| matches!(i["kind"].as_str(), Some("broken_link" | "link_loop")))
        .map(|i| (i["kind"].as_str().unwrap_or_default().to_owned(), i["ids"][0].as_str().unwrap_or_default().to_owned()))
        .collect()
}

#[test]
fn check_layout_reports_a_broken_link_and_a_loop_of_links() {
    let (mut c, board) = setup("link-check");
    let id = three_pages(&mut c, &board);
    assert_eq!(link_issues(&mut c, &board, 1).len(), 0, "no link, nothing to report");

    ok(&mut c, &board, "point_to_page", json!({"page": 1, "id": id, "to": 2}));
    assert_eq!(link_issues(&mut c, &board, 1).len(), 0, "a link that leads forward is fine");

    // page 2 leads back to page 1: both objects are in a loop
    let back = ok(&mut c, &board, "add_shape", json!({"page": 2, "geom": "rect", "text": "Back", "x": 0, "y": 0, "w": 200, "h": 100}));
    let back = back["id"].as_str().expect("id").to_owned();
    ok(&mut c, &board, "point_to_page", json!({"page": 2, "id": back, "to": 1}));
    assert_eq!(link_issues(&mut c, &board, 1), vec![("link_loop".to_owned(), id.clone())]);
    assert_eq!(link_issues(&mut c, &board, 2), vec![("link_loop".to_owned(), back.clone())]);
    assert!(!ok(&mut c, &board, "check_layout", json!({"page": 1}))["ok"].as_bool().unwrap_or(true), "a loop is a warning, so not ok");
    // `ids` keeps only the issues of those objects
    let only = ok(&mut c, &board, "check_layout", json!({"page": 1, "ids": [id.clone()]}));
    assert_eq!(only["issues"].as_array().map(Vec::len), Some(1));

    // page 3 is a dead end: the loop is gone for a link to it, then the page is deleted and the link is broken
    ok(&mut c, &board, "point_to_page", json!({"page": 2, "id": back, "remove": true}));
    assert_eq!(link_issues(&mut c, &board, 1).len(), 0);
    ok(&mut c, &board, "point_to_page", json!({"page": 1, "id": id, "to": 3}));
    ok(&mut c, &board, "manage_pages", json!({"action": "delete", "page": 3}));
    assert_eq!(link_issues(&mut c, &board, 1), vec![("broken_link".to_owned(), id)]);
}

#[test]
fn the_list_of_pages_says_which_pages_are_linked_and_from_where() {
    let (mut c, board) = setup("link-listing");
    let id = three_pages(&mut c, &board);
    let listed = |c: &mut Client| ok(c, &board, "manage_pages", json!({"action": "list"}))["pages"].clone();
    assert!(listed(&mut c).as_array().expect("pages").iter().all(|p| p.get("linked_from").is_none()), "no link yet");

    ok(&mut c, &board, "point_to_page", json!({"page": 1, "id": id, "to": 2}));
    let pages = listed(&mut c);
    assert_eq!(pages[1]["linked_from"], json!([{"page": 1, "id": id}]), "{pages}");
    assert!(pages[0].get("linked_from").is_none() && pages[2].get("linked_from").is_none());
    // describe_board lists the pages the same way
    let d = ok(&mut c, &board, "describe_board", json!({"page": 1}));
    assert_eq!(d["pages"][1]["linked_from"], json!([{"page": 1, "id": id}]), "{d}");

    ok(&mut c, &board, "point_to_page", json!({"page": 1, "id": id, "remove": true}));
    assert!(listed(&mut c)[1].get("linked_from").is_none());
}
