//! Home plumbing: the event feed the Den tells its story from, the 30 fps ticker, and the drawing helpers the
//! Territory (den.rs) paints with. The screen itself is den.rs.

use gpui_kit::*;

use crate::Brambler;

pub const HIST: usize = 90;
/// Space the floating dock covers at the bottom.
pub(crate) const DOCK_ROOM: f32 = 12.0;

pub(crate) 
fn at(c: Point<Pixels>, r: f32, a: f32) -> Point<Pixels> {
    point(c.x + px(r * a.cos()), c.y + px(r * a.sin()))
}

/// A smooth arc (angles in radians, clockwise from 3 o'clock).
pub(crate) fn arc(window: &mut Window, c: Point<Pixels>, r: f32, a0: f32, a1: f32, width: f32, color: Hsla) {
    if (a1 - a0).abs() < 0.002 {
        return;
    }
    let steps = (((a1 - a0).abs() * r / 4.0) as usize).clamp(2, 180);
    let mut p = PathBuilder::stroke(px(width));
    p.move_to(at(c, r, a0));
    for i in 1..=steps {
        p.line_to(at(c, r, a0 + (a1 - a0) * i as f32 / steps as f32));
    }
    if let Ok(path) = p.build() {
        window.paint_path(path, color);
    }
}

pub(crate) fn tick(window: &mut Window, c: Point<Pixels>, r0: f32, r1: f32, a: f32, width: f32, color: Hsla) {
    let mut p = PathBuilder::stroke(px(width));
    p.move_to(at(c, r0, a));
    p.line_to(at(c, r1, a));
    if let Ok(path) = p.build() {
        window.paint_path(path, color);
    }
}

pub(crate) fn disc(window: &mut Window, c: Point<Pixels>, r: f32, color: Hsla) {
    window.paint_quad(fill(Bounds::new(point(c.x - px(r), c.y - px(r)), size(px(r * 2.0), px(r * 2.0))), color).corner_radii(px(r)));
}

/// One sentence about what an agent did: "ran 12 turns, changed 4 files, spent $3.20".
pub(crate) fn story_line(turns: u32, files: u32, usd: f64) -> String {
    let mut parts = vec![];
    if turns > 0 {
        parts.push(format!("ran {turns} turn{}", if turns == 1 { "" } else { "s" }));
    }
    if files > 0 {
        parts.push(format!("changed {files} file{}", if files == 1 { "" } else { "s" }));
    }
    if usd >= 0.01 {
        parts.push(format!("spent ${usd:.2}"));
    }
    parts.join(", ")
}

pub fn rate(bps: u64) -> String {
    match bps {
        b if b >= 1 << 20 => format!("{:.1} MB/s", b as f64 / (1u64 << 20) as f64),
        b if b >= 1 << 10 => format!("{:.0} KB/s", b as f64 / 1024.0),
        b => format!("{b} B/s"),
    }
}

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
                    if app.welcome_due && app.boot.is_none() && app.conn == crate::Conn::Online {
                        app.welcome_due = false;
                        app.welcome = Some(crate::welcome::Welcome::new());
                    }
                    if app.welcome.is_some() {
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
