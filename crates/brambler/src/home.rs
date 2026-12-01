//! Home: a live console dashboard. Everything on it is real and moving —
//! vitals as sparklines, agents with activity bars, the top processes, and
//! an event feed of what just happened on the VM. Rules and labels, no boxes.

use std::time::Instant;

use bramble_proto::{AgentKind, AgentStatus};
use gpui_kit::*;

use crate::view::{alpha, human_bytes, icon, label, pip, uptime, ACCENT, AMBER, BG, FAINT, FG, GREEN, GLITCH, LINE, MONO, MUTED, PANEL, RED, SLATE};
use crate::Brambler;

pub const HIST: usize = 72;
const ROW: f32 = 30.0;

/// Vertical-bar sparkline, newest on the right.
fn spark(v: &std::collections::VecDeque<f32>, color: u32, h: f32) -> Div {
    let mut d = div().h(px(h)).flex().items_end().gap(px(1.));
    let pad = HIST.saturating_sub(v.len());
    for _ in 0..pad {
        d = d.child(div().flex_1().min_w_0().h(px(1.)).bg(rgb(LINE)));
    }
    let n = v.len();
    for (i, x) in v.iter().enumerate() {
        let f = x.clamp(0.0, 1.0);
        let a = 0.35 + 0.65 * (i as f32 / n.max(1) as f32); // older bars fade
        d = d.child(div().flex_1().min_w_0().h(px((f * h).max(1.0))).bg(alpha(color, a)));
    }
    d
}

fn tile(name: &str, big: String, sub: String, hist: &std::collections::VecDeque<f32>, color: u32, narrow: bool) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(div().flex().justify_between().gap(px(6.)).child(label(name, FAINT)).children((!narrow).then(|| div().min_w_0().truncate().text_size(px(10.)).text_color(rgb(FAINT)).child(sub))))
        .child(div().font_family(GLITCH).whitespace_nowrap().overflow_hidden().text_size(px(if narrow { 24. } else { 46. })).line_height(px(if narrow { 30. } else { 50. })).text_color(rgb(color)).child(big))
        .child(spark(hist, color, 56.))
}

pub fn rate(bps: u64) -> String {
    match bps {
        b if b >= 1 << 20 => format!("{:.1} MB/s", b as f64 / (1u64 << 20) as f64),
        b if b >= 1 << 10 => format!("{:.0} KB/s", b as f64 / 1024.0),
        b => format!("{b} B/s"),
    }
}

impl Brambler {
    /// Record something worth seeing in the feed.
    pub(crate) fn event(&mut self, color: u32, text: String) {
        let t = self.started.elapsed().as_secs_f32();
        self.events.push_front((t, color, text));
        self.events.truncate(60);
    }

