//! The rail (always there, on the right) and the radial menu: click + on the
//! rail, or right-click anywhere, and the choices open in a ring around the
//! pointer. Click one, press its number, or click away.

use bramble_proto::{AgentKind, AgentStatus};
use gpui_kit::*;

use crate::fx;

use crate::launch::Who;
use crate::sys::Mode;
use crate::view::{alpha, icon, STEEL, ACCENT, BG, BRONZE, FAINT, FG, LINE, MUTED, PANEL, PANEL_HI, RED, TOPBAR, UI};
use crate::{Brambler, View};

pub const RAIL: f32 = 62.0;
const ASH: u32 = 0x0b0b0b;
const RING: f32 = 104.0;
const SLOT: f32 = 58.0;

#[derive(Clone, Copy, PartialEq)]
pub enum Act {
    Start(Option<AgentKind>),
    Team,
    Home,
    Live,
    Mode(Mode),
    Palette,
    Spaces,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Start,
    Go,
}

pub struct Radial {
    pub gen: u32,
    pub at: (f32, f32),
    pub kind: Kind,
    pub hover: Option<usize>,
}

fn items(kind: Kind) -> Vec<(&'static str, &'static str, Act)> {
    match kind {
        Kind::Start => vec![
            ("bot", "Claude Code", Act::Start(Some(AgentKind::Claude))),
            ("sparkles", "agy", Act::Start(Some(AgentKind::Agy))),
            ("terminal", "shell", Act::Start(None)),
            ("users", "team", Act::Team),
            ("search", "search", Act::Palette),
            ("panel-left", "workspaces", Act::Spaces),
        ],
        Kind::Go => vec![
            ("layout-grid", "home", Act::Home),
            ("square-terminal", "live", Act::Live),
            ("folder-open", "files", Act::Mode(Mode::Files)),
            ("git-branch", "git", Act::Mode(Mode::Git)),
            ("globe", "preview", Act::Mode(Mode::Web)),
            ("braces", "client", Act::Mode(Mode::Client)),
            ("cpu", "processes", Act::Mode(Mode::Procs)),
            ("server-cog", "services", Act::Mode(Mode::Units)),
        ],
    }
}

/// Where slot `i` of `n` sits around `c`, starting at the top, clockwise.
#[allow(dead_code)]
pub fn slot_at(c: (f32, f32), i: usize, n: usize, r: f32) -> (f32, f32) {
    let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * i as f32 / n as f32;
    (c.0 + r * a.cos(), c.1 + r * a.sin())
}

/// Keep the whole ring inside the window.
pub fn keep_inside(p: (f32, f32), w: f32, h: f32) -> (f32, f32) {
    let m = RING + SLOT / 2.0 + 8.0;
    (p.0.clamp(m, (w - m).max(m)), p.1.clamp(m + TOPBAR, (h - m).max(m + TOPBAR)))
}

impl Brambler {
    pub(crate) fn open_radial(&mut self, kind: Kind) {
        self.palette = None;
        self.new_menu = false;
        self.anim_gen += 1;
        self.radial = Some(Radial { gen: self.anim_gen, at: keep_inside(self.mouse, self.win_w + RAIL, self.win_h), kind, hover: None });
    }

    pub(crate) fn radial_run(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        self.radial = None;
        match act {
            Act::Start(k) => self.open_launcher(Who::Solo(k), None),
            Act::Team => self.open_launcher(Who::Team(AgentKind::Claude, vec![Some(AgentKind::Claude)]), None),
            Act::Home => {
                self.set_mode(Mode::Work);
                self.view = View::Board;
                self.want_focus = Some(false);
            }
            Act::Live => self.show_live(),
            Act::Mode(m) => self.set_mode(m),
            Act::Palette => {
                self.open_palette();
                window.focus(&self.focus, cx);
            }
            Act::Spaces => self.toggle_spaces(),
        }
    }

