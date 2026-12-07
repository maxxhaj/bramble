//! Home: the machine, alive. A wolf core inside turning rings, CPU and memory
//! dials either side, a flowing pulse graph, and the agents. Every number and
//! every movement comes from the VM; values ease instead of jumping.

use std::collections::VecDeque;
use std::f32::consts::{PI, TAU};

use bramble_proto::{AgentKind, AgentStatus};
use gpui_kit::*;

use crate::sys::Mode;
use crate::view::{keycap, STEEL, alpha, human_bytes, icon, uptime, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MONO, MUTED, PANEL, PANEL_HI, RED, SLATE, TOPBAR, UI};
use crate::Brambler;

pub const HIST: usize = 90;
const PAD: f32 = 14.0;
const GAP: f32 = 10.0;
/// Space the floating dock covers at the bottom.
pub(crate) const DOCK_ROOM: f32 = 12.0;

/// Displayed values chase the real ones, so dials sweep instead of snapping.
#[derive(Default)]
pub struct Anim {
    pub cpu: f32,
    pub mem: f32,
    pub disk: f32,
    pub load: f32,
}

impl Anim {
    pub fn ease(&mut self, cpu: f32, mem: f32, disk: f32, load: f32) {
        for (v, t) in [(&mut self.cpu, cpu), (&mut self.mem, mem), (&mut self.disk, disk), (&mut self.load, load)] {
            *v += (t - *v) * 0.09;
        }
    }
}

fn at(c: Point<Pixels>, r: f32, a: f32) -> Point<Pixels> {
    point(c.x + px(r * a.cos()), c.y + px(r * a.sin()))
}

/// A smooth arc (angles in radians, clockwise from 3 o'clock).
fn arc(window: &mut Window, c: Point<Pixels>, r: f32, a0: f32, a1: f32, width: f32, color: Hsla) {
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

fn tick(window: &mut Window, c: Point<Pixels>, r0: f32, r1: f32, a: f32, width: f32, color: Hsla) {
    let mut p = PathBuilder::stroke(px(width));
    p.move_to(at(c, r0, a));
    p.line_to(at(c, r1, a));
    if let Ok(path) = p.build() {
        window.paint_path(path, color);
    }
}

fn disc(window: &mut Window, c: Point<Pixels>, r: f32, color: Hsla) {
    window.paint_quad(fill(Bounds::new(point(c.x - px(r), c.y - px(r)), size(px(r * 2.0), px(r * 2.0))), color).corner_radii(px(r)));
}

/// A 270° gauge with a soft glow and a bead at the value.
fn dial(size_px: f32, value: f32, color: u32, big: String, name: &'static str, sub: String) -> Div {
    let v = value.clamp(0.0, 1.0);
    let paint = move |b: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
        let c = b.center();
        let r = size_px / 2.0 - 12.0;
        let (start, sweep) = (PI * 0.75, PI * 1.5);
        for i in 0..=45 {
            let a = start + sweep * i as f32 / 45.0;
            let lit = i as f32 / 45.0 <= v;
            tick(window, c, r + 7.0, r + if i % 5 == 0 { 12.0 } else { 10.0 }, a, 1.0, if lit { alpha(color, 0.8) } else { alpha(FAINT, 0.45) });
        }
        arc(window, c, r, start, start + sweep, 5.0, alpha(LINE, 1.0));
        let end = start + sweep * v;
        arc(window, c, r, start, end, 13.0, alpha(color, 0.12));
        arc(window, c, r, start, end, 5.0, alpha(color, 1.0));
        disc(window, at(c, r, end), 7.0, alpha(color, 0.22));
        disc(window, at(c, r, end), 3.2, alpha(FG, 1.0));
    };
    div()
        .relative()
        .flex_none()
        .size(px(size_px))
        .child(canvas(|_, _, _| {}, paint).absolute().size_full())
        .child(
            div()
                .absolute()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .child(div().text_size(px(size_px * 0.17)).font_weight(FontWeight::LIGHT).text_color(rgb(FG)).child(big))
                .child(div().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color)).child(name))
                .child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child(sub)),
        )
}

