//! What a call of the host's MCP agent touched on the board, to show it to the people looking (see [`crate::SessionHost::send_agent`]).

use inkboard_core::geom::{Pt, Rect};
use inkboard_core::{Id, Page};
use serde_json::Value;

/// Tools that only read the board: shown as a look, never as a move.
pub const LOOK_TOOLS: [&str; 8] = ["describe_board", "board_changes", "render", "export", "find_objects", "check_layout", "search_icons", "list_icon_groups"];

/// An object touched by an agent call, with its frame (world units) after the call.
#[derive(Clone, Debug)]
pub struct Target {
    pub id: Id,
    pub frame: Rect,
}

/// Is `tool` one that only reads the board?
#[must_use]
pub fn is_look_tool(tool: &str) -> bool {
    LOOK_TOOLS.contains(&tool)
}

fn push_ids(v: &Value, out: &mut Vec<String>) {
    for key in ["id", "ids", "from", "to"] {
        match v.get(key) {
            Some(Value::String(s)) => out.push(s.clone()),
            Some(Value::Array(a)) => out.extend(a.iter().filter_map(|i| i.as_str().map(str::to_owned))),
            _ => {}
        }
    }
}

/// Objects named by a call (its arguments) or created by it (its result) that still exist on `page`.
fn targets_of(args: &Value, result: &Value, page: &Page) -> Vec<Target> {
    let mut names = Vec::new();
    push_ids(args, &mut names);
    push_ids(result, &mut names);
    let mut out: Vec<Target> = Vec::new();
    for n in names {
        let id = Id(n);
        if out.iter().all(|t| t.id != id)
            && let Some(o) = page.get(&id)
        {
            out.push(Target { id, frame: page.bounds(o) });
        }
    }
    out
}

/// The objects touched by a successful call, one group per operation (a `batch` has several). `page` is the board after the call;
/// ids that no longer exist are ignored, and a reading tool touches nothing.
#[must_use]
pub fn steps(tool: &str, args: &Value, result: &Value, page: &Page) -> Vec<Vec<Target>> {
    if is_look_tool(tool) {
        return Vec::new();
    }
    if tool != "batch" {
        return Some(targets_of(args, result, page)).filter(|t| !t.is_empty()).into_iter().collect();
    }
    let ops = args.get("operations").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let results = result.get("results").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    ops.iter().zip(results).map(|(op, res)| targets_of(op.get("args").unwrap_or(&Value::Null), res, page)).filter(|t| !t.is_empty()).collect()
}

/// What the others are told of a call: the action (`look`, or the name of the tool), the objects touched and the middle of them.
#[must_use]
pub fn relayed<'a>(tool: &str, look: bool, targets: impl Iterator<Item = &'a Target>) -> (String, Vec<Id>, Option<Pt>) {
    let targets: Vec<&Target> = targets.collect();
    let at = targets.iter().map(|t| t.frame).reduce(|a, b| a.union(&b)).map(|r| r.center());
    let action = if look { "look".to_owned() } else { tool.to_owned() };
    (action, targets.iter().map(|t| t.id.clone()).collect(), at)
}