    fn mini_btn(&self, id: &'static str, ic: &'static str, text: &'static str, run: impl Fn(&mut Self) + 'static, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(22.))
            .px(px(7.))
            .flex()
            .items_center()
            .gap(px(5.))
            .cursor_pointer()
            .border_1()
            .border_color(rgb(LINE))
            .hover(|d| d.border_color(rgb(ACCENT)).bg(alpha(ACCENT, 0.08)))
            .on_click(cx.listener(move |this, _, _, cx| {
                run(this);
                cx.notify();
            }))
            .child(icon(ic, 11., MUTED))
            .child(div().text_size(px(11.)).text_color(rgb(FG)).child(text))
    }

    pub(crate) fn home(&self, cx: &mut Context<Self>) -> Div {
        let t = self.started.elapsed().as_secs_f32();
        // half-screen and smaller: smaller type, two columns instead of three
        let narrow = self.win_w < 1100.0;
        let (word_px, word_w) = if narrow { (52.0, 310.0) } else { (96.0, 560.0) };
        let host = if self.server.is_empty() { self.host.clone() } else { self.server.clone() };

        // ── header: prompt with a live cursor, a scan line under it
        let blink = (t * 2.0) as u32 % 2 == 0;
        let up = self.machine.as_ref().map(|m| uptime(m.uptime_s)).unwrap_or_default();
        let (dot, link) = self.conn_line();
        let mut agents_v: Vec<_> = self.tmux.iter().filter(|t| t.agent.is_some()).collect();
        agents_v.sort_by_key(|t| (t.status != AgentStatus::NeedsYou, t.status != AgentStatus::Working, t.name.clone()));
        let need = agents_v.iter().filter(|t| t.status == AgentStatus::NeedsYou).count();
        let working = agents_v.iter().filter(|t| t.status == AgentStatus::Working).count();
        // a glitch burst every ~3 s: the colour ghosts jump apart for a moment
        let burst = (t % 3.1) < 0.18;
        let off = if burst { 6.0 } else { 2.0 };
        let word = |c: u32, dx: f32, a: f32| div().absolute().top_0().left(px(dx)).font_family(GLITCH).whitespace_nowrap().text_size(px(word_px)).line_height(px(word_px)).text_color(alpha(c, a)).child("BRAMBLE");
        let wordmark = div()
            .relative()
            .flex_none()
            .h(px(word_px))
            .w(px(word_w))
            .child(word(RED, -off, 0.55))
            .child(word(SLATE, off, 0.55))
            .child(word(FG, 0.0, 1.0));
        let header = div()
            .flex_none()
            .flex()
            .items_end()
            .justify_between()
            .child(wordmark)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .text_size(px(15.))
                            .child(div().text_color(rgb(ACCENT)).child(format!("herd@{host}")))
                            .child(div().text_color(rgb(FAINT)).child(":~$ watch"))
                            .child(div().ml(px(4.)).w(px(9.)).h(px(16.)).bg(if blink { rgb(ACCENT).into() } else { alpha(BG, 0.0) })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            .text_size(px(11.))
                            .child(div().flex().items_center().gap(px(6.)).child(pip(6., dot)).child(div().text_color(rgb(MUTED)).child(link)))
                            .child(div().text_color(rgb(FAINT)).child(format!("up {up}")))
                            .child(div().text_color(rgb(AMBER)).child(format!("{working} working")))
                            .child(div().px(px(5.)).bg(if need > 0 { rgb(RED).into() } else { alpha(BG, 0.0) }).text_color(rgb(if need > 0 { BG } else { FAINT })).child(format!("{need} need you"))),
                    ),
            );
        let sweep = (t / 3.2).fract();
        let scan = div().relative().h(px(1.)).bg(rgb(LINE)).child(div().absolute().top(px(-1.)).left(relative(sweep)).w(px(90.)).h(px(3.)).bg(alpha(ACCENT, 0.8)));

        // ── vitals: four live tiles
        let vitals = match &self.machine {
            Some(m) => {
                let mem = m.mem_used as f32 / m.mem_total.max(1) as f32;
                let (rx, tx) = self.net_rate.unwrap_or((0, 0));
                div()
                    .flex()
                    .gap(px(if narrow { 12. } else { 28. }))
                    .child(tile("cpu", format!("{:.0}%", m.cpu * 100.0), format!("{} cores", m.cores), &self.cpu_hist, if m.cpu > 0.9 { RED } else { ACCENT }, narrow))
                    .child(tile("memory", format!("{:.0}%", mem * 100.0), format!("{} / {}", human_bytes(m.mem_used), human_bytes(m.mem_total)), &self.mem_hist, if mem > 0.9 { RED } else { SLATE }, narrow))
                    .child(tile("network", rate(rx + tx), format!("in {}  out {}", rate(rx), rate(tx)), &self.net_hist, AMBER, narrow))
                    .child(tile("load", format!("{:.2}", m.load1), format!("{} procs", self.sys.procs.len()), &self.load_hist, MUTED, narrow))
            }
            None => div().h(px(76.)).flex().items_center().text_size(px(12.)).text_color(rgb(FAINT)).child("waiting for vitals..."),
        };

        // ── agents with a moving activity bar
        let mut agents = div().flex().flex_col();
        for (i, a) in agents_v.iter().enumerate() {
            let (c, st) = match a.status {
                AgentStatus::NeedsYou => (RED, "needs you"),
                AgentStatus::Working => (AMBER, "working"),
                AgentStatus::Idle => (GREEN, "idle"),
                AgentStatus::Unknown => (FAINT, "ready"),
            };
            let mut bar = div().flex().gap(px(2.));
            let head = ((t * 9.0) as usize + i * 3) % 14;
            for k in 0..14 {
                let lit = match a.status {
                    AgentStatus::Working => (k + 14 - head) % 14 < 4,
                    AgentStatus::NeedsYou => blink,
                    _ => false,
                };
                bar = bar.child(div().w(px(4.)).h(px(10.)).bg(if lit { rgb(c).into() } else { alpha(LINE, 1.0) }));
            }
            let kind = if a.agent == Some(AgentKind::Agy) { "agy" } else { "claude" };
            let name = a.name.clone();
            agents = agents.child(
                div()
                    .id(ElementId::Name(format!("ha{i}").into()))
                    .h(px(ROW))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(PANEL)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_tmux(&name);
                        cx.notify();
                    }))
                    .child(pip(6., c))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(rgb(FG)).child(format!("{} / {kind}", crate::side::pretty(a))))
                    .child(bar)
                    .child(div().w(px(66.)).flex_none().text_size(px(10.)).text_color(rgb(c)).child(st)),
            );
        }
        if agents_v.is_empty() {
            agents = agents.child(div().h(px(ROW)).flex().items_center().text_size(px(12.)).text_color(rgb(FAINT)).child("no agents. launch one ->"));
        }
        let launch = div()
            .flex()
            .gap(px(5.))
            .child(self.mini_btn("hl-claude", "bot", "claude", |t| t.new_session(Some(AgentKind::Claude)), cx))
            .child(self.mini_btn("hl-agy", "sparkles", "agy", |t| t.new_session(Some(AgentKind::Agy)), cx))
            .child(self.mini_btn("hl-team", "users", "team", |t| t.new_team(), cx));

        // ── top processes, live
        let mut top: Vec<_> = self.sys.procs.iter().collect();
        top.sort_by(|a, b| b.cpu.partial_cmp(&a.cpu).unwrap_or(std::cmp::Ordering::Equal));
        let mut procs = div().flex().flex_col();
        for p in top.iter().take(24) {
            let exe = p.command.split_whitespace().next().unwrap_or("").rsplit('/').next().unwrap_or("").to_string();
            let c = if p.cpu > 0.9 { RED } else if p.cpu > 0.3 { AMBER } else { MUTED };
            procs = procs.child(
                div()
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_size(px(11.))
                    .child(div().w(px(56.)).flex_none().text_color(rgb(FAINT)).child(p.pid.to_string()))
                    .child(div().flex_1().min_w_0().truncate().text_color(rgb(FG)).child(exe))
                    .child(div().w(px(40.)).flex_none().h(px(4.)).bg(rgb(LINE)).child(div().h_full().w(relative(p.cpu.clamp(0.0, 1.0))).bg(rgb(c))))
                    .child(div().w(px(36.)).flex_none().text_color(rgb(c)).child(format!("{:.0}%", p.cpu * 100.0))),
            );
        }
        if top.is_empty() {
            procs = procs.child(div().h(px(24.)).flex().items_center().text_size(px(11.)).text_color(rgb(FAINT)).child("sampling..."));
        }

        // ── event feed: newest first, older lines fade
        let mut feed = div().flex().flex_col();
        for (k, (at, c, text)) in self.events.iter().take(40).enumerate() {
            let a = (1.0 - k as f32 * 0.035).max(0.25);
            feed = feed.child(
                div()
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_size(px(11.))
                    .opacity(a)
                    .child(div().w(px(64.)).flex_none().text_color(rgb(FAINT)).child(format!("[{at:>7.1}]")))
                    .child(div().flex_1().min_w_0().truncate().text_color(rgb(*c)).child(text.clone())),
            );
        }

        // ── command bar
        let kind = if self.new_kind == AgentKind::Agy { "agy" } else { "claude" };
        let repo = self.repos.get(self.repo_pick).map(|r| r.name.clone()).unwrap_or_else(|| "~".into());
        let bar = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(12.))
            .min_h(px(38.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(if self.draft.is_empty() { rgb(LINE) } else { rgb(ACCENT) })
            .child(div().flex_none().text_size(px(13.)).font_weight(FontWeight::BOLD).text_color(rgb(ACCENT)).child(">"))
            .child(div().flex_1().min_w_0().text_size(px(13.)).text_color(rgb(FG)).child(gpui_kit::component::input::Textarea::new(&self.composer).appearance(false)))
            .child(
                div()
                    .id("kind")
                    .flex_none()
                    .px(px(6.))
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .border_1()
                    .border_color(rgb(LINE))
                    .hover(|d| d.border_color(rgb(ACCENT)))
                    .text_size(px(11.))
                    .text_color(rgb(MUTED))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.new_kind = if this.new_kind == AgentKind::Agy { AgentKind::Claude } else { AgentKind::Agy };
                        cx.notify();
                    }))
                    .child(format!("new task / {kind} in {repo}")),
            );

        let col = |name: &str, right: AnyElement, body: Div| -> Div {
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().flex_none().h(px(26.)).flex().items_center().justify_between().border_b_1().border_color(rgb(LINE)).child(label(name, MUTED)).child(right))
                .child(div().flex_1().min_h_0().overflow_hidden().child(body))
        };
        // oscilloscope: cpu above the centre line, network below, full width
        let n = self.cpu_hist.len().max(self.net_hist.len()).max(1);
        let mut scope_up = div().flex_1().flex().items_end().gap(px(1.));
        let mut scope_dn = div().flex_1().flex().items_start().gap(px(1.));
        for i in 0..HIST {
            let get = |q: &std::collections::VecDeque<f32>| -> f32 {
                let k = i as isize - (HIST as isize - q.len() as isize);
                if k >= 0 { q[k as usize] } else { 0.0 }
            };
            let (c, nv) = (get(&self.cpu_hist), get(&self.net_hist));
            let a = 0.3 + 0.7 * (i as f32 / HIST as f32);
            scope_up = scope_up.child(div().flex_1().h(relative(c.clamp(0.02, 1.0))).bg(alpha(ACCENT, a)));
            scope_dn = scope_dn.child(div().flex_1().h(relative(nv.clamp(0.02, 1.0))).bg(alpha(AMBER, a * 0.8)));
        }
        let _ = n;
        let scope = div()
            .flex_none()
            .h(px(96.))
            .flex()
            .flex_col()
            .child(div().flex().justify_between().child(label("cpu", ACCENT)).child(label("oscilloscope / 2 s per bar", FAINT)).child(label("net", AMBER)))
            .child(div().flex_1().flex().flex_col().child(scope_up).child(div().h(px(1.)).bg(rgb(LINE))).child(scope_dn));

        // CRT scanlines over the whole dashboard (no hitboxes: clicks pass through)
        let mut lines = div().absolute().top_0().left_0().size_full().flex().flex_col();
        for _ in 0..480 {
            lines = lines.child(div().h(px(2.)).flex_none()).child(div().h(px(1.)).flex_none().bg(alpha(0x000000, 0.18)));
        }

        div().size_full().relative().bg(rgb(BG)).overflow_hidden().child(
            div()
                .id("home")
                .size_full()
                .px(px(if narrow { 16. } else { 32. }))
                .py(px(if narrow { 12. } else { 20. }))
                .font_family(MONO)
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(header)
                .child(scan)
                .child(div().flex_none().child(vitals))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .gap(px(28.))
                        .child(col("agents", launch.into_any_element(), agents).flex_grow(1.4))
                        .children((!narrow).then(|| col("top processes", div().text_size(px(10.)).text_color(rgb(FAINT)).child("by cpu").into_any_element(), procs)))
                        .child(col("events", div().text_size(px(10.)).text_color(rgb(FAINT)).child("live").into_any_element(), feed)),
                )
                .child(scope)
                .child(div().flex_none().child(bar)),
        )
        .child(lines)
    }

    /// Repaint ~8 fps while home is on screen, so the dashboard moves.
    pub(crate) fn home_ticker(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(std::time::Duration::from_millis(125)).await;
            let alive = this
                .update(cx, |app, cx| {
                    if app.mode == crate::sys::Mode::Work && app.view == crate::View::Board && app.boot.is_none() {
                        cx.notify();
                    }
                })
                .is_ok();
            if !alive {
                break;
            }
        })
    }
}

#[allow(dead_code)]
fn _instant_used(_: Instant) {}