/// The core: the wolf in turning rings; the outer arc is the load on the pack.
fn core(size_px: f32, t: f32, load: f32, mood: u32) -> Div {
    let paint = move |b: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
        let c = b.center();
        let r = size_px / 2.0 - 4.0;
        let breath = 0.5 + 0.5 * (t * 1.4).sin();
        for k in 0..4 {
            disc(window, c, r * (0.74 - k as f32 * 0.11) + breath * 4.0, alpha(mood, 0.014 + k as f32 * 0.004));
        }
        // slow outer ticks, a counter-turning dashed ring, two sweeping arcs
        for i in 0..72 {
            let a = TAU * i as f32 / 72.0 + t * 0.05;
            tick(window, c, r - if i % 6 == 0 { 9.0 } else { 5.0 }, r, a, 1.0, alpha(FAINT, if i % 6 == 0 { 0.8 } else { 0.4 }));
        }
        for i in 0..24 {
            let a = TAU * i as f32 / 24.0 - t * 0.18;
            arc(window, c, r - 18.0, a, a + TAU / 48.0, 1.5, alpha(mood, 0.35));
        }
        let spin = t * 0.45;
        arc(window, c, r - 28.0, spin, spin + 1.5, 2.5, alpha(mood, 0.9));
        arc(window, c, r - 28.0, spin + PI, spin + PI + 0.7, 2.5, alpha(mood, 0.45));
        arc(window, c, r - 28.0, 0.0, TAU, 1.0, alpha(LINE, 1.0));
        let top = -PI / 2.0;
        arc(window, c, r - 11.0, top, top + TAU * load.clamp(0.0, 1.0), 3.0, alpha(mood, 0.85));
        // two embers orbiting
        for (speed, phase, rr) in [(0.8f32, 0.0f32, r - 18.0), (-0.5, 2.4, r - 40.0)] {
            let a = t * speed + phase;
            disc(window, at(c, rr, a), 5.0, alpha(mood, 0.18));
            disc(window, at(c, rr, a), 2.0, alpha(mood, 0.95));
        }
    };
    let glyph = size_px * 0.46;
    div()
        .relative()
        .flex_none()
        .size(px(size_px))
        .child(canvas(|_, _, _| {}, paint).absolute().size_full())
        .child(div().absolute().size_full().flex().items_center().justify_center().child(svg().path("brand/ico/wolf-howl.svg").size(px(glyph)).text_color(rgb(FG))))
}

/// A flowing area graph: it slides left continuously between samples.
fn pulse(cpu: Vec<f32>, net: Vec<f32>, slide: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b: Bounds<Pixels>, _, window: &mut Window, _: &mut App| {
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
            window.with_content_mask(Some(ContentMask { bounds: b }), |window| {
                for k in 1..4 {
                    let y = b.origin.y + px(h * k as f32 / 4.0);
                    window.paint_quad(fill(Bounds::new(point(b.origin.x, y), size(b.size.width, px(1.))), alpha(LINE, 0.5)));
                }
                let step = w / (HIST - 2) as f32;
                for (data, color) in [(&net, AMBER), (&cpu, STEEL)] {
                    if data.len() < 2 {
                        continue;
                    }
                    let n = data.len();
                    let pts: Vec<Point<Pixels>> = data
                        .iter()
                        .enumerate()
                        .map(|(i, v)| {
                            let x = w - ((n - 1 - i) as f32 + slide - 1.0) * step;
                            point(b.origin.x + px(x), b.origin.y + px(h - 3.0 - v.clamp(0.0, 1.0) * (h - 10.0)))
                        })
                        .collect();
                    let curve = |p: &mut PathBuilder| {
                        for i in 1..pts.len() {
                            let mid = point((pts[i - 1].x + pts[i].x) / 2.0, (pts[i - 1].y + pts[i].y) / 2.0);
                            p.curve_to(mid, pts[i - 1]);
                        }
                        p.line_to(pts[pts.len() - 1]);
                    };
                    let floor = b.origin.y + px(h);
                    let mut area = PathBuilder::fill();
                    area.move_to(point(pts[0].x, floor));
                    area.line_to(pts[0]);
                    curve(&mut area);
                    area.line_to(point(pts[pts.len() - 1].x, floor));
                    area.close();
                    if let Ok(path) = area.build() {
                        window.paint_path(path, alpha(color, 0.10));
                    }
                    let mut line = PathBuilder::stroke(px(1.6));
                    line.move_to(pts[0]);
                    curve(&mut line);
                    if let Ok(path) = line.build() {
                        window.paint_path(path, alpha(color, 0.95));
                    }
                }
            });
        },
    )
    .size_full()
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

