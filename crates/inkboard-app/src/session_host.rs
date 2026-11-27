//! Host side of a shared session: it lives in `inkboard-host`, which has no user interface. This module re-exports it and keeps what
//! belongs to the application: the translated texts, the display name kept in the data folder, the relay of the MCP agent's actions and
//! the position of the host's cursor.

use crate::i18n::t;
use crate::presence::{Action, AgentEvent};
use eframe::egui;
use inkboard_core::geom::Pt;
use inkboard_core::model::Id;
pub use inkboard_host::*;

/// The host's texts in the language of the interface.
pub fn host_text(text: HostText) -> String {
    match text {
        HostText::Host => t("Host"),
        HostText::Guest => t("Guest"),
        HostText::GuestWhoLeft => t("a guest who left"),
        HostText::Someone => t("someone"),
    }
}

/// Relays an action of the host's MCP agent to the guests (they see the agent act).
pub trait ForwardAgent {
    fn forward_agent(&mut self, ev: &AgentEvent);
}

impl ForwardAgent for SessionHost {
    fn forward_agent(&mut self, ev: &AgentEvent) {
        let targets: Vec<Id> = ev.targets().map(|t| t.id.clone()).collect();
        let at = ev.targets().map(|t| t.frame).reduce(|a, b| a.union(&b)).map(|r| r.center());
        let action = if ev.action == Action::Look { "look".to_owned() } else { ev.tool.clone() };
        self.send_agent(ev.name.clone(), action, targets, at);
    }
}

fn name_path() -> std::path::PathBuf {
    crate::platform::data_dir().join("display_name")
}

/// The host's name from the data folder (`display_name`, like `language`), when the user chose one.
pub fn load_display_name() -> Option<String> {
    let name = sanitize_name(&std::fs::read_to_string(name_path()).ok()?, "");
    (!name.is_empty()).then_some(name)
}

pub fn save_display_name(name: &str) {
    let path = name_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, sanitize_name(name, &t("Host")));
}

/// Point of the world under a screen position (used to send the host's cursor).
pub fn world_point(screen: egui::Pos2, canvas_min: egui::Pos2, view: inkboard_core::View) -> Pt {
    let z = view.zoom.max(1e-6);
    Pt::new((f64::from(screen.x - canvas_min.x) - view.x) / z, (f64::from(screen.y - canvas_min.y) - view.y) / z)
}