    /// Keys while the ring is open: number picks, escape closes.
    pub(crate) fn radial_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &self.radial else { return };
        if key == "escape" {
            self.radial = None;
        } else if let Some(n) = key.parse::<usize>().ok().filter(|n| *n >= 1) {
            if let Some((_, _, act)) = items(r.kind).get(n - 1).copied() {
                self.radial_run(act, window, cx);
            }
        }
    }

    pub(crate) fn radial_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let r = self.radial.as_ref()?;
        let list = items(r.kind);
        let n = list.len();
        let title = match r.kind {
            Kind::Start => "start",
            Kind::Go => "go to",
        };
        let hovered = r.hover.and_then(|i| list.get(i)).map(|x| x.1);
        let mut root = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .font_family(UI)
            .bg(alpha(0x000000, 0.5))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.radial = None;
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.radial = None;
                cx.notify();
            }));
        // the ring itself, and the centre that names what is under the pointer
        let ring = RING * 2.0 + SLOT + 20.0;
        let (gen, at) = (r.gen, r.at);
        root = root.child(
            div()
                .absolute()
                .left(px(at.0 - ring / 2.0))
                .top(px(at.1 - ring / 2.0))
                .size(px(ring))
                .rounded_full()
                .border_1()
                .border_color(alpha(BRONZE, 0.55))
                .bg(alpha(ASH, 0.55))
                .with_animation(fx::id("rad-ring", gen), fx::ms(320, fx::out_quint), move |el, e| {
                    let s = 0.4 + 0.6 * e;
                    el.left(px(at.0 - ring * s / 2.0)).top(px(at.1 - ring * s / 2.0)).size(px(ring * s)).opacity(e)
                }),
        );
        let core = 112.0;
        root = root.child(
            div()
                .absolute()
                .left(px(r.at.0 - core / 2.0))
                .top(px(r.at.1 - core / 2.0))
                .size(px(core))
                .rounded_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(2.))
                .bg(rgb(ASH))
                .border_2()
                .border_color(rgb(if hovered.is_some() { ACCENT } else { BRONZE }))
                .child(div().text_size(px(9.5)).text_color(rgb(BRONZE)).child(title.to_uppercase()))
                .child(div().px(px(8.)).text_size(px(13.)).text_color(rgb(if hovered.is_some() { ACCENT } else { MUTED })).child(hovered.unwrap_or("choose")))
                .with_animation(fx::id("rad-core", gen), fx::ms(380, fx::out_back), move |el, e| {
                    let s = e.max(0.05);
                    el.left(px(at.0 - core * s / 2.0)).top(px(at.1 - core * s / 2.0)).size(px(core * s)).opacity(e.clamp(0.0, 1.0))
                }),
        );
        for (i, (ic, _name, act)) in list.into_iter().enumerate() {
            let on = r.hover == Some(i);
            let busy = act == Act::Live && self.tmux.iter().any(|t| t.status == AgentStatus::NeedsYou);
            root = root.child(
                div()
                    .id(ElementId::Name(format!("rad{i}").into()))
                    .absolute()
                    .left(px(at.0 - SLOT / 2.0))
                    .top(px(at.1 - SLOT / 2.0))
                    .size(px(SLOT))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .bg(rgb(if on { 0x1c1210 } else { ASH }))
                    .border_2()
                    .border_color(rgb(if on { ACCENT } else { BRONZE }))
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if let Some(r) = &mut this.radial {
                            r.hover = hovered.then_some(i).or(if r.hover == Some(i) { None } else { r.hover });
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.radial_run(act, window, cx);
                        cx.notify();
                    }))
                    .child(icon(ic, 24., if on { ACCENT } else { 0xe6e1dc }))
                    .child(div().absolute().top(px(-4.)).left(px(-4.)).size(px(16.)).rounded_full().flex().items_center().justify_center().bg(rgb(ASH)).border_1().border_color(rgb(BRONZE)).text_size(px(9.)).text_color(rgb(MUTED)).child((i + 1).to_string()))
                    .children(busy.then(|| div().absolute().top(px(-3.)).right(px(-3.)).size(px(11.)).rounded_full().bg(rgb(RED))))
                    .with_animation(fx::id(&format!("rad-slot{i}"), gen), fx::ms(300 + 45 * i as u64, fx::out_back), move |el, e| {
                        // each choice spirals out from the centre, the later ones a beat behind
                        let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * i as f32 / n as f32 - (1.0 - e.min(1.0)) * 1.1;
                        let (x, y) = (at.0 + RING * e * a.cos(), at.1 + RING * e * a.sin());
                        el.left(px(x - SLOT / 2.0)).top(px(y - SLOT / 2.0)).opacity(e.clamp(0.0, 1.0))
                    }),
            );
        }
        Some(root.with_animation(fx::id("rad-scrim", gen), fx::ms(200, fx::out_quint), |el, e| el.bg(alpha(0x000000, 0.5 * e))).into_any_element())
    }

    /// The rail: surfaces, with the + that opens the ring.
    pub(crate) fn rail(&self, cx: &mut Context<Self>) -> Div {
        let need = self.tmux.iter().filter(|t| t.status == AgentStatus::NeedsYou).count();
        let home_on = self.mode == Mode::Work && self.view == View::Board;
        let live_on = self.mode == Mode::Work && !home_on;
        let tall = self.win_h >= 700.0;
        let item = |id: &'static str, ic: &'static str, tag: &'static str, on: bool| -> Stateful<Div> {
            div()
                .id(id)
                .relative()
                .w_full()
                .h(px(if tall { 50. } else { 40. }))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(3.))
                .cursor_pointer()
                .bg(if on { alpha(ACCENT, 0.14) } else { alpha(BG, 0.0) })
                .border_l_2()
                .border_color(if on { alpha(ACCENT, 1.0) } else { alpha(BG, 0.0) })
                .hover(|d| d.bg(alpha(ACCENT, 0.2)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(icon(ic, 19., if on { ACCENT } else { MUTED }))
                .children(tall.then(|| div().text_size(px(9.)).text_color(rgb(if on { FG } else { FAINT })).child(tag)))
        };
        let sep = || div().w(px(30.)).h(px(1.)).my(px(5.)).bg(rgb(LINE));
        let plus = div()
            .id("rail-plus")
            .size(px(42.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .bg(rgb(ASH))
            .border_2()
            .border_color(rgb(BRONZE))
            .hover(|d| d.bg(rgb(0x1c1210)).border_color(rgb(ACCENT)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                this.open_radial(Kind::Start);
                cx.notify();
            }))
            .child(icon("plus", 20., STEEL));
        let mut rail = div()
            .absolute()
            .top(px(TOPBAR))
            .bottom_0()
            .right_0()
            .w(px(RAIL))
            .flex()
            .flex_col()
            .items_center()
            .pt(px(10.))
            .pb(px(8.))
            .bg(alpha(PANEL, 0.97))
            .border_l_1()
            .border_color(alpha(BRONZE, 0.6))
            .font_family(UI)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(plus)
            .child(sep());
        let go = |m: Mode| move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
            this.set_mode(m);
            cx.notify();
        };
        rail = rail
            .child(item("r-home", "layout-grid", "home", home_on).on_click(cx.listener(|this, _, _, cx| {
                this.set_mode(Mode::Work);
                this.view = View::Board;
                this.want_focus = Some(false);
                cx.notify();
            })))
            .child(
                item("r-live", "square-terminal", "live", live_on)
                    .children((need > 0).then(|| div().absolute().top(px(2.)).right(px(8.)).min_w(px(15.)).h(px(15.)).px(px(3.)).flex().items_center().justify_center().rounded_full().bg(rgb(RED)).text_size(px(9.)).font_weight(FontWeight::BOLD).text_color(rgb(BG)).child(need.to_string()).with_animation("need-pulse", Animation::new(std::time::Duration::from_millis(1100)).repeat().with_easing(pulsating_between(0.55, 1.0)), |el, d| el.opacity(d))))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_live();
                        cx.notify();
                    })),
            )
            .child(item("r-files", "folder-open", "files", self.mode == Mode::Files).on_click(cx.listener(go(Mode::Files))))
            .child(item("r-git", "git-branch", "git", self.mode == Mode::Git).on_click(cx.listener(go(Mode::Git))))
            .child(item("r-web", "globe", "preview", self.mode == Mode::Web).on_click(cx.listener(go(Mode::Web))))
            .child(item("r-client", "braces", "client", self.mode == Mode::Client).on_click(cx.listener(go(Mode::Client))))
            .child(item("r-procs", "cpu", "procs", self.mode == Mode::Procs).on_click(cx.listener(go(Mode::Procs))))
            .child(item("r-units", "server-cog", "services", self.mode == Mode::Units).on_click(cx.listener(go(Mode::Units))))
            .child(div().flex_1())
            .child(item("r-search", "search", "search", self.palette.is_some()).on_click(cx.listener(|this, _, window, cx| {
                this.open_palette();
                window.focus(&this.focus, cx);
                cx.notify();
            })))
            .child(item("r-spaces", "panel-left", "spaces", self.side_w() > 0.0 || self.drawer_open).on_click(cx.listener(|this, _, _, cx| {
                this.toggle_spaces();
                cx.notify();
            })));
        let _ = PANEL_HI;
        rail
    }
}

#[cfg(test)]
mod tests {
    use super::{keep_inside, slot_at};

    #[test]
    fn ring_positions() {
        let (x, y) = slot_at((100.0, 100.0), 0, 6, 50.0);
        assert!((x - 100.0).abs() < 0.01 && (y - 50.0).abs() < 0.01);
        let (x, _) = slot_at((100.0, 100.0), 3, 6, 50.0);
        assert!((x - 100.0).abs() < 0.01);
        let (x, y) = keep_inside((0.0, 0.0), 1000.0, 800.0);
        assert!(x > 100.0 && y > 100.0);
    }
}