/// A quiet framed block; the layout decides how big it is.
fn panel() -> Div {
    div().flex().flex_col().gap(px(4.)).p(px(12.)).rounded(px(10.)).bg(alpha(PANEL, 0.82)).border_1().border_color(rgb(LINE)).overflow_hidden()
}

fn heading(text: &'static str) -> Div {
    div().text_size(px(10.5)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(FAINT)).child(text)
}

fn stat(name: &'static str, value: String, sub: String) -> Div {
    div()
        .flex_1()
        .min_w(px(78.))
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(heading(name))
        .child(div().text_size(px(16.)).font_weight(FontWeight::LIGHT).text_color(rgb(FG)).whitespace_nowrap().child(value))
        .child(div().truncate().text_size(px(10.5)).text_color(rgb(FAINT)).child(sub))
}

impl Brambler {
    /// Record something worth seeing in the feed.
    pub(crate) fn event(&mut self, color: u32, text: String) {
        let t = self.started.elapsed().as_secs_f32();
        self.events.push_front((t, color, text));
        self.events.truncate(60);
    }

    pub(crate) fn home(&self, cx: &mut Context<Self>) -> Div {
        if !self.home_vitals {
            return self.den(cx);
        }
        let t = self.started.elapsed().as_secs_f32();
        // wide: three columns that fill the window; otherwise one scrolling stack
        let avail = self.win_h - TOPBAR - 12.0 - DOCK_ROOM;
        // the workspace list may take the left; Home then drops its own project panel
        let docked = self.side_w() > 0.0;
        let w = self.win_w - self.side_w();
        let wide = w >= if docked { 860.0 } else { 1120.0 } && avail >= 560.0;
        let side_w = (w * 0.24).clamp(250.0, 380.0);
        let center_w = if wide { w - 2.0 * PAD - (if docked { 1.0 } else { 2.0 }) * side_w - (if docked { 1.0 } else { 2.0 }) * GAP } else { w - 2.0 * PAD };
        let host = if self.server.is_empty() { self.host.clone() } else { self.server.clone() };

        let mut agents: Vec<_> = self.tmux.iter().filter(|t| t.agent.is_some()).collect();
        agents.sort_by_key(|t| (t.status != AgentStatus::NeedsYou, t.status != AgentStatus::Working, t.name.clone()));
        let need = agents.iter().filter(|t| t.status == AgentStatus::NeedsYou).count();
        let working = agents.iter().filter(|t| t.status == AgentStatus::Working).count();
        let mood = if need > 0 { RED } else if working > 0 { AMBER } else { STEEL };
        let state = match (&self.conn, need, working) {
            (crate::Conn::Online, n, _) if n > 0 => format!("{n} agent{} waiting on you", if n == 1 { "" } else { "s" }),
            (crate::Conn::Online, _, w) if w > 0 => format!("{w} agent{} hunting", if w == 1 { "" } else { "s" }),
            (crate::Conn::Online, ..) => "the pack is resting".to_string(),
            _ => self.conn_line().1,
        };

        let m = self.machine.as_ref();
        let a = &self.anim;
        let (dial_size, core_size) = if wide {
            let core = (avail * 0.34).clamp(190.0, 300.0);
            (((center_w - core - 24.0) / 2.0).clamp(110.0, core * 0.68), core)
        } else {
            (((center_w - 18.0) / 2.0).min(180.0), 220.0)
        };
        let cpu_gauge = dial(dial_size, a.cpu, if a.cpu > 0.9 { RED } else { STEEL }, format!("{:.0}%", a.cpu * 100.0), "CPU", m.map_or("no data".into(), |m| format!("{} cores", m.cores)));
        let mem_gauge = dial(dial_size, a.mem, if a.mem > 0.9 { RED } else { SLATE }, format!("{:.0}%", a.mem * 100.0), "MEMORY", m.map_or("no data".into(), |m| format!("{} of {}", human_bytes(m.mem_used), human_bytes(m.mem_total))));
        let to_procs = |id: &'static str, gauge: Div| -> Div {
            div().child(div().id(id).rounded_full().cursor_pointer().hover(|d| d.bg(alpha(ACCENT, 0.04))).child(gauge))
        };
        let cpu_dial = div().child(to_procs("d-cpu", cpu_gauge).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
            this.set_mode(Mode::Procs);
            this.sys.sort = Some(crate::sys::SortBy::Cpu);
            cx.notify();
        })));
        let mem_dial = div().child(to_procs("d-mem", mem_gauge).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
            this.set_mode(Mode::Procs);
            this.sys.sort = Some(crate::sys::SortBy::Mem);
            cx.notify();
        })));
        let heart = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .child(core(core_size, t, a.load, mood))
            .child(div().text_size(px(22.)).font_weight(FontWeight::LIGHT).text_color(rgb(FG)).child(host.clone()))
            .child(div().text_size(px(12.)).text_color(rgb(if need > 0 { RED } else { MUTED })).child(state));

        // ── left and right wings
        let mut top: Vec<_> = self.sys.procs.iter().collect();
        top.sort_by(|a, b| b.cpu.partial_cmp(&a.cpu).unwrap_or(std::cmp::Ordering::Equal));
        let mut procs = panel().child(heading("BUSIEST PROCESSES"));
        for p in top.iter().take(4) {
            let pid = p.pid;
            let exe = p.command.split_whitespace().next().unwrap_or("").rsplit('/').next().unwrap_or("").to_string();
            procs = procs.child(
                div()
                    .id(ElementId::Name(format!("top{pid}").into()))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(PANEL_HI)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_mode(Mode::Procs);
                        this.sys.proc_sel = Some(pid);
                        cx.notify();
                    }))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .font_family(MONO)
                    .text_size(px(11.))
                    .child(div().flex_1().min_w_0().truncate().text_color(rgb(MUTED)).child(exe))
                    .child(div().w(px(52.)).h(px(3.)).rounded_full().bg(rgb(LINE)).child(div().h_full().rounded_full().w(relative(p.cpu.clamp(0.0, 1.0))).bg(rgb(STEEL))))
                    .child(div().w(px(36.)).flex().justify_end().text_color(rgb(FAINT)).child(format!("{:.0}%", p.cpu * 100.0))),
            );
        }
        // the night, told: what each agent did while you were away, then live events
        let mut feed = panel().gap(px(8.)).child(heading("THE NIGHT"));
        let mut told = 0usize;
        if let Some((_, items)) = &self.act.since {
            for (k, it) in items.iter().filter(|i| i.turns > 0 || i.files > 0).take(4).enumerate() {
                let color = match it.state {
                    AgentStatus::NeedsYou => RED,
                    AgentStatus::Working => AMBER,
                    _ => GREEN,
                };
                let what = story_line(it.turns, it.files, it.usd);
                let ask: String = it.last_prompt.chars().take(64).collect();
                feed = feed.child(
                    div()
                        .id(ElementId::Name(format!("night{k}").into()))
                        .flex()
                        .gap(px(10.))
                        .child(div().mt(px(5.)).size(px(7.)).flex_none().rounded_full().bg(rgb(color)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(div().truncate().text_size(px(13.5)).text_color(rgb(FG)).child(format!("{} {what}", it.tmux)))
                                .children((!ask.is_empty()).then(|| div().truncate().text_size(px(11.5)).text_color(rgb(FAINT)).child(format!("asked: {ask}")))),
                        )
                        .with_animation(crate::fx::id("night", items.len() as u32 * 10 + k as u32), crate::fx::ms(380 + 110 * k as u64, crate::fx::out_quint), |el, e| el.opacity(e).ml(px((1.0 - e) * 18.0))),
                );
                told += 1;
            }
        }
        for (k, (when, color, text)) in self.events.iter().take(if told > 0 { 2 } else { 4 }).enumerate() {
            let ago = (t - when).max(0.0) as u64;
            let ago = if ago < 60 { format!("{ago}s") } else { format!("{}m", ago / 60) };
            feed = feed.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_size(px(12.))
                    .opacity(1.0 - k as f32 * 0.18)
                    .child(div().size(px(5.)).flex_none().rounded_full().bg(rgb(*color)))
                    .child(div().flex_1().min_w_0().truncate().text_color(rgb(MUTED)).child(text.clone()))
                    .child(div().flex_none().text_color(rgb(FAINT)).child(ago)),
            );
        }
        // ── numbers strip
        let (rx, tx) = self.net_rate.unwrap_or((0, 0));
        let strip = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .gap(px(12.))
            .py(px(8.))
            .border_t_1()
            .border_b_1()
            .border_color(rgb(LINE))
            .child(stat("DOWN", rate(rx), "network in".into()))
            .child(stat("UP", rate(tx), "network out".into()))
            .child(stat("LOAD", m.map_or("-".into(), |m| format!("{:.2}", m.load1)), m.map_or(String::new(), |m| format!("of {} cores", m.cores))))
            .child(stat("DISK", format!("{:.0}%", a.disk * 100.0), m.map_or(String::new(), |m| format!("{} of {}", human_bytes(m.disk_used), human_bytes(m.disk_total)))))
            .child(stat("UPTIME", m.map_or("-".into(), |m| uptime(m.uptime_s)), format!("{} ports open", self.ports.len())));

        // ── pulse
        let slide = self.sampled.map_or(1.0, |s| (s.elapsed().as_secs_f32() / 2.0).min(1.0));
        let series = |q: &VecDeque<f32>| q.iter().copied().collect::<Vec<_>>();
        let graph = panel()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(heading("PULSE"))
                    .child(div().flex().items_center().gap(px(5.)).text_size(px(10.5)).text_color(rgb(MUTED)).child(div().w(px(10.)).h(px(2.)).bg(rgb(STEEL))).child("cpu"))
                    .child(div().flex().items_center().gap(px(5.)).text_size(px(10.5)).text_color(rgb(MUTED)).child(div().w(px(10.)).h(px(2.)).bg(rgb(AMBER))).child("network")),
            )
            .child(div().flex_1().min_h(px(48.)).child(pulse(series(&self.cpu_hist), series(&self.net_hist), slide)));

        // ── the pack
        let cols = ((center_w + 8.0) / 208.0).floor().max(1.0);
        let cell = ((center_w - (cols - 1.0) * 8.0) / cols).floor();
        let mut pack = div().id("h-pack").flex().flex_none().flex_wrap().gap(px(8.)).max_h(px(3.0 * 52.0 + 2.0 * 8.0)).overflow_y_scroll();
        for (i, ag) in agents.iter().enumerate() {
            let (c, st) = match ag.status {
                AgentStatus::NeedsYou => (RED, "needs you"),
                AgentStatus::Working => (AMBER, "working"),
                AgentStatus::Idle => (GREEN, "idle"),
                AgentStatus::Unknown => (FAINT, "ready"),
            };
            let live = matches!(ag.status, AgentStatus::Working | AgentStatus::NeedsYou);
            let glow = if live { 0.35 + 0.65 * (0.5 + 0.5 * (t * 3.0 + i as f32).sin()) } else { 1.0 };
            let kind = if ag.agent == Some(AgentKind::Agy) { "agy" } else { "Claude Code" };
            let name = ag.name.clone();
            pack = pack.child(
                div()
                    .id(ElementId::Name(format!("ha{i}").into()))
                    .relative()
                    .flex_none()
                    .w(px(cell))
                    .h(px(52.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .rounded(px(10.))
                    .overflow_hidden()
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(if ag.status == AgentStatus::NeedsYou { alpha(RED, 0.8) } else { alpha(LINE, 1.0) })
                    .cursor_pointer()
                    .hover(|d| d.border_color(rgb(ACCENT)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_tmux(&name);
                        cx.notify();
                    }))
                    .child(div().size(px(9.)).flex_none().rounded_full().bg(alpha(c, glow)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().text_size(px(13.)).text_color(rgb(FG)).child(crate::side::pretty(ag)))
                            .child(div().text_size(px(11.)).text_color(rgb(c)).child(format!("{st}  ·  {kind}"))),
                    ),
            );
        }
        pack = pack.child(
            div()
                .id("ha-new")
                .flex_none()
                .w(px(cell))
                .h(px(52.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .rounded(px(10.))
                .border_1()
                .border_dashed()
                .border_color(rgb(LINE))
                .cursor_pointer()
                .hover(|d| d.border_color(rgb(ACCENT)))
                .text_size(px(12.))
                .text_color(rgb(MUTED))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open_launcher(crate::launch::Who::Solo(Some(AgentKind::Claude)), None);
                    cx.notify();
                }))
                .child(icon("plus", 13., STEEL))
                .child("New"),
        );

        // ── ask for work
        let kind = if self.new_kind == AgentKind::Agy { "agy" } else { "Claude" };
        let repo = self.repos.get(self.repo_pick).map(|r| r.name.clone()).unwrap_or_else(|| "~".into());
        let chip = |id: &'static str, text: String| {
            div().id(id).flex_none().h(px(24.)).px(px(8.)).flex().items_center().rounded(px(6.)).bg(rgb(BG)).cursor_pointer().hover(|d| d.bg(rgb(LINE))).text_size(px(11.)).text_color(rgb(MUTED)).child(text)
        };
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .pl(px(12.))
            .pr(px(8.))
            .min_h(px(42.))
            .rounded(px(10.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(if self.draft.is_empty() { alpha(LINE, 1.0) } else { alpha(ACCENT, 0.8) })
            .child(svg().path("brand/ico/direwolf.svg").size(px(18.)).flex_none().text_color(rgb(STEEL)))
            .child(div().flex_1().min_w_0().text_size(px(13.)).text_color(rgb(FG)).child(gpui_kit::component::input::Textarea::new(&self.composer).appearance(false)))
            .child(chip("k-kind", kind.to_string()).on_click(cx.listener(|this, _, _, cx| {
                this.new_kind = if this.new_kind == AgentKind::Agy { AgentKind::Claude } else { AgentKind::Agy };
                cx.notify();
            })))
            .child(chip("k-repo", format!("in {repo}")).on_click(cx.listener(|this, _, _, cx| {
                this.repo_pick = (this.repo_pick + 1) % this.repos.len().max(1);
                cx.notify();
            })));

        // ── tools: projects, ports, a command console
        let card = |title: &'static str, note: String| -> Div {
            panel()
                .gap(px(6.))
                .child(div().flex().flex_none().justify_between().gap(px(8.)).child(heading(title)).child(div().min_w_0().truncate().text_size(px(10.)).text_color(rgb(FAINT)).child(note)))
        };
        let small = |id: String, ic: &'static str, on: bool| -> Stateful<Div> {
            div()
                .id(ElementId::Name(id.into()))
                .size(px(22.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .cursor_pointer()
                .bg(if on { alpha(GREEN, 0.18) } else { alpha(BG, 0.0) })
                .hover(|d| d.bg(rgb(LINE)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(icon(ic, 13.5, if on { GREEN } else { MUTED }))
        };

        let mut projects = div().id("h-projects").flex_1().min_h_0().overflow_y_scroll().flex().flex_col();
        for (i, r) in self.repos.iter().enumerate() {
            let on = i == self.repo_pick;
            let mut state = String::new();
            if r.dirty > 0 {
                state.push_str(&format!("{} changed ", r.dirty));
            }
            if r.ahead > 0 {
                state.push_str(&format!("↑{} ", r.ahead));
            }
            if r.behind > 0 {
                state.push_str(&format!("↓{}", r.behind));
            }
            projects = projects.child(
                div()
                    .id(ElementId::Name(format!("hp{i}").into()))
                    .flex_none()
                    .h(px(34.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .bg(if on { alpha(ACCENT, 0.12) } else { alpha(BG, 0.0) })
                    .hover(|d| d.bg(rgb(PANEL_HI)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.repo_pick = i;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().text_size(px(11.5)).text_color(rgb(if on { FG } else { MUTED })).child(r.name.clone()))
                            .child(div().truncate().text_size(px(9.5)).text_color(rgb(if r.dirty > 0 { AMBER } else { FAINT })).child(format!("{}  {state}", r.branch))),
                    )
                    .child(small(format!("pc{i}"), "bot", false).on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.repo_pick = i;
                        this.new_session(Some(AgentKind::Claude));
                        cx.notify();
                    })))
                    .child(small(format!("ps{i}"), "terminal", false).on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.repo_pick = i;
                        this.new_session(None);
                        cx.notify();
                    })))
                    .child(small(format!("pl{i}"), "arrow-down", false).on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.git_pull(i);
                        cx.notify();
                    }))),
            );
        }
        let projects = card("PROJECTS", format!("{}  ·  claude / shell / pull", self.repos.len())).child(projects);

        let mut ports = div().id("h-ports").flex_1().min_h_0().overflow_y_scroll().flex().flex_col();
        let mut open: Vec<_> = self.ports.iter().filter(|p| p.port != 22 && p.port != 53).collect();
        open.sort_by_key(|p| p.port);
        for p in &open {
            let port = p.port;
            let local = self.tunnels.get(&port).map(|t| t.1);
            ports = ports.child(
                div()
                    .flex_none()
                    .h(px(34.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().w(px(52.)).flex_none().text_size(px(11.5)).text_color(rgb(FG)).child(format!(":{port}")))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().text_size(px(11.)).text_color(rgb(MUTED)).child(p.process.clone()))
                            .child(div().truncate().text_size(px(9.5)).text_color(rgb(if local.is_some() { GREEN } else { FAINT })).child(local.map_or_else(|| p.cwd.replace("/home/herd", "~"), |l| format!("on this Mac at localhost:{l}")))),
                    )
                    .child(small(format!("view{port}"), "globe", false).on_click(cx.listener(move |this, _, _, cx| {
                        this.preview_port(port, String::new(), cx);
                        cx.notify();
                    })))
                    .child(small(format!("port{port}"), if local.is_some() { "x" } else { "external-link" }, local.is_some()).on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_tunnel(port, cx);
                        cx.notify();
                    }))),
            );
        }
        if open.is_empty() {
            ports = ports.child(div().p(px(6.)).text_size(px(11.)).text_color(rgb(FAINT)).child("nothing is listening on the VM"));
        }
        let ports = card("PORTS", "preview here / open in your browser".into()).child(ports);

        let mut out = div().id("h-out").flex_1().min_h_0().overflow_hidden().rounded(px(6.)).bg(alpha(0x000000, 0.35)).p(px(8.)).flex().flex_col().justify_end().font_family(MONO).text_size(px(10.5));
        if self.run_out.is_empty() {
            let hint = if self.running.is_some() { "running..." } else if self.run_title.is_empty() { "output appears here" } else { "(no output)" };
            out = out.child(div().text_color(rgb(FAINT)).child(hint));
        }
        let ports_h = (avail * 0.40).clamp(180.0, 320.0);
        let console_rows = if wide { ((avail - ports_h - GAP - 140.0) / 15.0).max(4.0) as usize } else { 6 };
        let skip = self.run_out.len().saturating_sub(console_rows);
        for row in self.run_out.iter().skip(skip) {
            out = out.child(div().flex_none().h(px(15.)).whitespace_nowrap().text_color(rgb(MUTED)).child(row.text()));
        }
        let mut chips = div().flex().flex_wrap().gap(px(5.));
        for (i, (label, cmd)) in [("status", "git status -sb"), ("log", "git log --oneline -8"), ("disk", "df -h /"), ("memory", "free -h")].into_iter().enumerate() {
            chips = chips.child(
                div()
                    .id(ElementId::Name(format!("chip{i}").into()))
                    .px(px(6.))
                    .h(px(19.))
                    .flex()
                    .items_center()
                    .rounded(px(5.))
                    .bg(rgb(PANEL_HI))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(LINE)))
                    .text_size(px(9.5))
                    .text_color(rgb(MUTED))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.run_command(cmd.to_string());
                        cx.notify();
                    }))
                    .child(label),
            );
        }
        let repo_name = self.repos.get(self.repo_pick).map(|r| r.name.clone()).unwrap_or_else(|| "~".into());
        let mut console = card("RUN ON THE VM", format!("in {repo_name}"))
            .child(chips)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .bg(rgb(BG))
                    .border_1()
                    .border_color(rgb(LINE))
                    .child(div().text_size(px(11.)).text_color(rgb(STEEL)).child("$"))
                    .child(div().flex_1().min_w_0().text_size(px(11.)).child(gpui_kit::component::input::Input::new(&self.runner).appearance(false))),
            )
            .child(out);
        if self.running.is_some() {
            console = console.child(div().id("run-stop").cursor_pointer().text_size(px(10.)).text_color(rgb(RED)).on_click(cx.listener(|this, _, _, cx| {
                this.stop_command();
                cx.notify();
            })).child("stop"));
        }
        // ── the layout
        let dials = |left: Div, mid: Div, right: Div| div().flex().flex_none().items_center().justify_between().child(left).child(mid).child(right);
        let body = if wide {
            let column = || div().flex().flex_col().gap(px(GAP)).h_full().min_h_0();
            // with the workspace list docked, Home skips its own project list and left column
            let (left, extra) = if docked {
                (None, Some(procs.flex_none()))
            } else {
                (Some(column().w(px(side_w)).flex_none().child(projects.flex_1().min_h_0()).child(procs.flex_none())), None)
            };
            let center = column()
                .flex_1()
                .min_w_0()
                .child(dials(cpu_dial, heart, mem_dial))
                .child(strip)
                .child(feed.flex_none())
                .child(pack)
                .child(bar)
                .child(graph.flex_1().min_h_0());
            let right = column().w(px(side_w)).flex_none().child(console.flex_1().min_h_0()).children(extra).child(ports.h(px(ports_h)).flex_none());
            div().size_full().flex().gap(px(GAP)).px(px(PAD)).pt(px(12.)).pb(px(DOCK_ROOM)).children(left).child(center).child(right).into_any_element()
        } else {
            let tool = |d: Div| d.flex_1().min_w(px(280.)).h(px(238.));
            div()
                .id("home")
                .size_full()
                .overflow_y_scroll()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(GAP))
                        .px(px(PAD))
                        .pt(px(12.))
                        .pb(px(DOCK_ROOM + 10.0))
                        .child(div().flex().justify_center().child(heart))
                        .child(div().flex().justify_center().gap(px(18.)).child(cpu_dial).child(mem_dial))
                        .child(strip)
                        .child(feed)
                        .child(pack)
                        .child(bar)
                        .child(div().flex().flex_wrap().gap(px(GAP)).child(tool(projects)).child(tool(console)).child(tool(ports)).child(tool(procs)))
                        .child(graph.h(px(140.))),
                )
                .into_any_element()
        };
        let back = keycap("den-back", "den".into(), None, false, false).on_click(cx.listener(|this, _, _, cx| {
            this.home_vitals = false;
            cx.notify();
        }));
        div().size_full().relative().font_family(UI).child(body).child(div().absolute().top(px(10.)).left(px(14.)).child(back))
    }

    /// Redraw at ~30 fps while Home is on screen (and ease the dials).
    pub(crate) fn home_ticker(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(std::time::Duration::from_millis(33)).await;
            let alive = this
                .update(cx, |app, cx| {
                    app.save_tick += 1;
                    if app.save_tick >= 60 {
                        app.save_tick = 0;
                        app.save_layout();
                        app.prefetch_history();
                        app.stamp_seen();
                        app.web_poll();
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
                    if app.mode == crate::sys::Mode::Work && app.view == crate::View::Board && app.boot.is_none() {
                        if let Some(m) = &app.machine {
                            let (cpu, mem) = (m.cpu, m.mem_used as f32 / m.mem_total.max(1) as f32);
                            let (disk, load) = (m.disk_used as f32 / m.disk_total.max(1) as f32, m.load1 / m.cores.max(1) as f32);
                            app.anim.ease(cpu, mem, disk, load);
                        }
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
