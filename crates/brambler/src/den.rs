//! Den: Home is a living map. Every project is a node, sized by how much is happening in it; every agent orbits its
//! project (fast while it hunts, pulsing when it needs you). Click a node for its agents and actions. Over the map:
//! how the pack is, the vitals, the night's story, and one command line that talks to the whole pack.

use std::f32::consts::TAU;
use std::sync::OnceLock;

use bramble_proto::*;
use gpui_kit::*;

use crate::home::{arc, at, disc};
use crate::view::{alpha, keycap, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MONO, MUTED, PANEL, PANEL_HI, RED, STEEL, UI};
use crate::Brambler;

/// Seconds east of UTC on this Mac, asked of `date` once.
fn tz_offset() -> i64 {
    static TZ: OnceLock<i64> = OnceLock::new();
    *TZ.get_or_init(|| {
        let out = std::process::Command::new("date").arg("+%z").output().ok().and_then(|o| String::from_utf8(o.stdout).ok()).unwrap_or_default();
        let s = out.trim();
        if s.len() != 5 {
            return 0;
        }
        let sign = if s.starts_with('-') { -1 } else { 1 };
        let (h, m): (i64, i64) = (s[1..3].parse().unwrap_or(0), s[3..5].parse().unwrap_or(0));
        sign * (h * 3600 + m * 60)
    })
}

fn clock(ts: i64) -> String {
    let t = (ts + tz_offset()).rem_euclid(86400);
    format!("{:02}:{:02}", t / 3600, t % 3600 / 60)
}

pub(crate) fn greeting(now: i64) -> &'static str {
    match (now + tz_offset()).rem_euclid(86400) / 3600 {
        5..=11 => "Good morning.",
        12..=16 => "Good afternoon.",
        17..=21 => "Good evening.",
        _ => "Late night.",
    }
}

/// Which project an agent's directory belongs to: the longest repo path that prefixes it, or a worktree named after it.
pub fn owner(cwd: &str, repos: &[Repo]) -> Option<usize> {
    let mut best: Option<(usize, usize)> = None;
    for (i, r) in repos.iter().enumerate() {
        let hit = cwd == r.path || cwd.starts_with(&format!("{}/", r.path)) || cwd.contains(&format!("/.wt/{}", r.name));
        if hit && best.map_or(true, |(_, l)| r.path.len() > l) {
            best = Some((i, r.path.len()));
        }
    }
    best.map(|b| b.0)
}

/// Where node `i` of `n` sits on the map, in unit space: the busiest near the middle, the rest spiralling out.
pub fn spiral(i: usize, n: usize) -> (f32, f32) {
    let r = 0.24 + 0.76 * (i as f32 / n.max(1) as f32).sqrt();
    let a = i as f32 * 2.399 + 0.6;
    (r * a.cos(), r * a.sin())
}

struct Node {
    /// Index into `repos`; None is "elsewhere" (agents outside any project).
    repo: Option<usize>,
    name: String,
    pos: (f32, f32),
    r: f32,
    color: u32,
    /// (colour, hunting, needs you) per agent
    dots: Vec<(u32, bool, bool)>,
    agents: Vec<String>,
}

fn state_color(s: AgentStatus) -> u32 {
    match s {
        AgentStatus::NeedsYou => RED,
        AgentStatus::Working => AMBER,
        AgentStatus::Idle => GREEN,
        AgentStatus::Unknown => FAINT,
    }
}

const RX: f32 = 0.40;
const RY: f32 = 0.31;
const CY: f32 = 0.47;
const MAX_NODES: usize = 22;

