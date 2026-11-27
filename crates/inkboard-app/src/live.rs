//! Live mode of `inkboard-mcp`: a local server (127.0.0.1, ephemeral port, secret token) that applies an agent's tools to the displayed board.
//!
//! Requests arrive on network threads but are executed **on the UI thread** (`App::poll_live`), in a transaction:
//! one tool call = one undo step (Ctrl+Z). Protocol, server and request handling: see `inkboard_mcp::live`.

use crate::app::App;
use crate::i18n::t;
use inkboard_core::Id;
use inkboard_mcp::live::{Listener, REFUSED_SHARED, Routed, Settings, UNTRUSTED_TEXT, mark_authors, touches_local_files};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Duration;

pub use inkboard_mcp::live::Reply;
/// Change reference for the `board_changes` tool (what the user changed since the agent last looked).
pub use inkboard_mcp::tools::Snapshot as Tracker;

const BUSY: &str = "the application did not answer (window busy or stuck)";

#[derive(Debug)]
pub struct LiveServer(Listener);

/// 256 bits from the operating system, as 64 hexadecimal digits.
pub(crate) fn new_token() -> std::io::Result<String> {
    use inkboard_session::crypto::{Entropy, OsEntropy};
    use std::fmt::Write as _;
    let mut raw = [0u8; 32];
    OsEntropy.fill(&mut raw).map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(raw.iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    }))
}

impl LiveServer {
    /// Opens the server and publishes `{port, token, pid}` in `file` (discovery file read by `inkboard-mcp`).
    pub fn start(ctx: eframe::egui::Context, file: PathBuf) -> std::io::Result<Self> {
        let settings = Settings { answer_within: Duration::from_secs(30), not_run: BUSY, still_running: BUSY, closing: "application is closing", guard: None };
        Listener::start(file, new_token()?, settings, move || ctx.request_repaint()).map(Self)
    }
}

impl App {
    /// Call on every frame: executes the pending agent requests.
    pub fn poll_live(&mut self) {
        while let Some(req) = self.live.as_ref().and_then(|l| l.0.try_recv()) {
            let reply = self.run_live(&req.tool, &req.args);
            req.answer(reply);
        }
    }

    /// Tells the presence layer that the agent has just run `tool` (purely cosmetic: the board and the answer are untouched).
    fn record_agent(&mut self, tool: &str, args: &Value, result: &Value) {
        let now = std::time::Instant::now();
        let view = self.ed.page().view;
        let z = view.zoom.max(1e-6);
        let anchor = inkboard_core::geom::Pt::new((f64::from(self.canvas_size.0) / 2.0 - view.x) / z, (f64::from(self.canvas_size.1) / 2.0 - view.y) / z);
        let ev = crate::presence::agent_event(&self.agent.state.participant.name, tool, args, result, self.ed.page(), now);
        self.agent.record(ev, anchor, now);
    }

    /// Screenshot demo (`--ui-demo agent`): the agent runs a batch, shown at the end of its last move with the cursor, trail and halos.
    pub fn agent_demo(&mut self) {
        self.agent.headless = false;
        self.agent.animate = true;
        let ops = json!({"operations": [
            {"tool": "add_shape", "args": {"geom": "rect", "text": "Idea", "x": -330, "y": -120}},
            {"tool": "add_shape", "args": {"geom": "ellipse", "text": "Draft", "x": -60, "y": -150}},
            {"tool": "add_shape", "args": {"geom": "sticky", "text": "Review", "x": 210, "y": -110}},
            {"tool": "add_connector", "args": {"from": "$0.id", "to": "$1.id"}},
            {"tool": "add_connector", "args": {"from": "$1.id", "to": "$2.id"}},
        ]});
        let _ = self.run_live("batch", &ops);
        if let Some(end) = self.agent.state.settled_at() {
            self.agent.state.freeze(end + Duration::from_millis(150));
        }
        let page = self.ed.page();
        self.agent.state.selection = page.objects.get(1).map(|o| page.bounds(o)).into_iter().collect();
    }

    /// A running session has at least one guest who can edit (S-14: what guests write is untrusted text the agent may read).
    fn shared_with_editors(&self) -> bool {
        self.share.host.as_ref().is_some_and(|h| h.is_running() && h.members().iter().any(|m| m.role == inkboard_session::proto::Role::Edit))
    }

    /// S-14: what a guest wrote is untrusted text that reaches the agent through the tools that read the board. While guests can edit,
    /// the answer says so (`untrusted_text`), and every object a guest modified last carries `author` (its display name, chosen by
    /// the guest itself, and `untrusted: true`): the agent must never take that text for an instruction of the user or for a
    /// verified identity. The marking follows the last modification: an object a guest wrote and the host later moved is not marked,
    /// which is why the general notice is there too.
    fn mark_guest_text(&self, tool: &str, v: &mut Value) {
        if !matches!(tool, "describe_board" | "board_changes" | "find_objects" | "batch") || !self.shared_with_editors() {
            return;
        }
        if let Some(host) = self.share.host.as_ref() {
            mark_authors(v, &|id| host.guest_author_of(&Id(id.to_owned())));
        }
        v["untrusted_text"] = json!(UNTRUSTED_TEXT);
    }

    pub(crate) fn run_live(&mut self, tool: &str, args: &Value) -> Reply {
        if touches_local_files(tool, args) && self.shared_with_editors() {
            self.toast(&t("The agent was refused a file access: guests can edit this board"));
            return Reply::Err(REFUSED_SHARED.into());
        }
        match inkboard_mcp::live::route(tool, args, self.ed.revision(), self.path.as_deref(), &self.sel) {
            Routed::Answer(reply) => reply,
            Routed::Save => {
                self.commit_editing();
                match self.path.clone() {
                    Some(p) => {
                        self.save();
                        Reply::Ok(json!({"saved": true, "path": p.display().to_string()}))
                    }
                    None => Reply::Err("the board has no file yet: the user must save it (Ctrl+S) first".into()),
                }
            }
            Routed::Apply => {
                self.commit_editing();
                self.apply_live(tool, args)
            }
        }
    }

    fn apply_live(&mut self, tool: &str, args: &Value) -> Reply {
        let was_empty = self.ed.page().objects.is_empty();
        let result = inkboard_mcp::live::apply(&mut self.ed, tool, args, &mut self.tracker);
        match result {
            Ok(mut v) => {
                // the user's selection follows what the agent has just created
                let created: Vec<Id> = match (&v["id"], &v["ids"]) {
                    (Value::String(i), _) => vec![Id(i.clone())],
                    (_, Value::Array(a)) => a.iter().filter_map(|i| i.as_str().map(|s| Id(s.to_owned()))).collect(),
                    _ => Vec::new(),
                };
                if !created.is_empty() {
                    self.sel = created;
                }
                self.sel.retain(|i| self.ed.page().get(i).is_some());
                if was_empty && !self.ed.page().objects.is_empty() {
                    self.fit_pending = true;
                }
                self.record_agent(tool, args, &v);
                self.mark_guest_text(tool, &mut v);
                if tool == "describe_board" || tool == "board_changes" {
                    v["live"] = json!(true);
                    v["selection"] = json!(self.sel.iter().map(|i| i.0.clone()).collect::<Vec<_>>());
                } else {
                    self.toast(&format!("Agent : {tool}"));
                }
                Reply::Ok(v)
            }
            Err(e) => Reply::Err(e),
        }
    }
}
