//! Home plumbing: the event feed, the ticker. The screen itself is den.rs and projects.rs.

use gpui_kit::*;

use crate::Brambler;

pub const HIST: usize = 90;
/// Space the floating dock covers at the bottom.
pub(crate) const DOCK_ROOM: f32 = 12.0;

impl Brambler {
    /// Once a minute while Home is up: what each agent did lately, for the cards.
    pub(crate) fn ask_den_since(&mut self) {
        if self.conn == crate::Conn::Online && self.mode == crate::sys::Mode::Work && self.view == crate::View::Board && crate::activity::now_s() - (self.den_since_ts + 8 * 3600) > 45 {
            // rounded to the minute so the reply can be told apart from the "since you left" one
            self.den_since_ts = crate::activity::now_s() / 60 * 60 - 8 * 3600;
            self.send(bramble_proto::ClientMsg::Since { ts: self.den_since_ts });
        }
    }

    /// Record something worth seeing in the feed.
    pub(crate) fn event(&mut self, color: u32, text: String) {
        let t = self.started.elapsed().as_secs_f32();
        self.events.push_front((t, color, text));
        self.events.truncate(60);
    }

    /// Redraw at ~30 fps while Home is on screen (and ease the dials).
    pub(crate) fn home_ticker(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(std::time::Duration::from_millis(33)).await;
            let alive = this
                .update(cx, |app, cx| {
                    app.save_tick += 1;
                    app.vault_tick(cx);
                    if app.save_tick % 15 == 0 {
                        app.ask_chat();
                        cx.notify();
                    }
                    if app.save_tick >= 60 {
                        app.save_tick = 0;
                        app.save_layout();
                        app.prefetch_history();
                        app.stamp_seen();
                        app.web_poll();
                        app.ask_den_since();
                        app.ask_checkpoints();
                        app.ask_knife();
                        app.ask_mesh();
                    }
                    if app.paste_test.is_some() && app.conn == crate::Conn::Online && !app.tmux.is_empty() {
                        match app.view {
                            crate::View::Term(id) if app.tmux_name(id).as_deref() == Some("paste-test") => {
                                if let Some(p) = app.paste_test.take() {
                                    if let Some(list) = p.strip_prefix("drop:") {
                                        let paths: Vec<std::path::PathBuf> = list.split(',').map(Into::into).collect();
                                        app.drop_into(id, &paths);
                                    } else if let Ok(bytes) = std::fs::read(&p) {
                                        let img = gpui_kit::Image { format: gpui_kit::ImageFormat::Png, bytes, id: 1 };
                                        app.paste_image(id, &img);
                                    }
                                }
                            }
                            _ => app.open_tmux("paste-test"),
                        }
                    }
                    if app.replay_tick() {
                        cx.notify();
                    }
                    // good news fades by itself; errors stay until clicked
                    if app.notice.as_ref().map_or(false, |n| !n.0) && app.notice_at.elapsed().as_secs() >= 5 {
                        app.notice = None;
                        cx.notify();
                    }
                    // Home only needs 30 fps while something on it moves; otherwise once a second is plenty
                    if app.mode == crate::sys::Mode::Work && app.view == crate::View::Board && app.boot.is_none() {
                        let moving = app.running.is_some() || app.tmux.iter().any(|t| t.agent.is_some() && matches!(t.status, bramble_proto::AgentStatus::Working | bramble_proto::AgentStatus::NeedsYou));
                        if moving || app.save_tick % 30 == 0 {
                            cx.notify();
                        }
                    }
                })
                .is_ok();
            if !alive {
                break;
            }
        })
    }
}