impl Brambler {
    fn nodes(&self) -> Vec<Node> {
        let agents: Vec<&TmuxSession> = self.tmux.iter().filter(|t| t.agent.is_some()).collect();
        let mut per: Vec<Vec<&TmuxSession>> = vec![vec![]; self.repos.len()];
        let mut loose: Vec<&TmuxSession> = vec![];
        for a in &agents {
            match owner(&a.cwd, &self.repos) {
                Some(i) => per[i].push(a),
                None => loose.push(a),
            }
        }
        let now = crate::activity::now_s();
        // busiest first, then most recently committed to
        let mut order: Vec<usize> = (0..self.repos.len()).collect();
        order.sort_by_key(|&i| (std::cmp::Reverse(per[i].len()), std::cmp::Reverse(self.repos[i].last_commit_at)));
        let mut nodes = vec![];
        let total = order.len().min(MAX_NODES) + (!loose.is_empty()) as usize;
        let mut mk = |repo: Option<usize>, name: String, group: &[&TmuxSession], extra: f32, k: usize| {
            let worst = group.iter().map(|a| a.status).min_by_key(|s| match s {
                AgentStatus::NeedsYou => 0,
                AgentStatus::Working => 1,
                AgentStatus::Idle => 2,
                AgentStatus::Unknown => 3,
            });
            let color = worst.map_or(FAINT, state_color);
            Node {
                repo,
                name,
                pos: spiral(k, total),
                r: (14.0 + 9.0 * (group.len() as f32 + extra).sqrt()).clamp(14.0, 46.0),
                color,
                dots: group.iter().map(|a| (state_color(a.status), a.status == AgentStatus::Working, a.status == AgentStatus::NeedsYou)).collect(),
                agents: group.iter().map(|a| a.name.clone()).collect(),
            }
        };
        for (k, &i) in order.iter().take(MAX_NODES).enumerate() {
            let r = &self.repos[i];
            // fresh commits and uncommitted work make a project a little bigger
            let warm = (r.dirty > 0) as u32 as f32 * 0.6 + ((now - r.last_commit_at) < 3 * 86400) as u32 as f32 * 0.6;
            nodes.push(mk(Some(i), r.name.clone(), &per[i], warm, k));
        }
        if !loose.is_empty() {
            let k = nodes.len();
            nodes.push(mk(None, "elsewhere".into(), &loose, 0.0, k));
        }
        nodes
    }

