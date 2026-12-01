//! The workspace comes back: which sessions were open side by side, which one
//! had focus. Stored on the VM (PutState), so it survives restarts and
//! reconnects, and a new device starts from the last one used.

use bramble_proto::{AgentStatus, ClientMsg, TmuxSession};

use crate::Brambler;

const KEY: &str = "ws.layout";
const SHARED: &str = "ws.last";

/// The saved layout as JSON.
pub fn layout_json(panes: &[String], focus: Option<&str>) -> String {
    serde_json::json!({ "panes": panes, "focus": focus }).to_string()
}

/// Session names to reopen, and the one to focus, from saved JSON.
pub fn parse_layout(data: &str) -> Option<(Vec<String>, Option<String>)> {
    let v: serde_json::Value = serde_json::from_str(data).ok()?;
    let panes = v.get("panes")?.as_array()?.iter().filter_map(|p| p.as_str().map(String::from)).take(12).collect();
    Some((panes, v.get("focus").and_then(|f| f.as_str()).map(String::from)))
}

impl Brambler {
    pub(crate) fn ask_layout(&mut self) {
        if !self.restore_done {
            self.send(ClientMsg::GetState { key: KEY.into(), shared: false });
        }
    }

    pub(crate) fn on_state(&mut self, key: String, shared: bool, data: Option<String>) {
        if self.restore_done || !((key == KEY && !shared) || (key == SHARED && shared)) {
            return;
        }
        // the session list may not have arrived yet: look again when it does
        if self.tmux.is_empty() {
            self.deferred_state = Some((key, shared, data));
            return;
        }
        match data.as_deref().and_then(parse_layout) {
            Some((panes, focus)) => {
                let alive: Vec<String> = panes.into_iter().filter(|n| self.tmux.iter().any(|t| &t.name == n)).collect();
                if alive.is_empty() {
                    self.restore_done = true;
                    self.auto_open();
                    return;
                }
                self.restore_done = true;
                self.auto_opened = true;
                let focus = focus.filter(|f| alive.contains(f));
                for n in alive.iter().filter(|n| Some(*n) != focus.as_ref()) {
                    self.open_tmux(n);
                }
                if let Some(f) = focus {
                    self.open_tmux(&f);
                }
            }
            // nothing stored for this device: try the last layout from any device, then the default
            None if !shared => self.send(ClientMsg::GetState { key: SHARED.into(), shared: true }),
            None => {
                self.restore_done = true;
                self.auto_open();
            }
        }
    }

    /// On launch with nothing to restore: whatever needs you, else the first agent.
    pub(crate) fn auto_open(&mut self) {
        if self.auto_opened || self.view != crate::View::Board {
            return;
        }
        let mut v: Vec<&TmuxSession> = self.tmux.iter().filter(|t| t.agent.is_some()).collect();
        v.sort_by_key(|t| t.status != AgentStatus::NeedsYou);
        let mut names: Vec<String> = v.iter().take(4).map(|t| t.name.clone()).collect();
        if names.is_empty() {
            names.extend(self.tmux.first().map(|t| t.name.clone()));
        }
        if !names.is_empty() {
            self.auto_opened = true;
            for n in names {
                self.open_tmux(&n);
            }
        }
    }

    /// Called about every two seconds: store the layout when it changed.
    pub(crate) fn save_layout(&mut self) {
        if !self.restore_done || self.conn != crate::Conn::Online {
            return;
        }
        let panes: Vec<String> = self.panes.iter().filter_map(|id| self.tmux_name(*id)).collect();
        if panes.is_empty() {
            return;
        }
        let focus = match self.view {
            crate::View::Term(id) => self.tmux_name(id),
            _ => None,
        };
        let json = layout_json(&panes, focus.as_deref());
        if json != self.last_layout {
            self.send(ClientMsg::PutState { key: KEY.into(), data: json.clone(), shared: false });
            self.send(ClientMsg::PutState { key: SHARED.into(), data: json.clone(), shared: true });
            self.last_layout = json;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{layout_json, parse_layout};

    #[test]
    fn layout_roundtrip() {
        let j = layout_json(&["a-claude".into(), "a-sh".into()], Some("a-sh"));
        assert_eq!(parse_layout(&j), Some((vec!["a-claude".to_string(), "a-sh".to_string()], Some("a-sh".to_string()))));
        assert_eq!(parse_layout("not json"), None);
        assert_eq!(parse_layout("{\"panes\":[]}"), Some((vec![], None)));
    }
}