    pub(crate) fn den(&self, cx: &mut Context<Self>) -> Div {
        let now = crate::activity::now_s();
        let t = self.started.elapsed().as_secs_f32();
        let nodes = self.nodes();
        let agents: Vec<&TmuxSession> = self.tmux.iter().filter(|t| t.agent.is_some()).collect();
        let need = agents.iter().filter(|t| t.status == AgentStatus::NeedsYou).count();
        let working = agents.iter().filter(|t| t.status == AgentStatus::Working).count();
        let (line, tone) = match (need, working) {
            (n, _) if n > 0 => (format!("{n} need{} you.", if n == 1 { "s" } else { "" }), RED),
            (_, w) if w > 0 => (format!("{w} {} hunting.", if w == 1 { "is" } else { "are" }), AMBER),
            _ => ("The pack is resting.".to_string(), GREEN),
        };
        let sel = self.den_sel.filter(|&i| i < nodes.len());

        // ── the map itself: painted, with invisible hit targets and labels on top at the same relative spots
        let paint_nodes: Vec<(f32, f32, f32, u32, Vec<(u32, bool, bool)>)> = nodes.iter().map(|n| (n.pos.0, n.pos.1, n.r, n.color, n.dots.clone())).collect();
        let map = canvas(
            |_, _, _| {},
            move |b: Bounds<Pixels>, _, window: &mut Window, _: &mut App| {
                let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
                let c0 = point(b.origin.x + px(w * 0.5), b.origin.y + px(h * CY));
                // slow elliptical orbits behind everything
                for k in 1..=4 {
                    let (rx, ry) = (w * RX * k as f32 / 3.4, h * RY * k as f32 / 3.4);
                    let mut pb = PathBuilder::stroke(px(1.));
                    for n in 0..=96 {
                        let a = TAU * n as f32 / 96.0 + t * 0.01 * k as f32;
                        let p = point(c0.x + px(rx * a.cos()), c0.y + px(ry * a.sin()));
                        if n == 0 {
                            pb.move_to(p);
                        } else {
                            pb.line_to(p);
                        }
                    }
                    if let Ok(path) = pb.build() {
                        window.paint_path(path, alpha(STEEL, 0.045));
                    }
                }
                disc(window, c0, 70.0 + 4.0 * (t * 1.2).sin(), alpha(ACCENT, 0.035));
                for (i, (ux, uy, r, color, dots)) in paint_nodes.iter().enumerate() {
                    let c = point(b.origin.x + px(w * (0.5 + ux * RX)), b.origin.y + px(h * (CY + uy * RY)));
                    let active = dots.iter().any(|d| d.1 || d.2);
                    // a thread from the den to every project with something going on
                    if active {
                        let mut pb = PathBuilder::stroke(px(1.));
                        pb.move_to(c0);
                        pb.line_to(c);
                        if let Ok(path) = pb.build() {
                            window.paint_path(path, alpha(*color, 0.16));
                        }
                    }
                    let picked = sel == Some(i);
                    disc(window, c, *r, alpha(*color, if picked { 0.16 } else { 0.07 }));
                    arc(window, c, *r, 0.0, TAU, if picked { 2.5 } else { 1.5 }, alpha(*color, if picked { 1.0 } else { 0.6 }));
                    for (j, (dc, hunting, asks)) in dots.iter().enumerate() {
                        let speed = if *hunting { 1.1 } else if *asks { 0.0 } else { 0.22 };
                        let a = t * speed + j as f32 * TAU / dots.len().max(1) as f32 + i as f32;
                        let rr = *r + 13.0;
                        if *hunting {
                            arc(window, c, rr, a - 0.7, a, 2.0, alpha(*dc, 0.4));
                        }
                        let pulse = if *asks { 1.0 + 0.4 * (t * 4.0).sin() } else { 1.0 };
                        disc(window, at(c, rr, a), 3.6 * pulse, alpha(*dc, 1.0));
                        if *asks {
                            let ph = (t * 0.8 + j as f32 * 0.3) % 1.0;
                            arc(window, c, rr + 6.0 + 30.0 * ph, 0.0, TAU, 1.2, alpha(*dc, 0.5 * (1.0 - ph)));
                        }
                    }
                }
            },
        );
        let mut hits = div().absolute().size_full().top_0().left_0();
        for (i, n) in nodes.iter().enumerate() {
            let (fx, fy) = (0.5 + n.pos.0 * RX, CY + n.pos.1 * RY);
            let r = n.r + 18.0;
            let label = if n.agents.is_empty() { MUTED } else { FG };
            hits = hits.child(
                div()
                    .absolute()
                    .left(relative(fx))
                    .top(relative(fy))
                    .child(
                        div()
                            .id(ElementId::Name(format!("den-n{i}").into()))
                            .absolute()
                            .left(px(-r))
                            .top(px(-r))
                            .size(px(r * 2.))
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|d| d.bg(alpha(ACCENT, 0.06)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.den_sel = if this.den_sel == Some(i) { None } else { Some(i) };
                                cx.notify();
                            })),
                    )
                    .child(div().absolute().left(px(-90.)).top(px(n.r + 20.)).w(px(180.)).flex().justify_center().child(div().truncate().text_size(px(13.5)).text_color(rgb(label)).child(n.name.clone()))),
            );
        }
        // the wolf, in the middle of its territory
        let heart = div().absolute().left(relative(0.5)).top(relative(CY)).child(svg().path("brand/ico/wolf-howl.svg").absolute().left(px(-34.)).top(px(-34.)).size(px(68.)).text_color(alpha(FG, 0.92)));

        // ── top left: how the pack is, the vitals
        let sub = if self.conn != crate::Conn::Online {
            self.conn_line().1
        } else {
            format!("{} agent{} across {} project{}", agents.len(), if agents.len() == 1 { "" } else { "s" }, nodes.iter().filter(|n| !n.agents.is_empty()).count(), if nodes.iter().filter(|n| !n.agents.is_empty()).count() == 1 { "" } else { "s" })
        };
        let chip = |id: &'static str, key: &'static str, val: String| {
            div()
                .id(id)
                .flex()
                .items_baseline()
                .gap(px(6.))
                .h(px(28.))
                .px(px(10.))
                .items_center()
                .rounded_full()
                .bg(alpha(PANEL, 0.85))
                .border_1()
                .border_color(rgb(LINE))
                .cursor_pointer()
                .hover(|d| d.border_color(rgb(ACCENT)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_mode(crate::sys::Mode::Procs);
                    cx.notify();
                }))
                .child(div().text_size(px(11.)).text_color(rgb(FAINT)).child(key))
                .child(div().font_family(MONO).text_size(px(12.)).text_color(rgb(FG)).child(val))
        };
        let m = self.machine.as_ref();
        let (rx, tx) = self.net_rate.unwrap_or((0, 0));
        let vitals = div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .child(chip("dv-cpu", "cpu", m.map_or("-".into(), |m| format!("{:.0}%", m.cpu * 100.0))))
            .child(chip("dv-mem", "ram", m.map_or("-".into(), |m| format!("{:.0}%", m.mem_used as f32 * 100.0 / m.mem_total.max(1) as f32))))
            .child(chip("dv-load", "load", m.map_or("-".into(), |m| format!("{:.2}", m.load1))))
            .child(chip("dv-net", "net", format!("{} {}", crate::home::rate(rx), crate::home::rate(tx))));
        let head = div()
            .absolute()
            .top(px(26.))
            .left(px(40.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().flex().flex_wrap().gap(px(12.)).text_size(px(38.)).line_height(px(44.)).child(div().text_color(rgb(FG)).child(greeting(now))).child(div().text_color(rgb(tone)).child(line)))
            .child(div().text_size(px(14.)).text_color(rgb(MUTED)).child(sub))
            .child(vitals);

        // ── bottom left: the night, or the console when a `!command` ran
        let bottom = if !self.run_out.is_empty() || self.running.is_some() {
            let mut out = div().id("den-out").flex().flex_col().p(px(12.)).max_h(px(190.)).overflow_y_scroll().rounded(px(12.)).bg(alpha(0x000000, 0.45)).border_1().border_color(rgb(LINE)).font_family(MONO).text_size(px(11.));
            let skip = self.run_out.len().saturating_sub(40);
            for row in self.run_out.iter().skip(skip) {
                out = out.child(div().flex_none().whitespace_nowrap().text_color(rgb(MUTED)).child(row.text()));
            }
            div()
                .w(px(560.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().flex().justify_between().child(div().text_size(px(11.)).text_color(rgb(FAINT)).child(if self.running.is_some() { "RUNNING ON THE VM" } else { "ON THE VM" })).child(
                    div().id("den-out-x").cursor_pointer().text_size(px(11.)).text_color(rgb(MUTED)).child("close").on_click(cx.listener(|this, _, _, cx| {
                        this.stop_command();
                        this.run_out.clear();
                        cx.notify();
                    })),
                ))
                .child(out)
        } else {
            let mut story: Vec<(u32, String, String)> = vec![];
            let mut inbox: Vec<_> = self.act.inbox.iter().collect();
            inbox.sort_by_key(|i| std::cmp::Reverse(i.ts));
            for i in inbox.iter().take(3) {
                let color = match i.kind {
                    InboxKind::NeedsYou | InboxKind::Failed => RED,
                    InboxKind::Done => GREEN,
                    InboxKind::Limit => AMBER,
                    InboxKind::Info => STEEL,
                };
                story.push((color, clock(i.ts), i.title.clone()));
            }
            if story.is_empty() {
                if let Some((ts, items)) = &self.act.since {
                    for it in items.iter().filter(|i| i.turns > 0 || i.files > 0).take(3) {
                        story.push((state_color(it.state), clock(*ts), format!("{} {}", it.tmux, crate::home::story_line(it.turns, it.files, it.usd))));
                    }
                }
            }
            let mut col = div().w(px(560.)).flex().flex_col().gap(px(8.)).child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("THE NIGHT, IN ORDER"));
            if story.is_empty() {
                col = col.child(div().text_size(px(16.)).text_color(rgb(MUTED)).child("Quiet so far. Tell the pack what to do."));
            }
            let n = story.len() as u32;
            for (k, (color, at_, text)) in story.into_iter().enumerate() {
                col = col.child(
                    div()
                        .id(ElementId::Name(format!("den-s{k}").into()))
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(div().size(px(8.)).flex_none().rounded_full().bg(rgb(color)))
                        .child(div().font_family(MONO).text_size(px(11.)).text_color(rgb(FAINT)).child(at_))
                        .child(div().min_w_0().truncate().text_size(px(16.)).text_color(rgb(FG)).child(text))
                        .with_animation(crate::fx::id("den-s", n * 10 + k as u32), crate::fx::ms(420 + 120 * k as u64, crate::fx::out_quint), |el, e| el.opacity(e).ml(px((1.0 - e) * 22.0))),
                );
            }
            col
        };

        // ── the picked project: its agents and what you can do there
        let drawer = sel.map(|i| {
            let n = &nodes[i];
            let repo = n.repo.and_then(|r| self.repos.get(r));
            let mut d = div()
                .id("den-drawer")
                .absolute()
                .right(px(18.))
                .bottom(px(132.))
                .w(px(330.))
                .p(px(16.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .rounded(px(16.))
                .bg(alpha(PANEL, 0.96))
                .border_1()
                .border_color(rgb(LINE))
                .child(div().text_size(px(22.)).text_color(rgb(FG)).child(n.name.clone()));
            if let Some(r) = repo {
                let mut bits = vec![r.branch.clone()];
                if r.dirty > 0 {
                    bits.push(format!("{} changed", r.dirty));
                }
                if r.ahead > 0 {
                    bits.push(format!("{} ahead", r.ahead));
                }
                if r.behind > 0 {
                    bits.push(format!("{} behind", r.behind));
                }
                d = d.child(div().text_size(px(12.)).text_color(rgb(MUTED)).child(bits.join("  ·  "))).children((!r.last_commit.is_empty()).then(|| div().truncate().text_size(px(12.)).text_color(rgb(FAINT)).child(r.last_commit.clone())));
            }
            for (k, name) in n.agents.iter().enumerate() {
                let status = self.tmux.iter().find(|t| &t.name == name).map_or(AgentStatus::Unknown, |t| t.status);
                let nm = name.clone();
                d = d.child(
                    div()
                        .id(ElementId::Name(format!("den-ag{k}").into()))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .h(px(34.))
                        .px(px(8.))
                        .rounded(px(8.))
                        .cursor_pointer()
                        .hover(|d| d.bg(rgb(PANEL_HI)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_tmux(&nm);
                            cx.notify();
                        }))
                        .child(div().size(px(8.)).rounded_full().bg(rgb(state_color(status))))
                        .child(div().flex_1().min_w_0().truncate().text_size(px(14.)).text_color(rgb(FG)).child(name.clone()))
                        .child(div().text_size(px(11.)).text_color(rgb(MUTED)).child(match status {
                            AgentStatus::NeedsYou => "needs you",
                            AgentStatus::Working => "hunting",
                            AgentStatus::Idle => "resting",
                            AgentStatus::Unknown => "ready",
                        })),
                );
            }
            if let Some(ri) = n.repo {
                let path = self.repos[ri].path.clone();
                d = d.child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .mt(px(6.))
                        .child(keycap("dr-hunt", "hunt here".into(), None, true, false).on_click(cx.listener(move |this, _, _, cx| {
                            this.repo_pick = ri;
                            this.new_session(Some(AgentKind::Claude));
                            cx.notify();
                        })))
                        .child(keycap("dr-shell", "shell".into(), None, false, false).on_click(cx.listener(move |this, _, _, cx| {
                            this.repo_pick = ri;
                            this.new_session(None);
                            cx.notify();
                        })))
                        .child(keycap("dr-zed", "zed".into(), None, false, false).on_click(cx.listener(move |this, _, _, cx| {
                            this.open_in_zed(&path);
                            cx.notify();
                        }))),
                );
            }
            d
        });

        // ── one command line
        let names: Vec<String> = agents.iter().map(|t| t.name.clone()).collect();
        let kind = if self.new_kind == AgentKind::Agy { "agy" } else { "Claude" };
        let repo = self.repos.get(self.repo_pick).map(|r| r.name.clone()).unwrap_or_else(|| "~".into());
        let hint = if self.draft.trim().is_empty() {
            "a task starts a hunt   ·   @name tells one agent   ·   @all tells everyone   ·   /best 3 task races three   ·   ! runs on the VM".to_string()
        } else {
            match crate::intent::parse(&self.draft, &names) {
                Ok(crate::intent::Intent::Hunt(_)) => format!("a new {kind} hunt in {repo}, in its own worktree"),
                Ok(crate::intent::Intent::Tell { to, .. }) => format!("tell {to}; if it is busy it gets this when it goes idle"),
                Ok(crate::intent::Intent::All(_)) => format!("tell all {} agents", names.len()),
                Ok(crate::intent::Intent::Race { n, .. }) => format!("{n} {kind} hunts race this in {repo}; keep the best"),
                Ok(crate::intent::Intent::Run(_)) => "run on the VM, output shows above".to_string(),
                Err(e) => e,
            }
        };
        let bad = !self.draft.trim().is_empty() && crate::intent::parse(&self.draft, &names).is_err();
        let chipb = |id: &'static str, text: String| div().id(id).flex_none().h(px(28.)).px(px(10.)).flex().items_center().rounded(px(8.)).bg(rgb(BG)).cursor_pointer().hover(|d| d.bg(rgb(LINE))).text_size(px(12.)).text_color(rgb(MUTED)).child(text);
        let bar = div()
            .absolute()
            .left(px(40.))
            .right(px(40.))
            .bottom(px(crate::home::DOCK_ROOM + 6.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .px(px(20.))
                    .min_h(px(58.))
                    .rounded(px(18.))
                    .bg(alpha(PANEL, 0.96))
                    .border_1()
                    .border_color(if self.draft.is_empty() { alpha(LINE, 1.0) } else { alpha(ACCENT, 0.9) })
                    .child(div().text_color(rgb(ACCENT)).font_family(MONO).child("❯"))
                    .child(div().flex_1().min_w_0().text_size(px(16.)).text_color(rgb(FG)).child(gpui_kit::component::input::Textarea::new(&self.composer).appearance(false)))
                    .child(chipb("den-kind", kind.to_string()).on_click(cx.listener(|this, _, _, cx| {
                        this.new_kind = if this.new_kind == AgentKind::Agy { AgentKind::Claude } else { AgentKind::Agy };
                        cx.notify();
                    })))
                    .child(chipb("den-repo", format!("in {repo}")).on_click(cx.listener(|this, _, _, cx| {
                        this.repo_pick = (this.repo_pick + 1) % this.repos.len().max(1);
                        cx.notify();
                    }))),
            )
            .child(div().px(px(22.)).text_size(px(12.5)).text_color(rgb(if bad { RED } else { FAINT })).child(hint));

        let empty = nodes.is_empty().then(|| div().absolute().size_full().flex().items_center().justify_center().text_size(px(16.)).text_color(rgb(FAINT)).child("waiting for the server's project list..."));
        div()
            .size_full()
            .relative()
            .font_family(UI)
            .child(div().absolute().size_full().top_0().left_0().child(map.absolute().size_full()))
            .child(hits)
            .child(heart)
            .children(empty)
            .child(head)
            .child(div().absolute().left(px(40.)).bottom(px(118.)).child(bottom))
            .children(drawer)
            .child(bar)
    }
}

#[cfg(test)]
mod tests {
    use super::{owner, spiral};
    use bramble_proto::Repo;

    fn repo(name: &str, path: &str) -> Repo {
        Repo { path: path.into(), name: name.into(), branch: "main".into(), dirty: 0, ahead: 0, behind: 0, last_commit: String::new(), last_commit_at: 0 }
    }

    #[test]
    fn agents_belong_to_the_deepest_project() {
        let repos = vec![repo("work", "/home/herd/work"), repo("herd-vm", "/home/herd/work/herd-vm")];
        assert_eq!(owner("/home/herd/work/herd-vm/src", &repos), Some(1));
        assert_eq!(owner("/home/herd/work/other", &repos), Some(0));
        assert_eq!(owner("/home/herd/work/.wt/herd-vm-fix", &repos), Some(1));
        assert_eq!(owner("/tmp", &repos), None);
    }

    #[test]
    fn the_map_spreads_out() {
        let pts: Vec<_> = (0..12).map(|i| spiral(i, 12)).collect();
        for (i, a) in pts.iter().enumerate() {
            assert!((a.0 * a.0 + a.1 * a.1).sqrt() <= 1.01);
            for b in &pts[i + 1..] {
                assert!(((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt() > 0.12, "nodes overlap");
            }
        }
    }
}
