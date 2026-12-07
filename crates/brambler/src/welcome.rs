//! The welcome: the wolf assembles itself out of loose facets, the name rises letter by letter, a few lines of
//! attitude, then three things worth doing on day one. First launch only (or "Welcome tour" in the palette).
//! Everything here is drawn: the facets are paths flying home, not an image.

use std::f32::consts::TAU;
use std::time::Instant;

use gpui_kit::*;

use crate::fx::out_quint;
use crate::view::{alpha, keycap, ACCENT, BG, FAINT, FG, GREEN, LINE, MUTED, PANEL, PANEL_HI, STEEL, UI};
use crate::Brambler;

pub struct Welcome {
    pub start: Instant,
    /// Which of the three day-one cards were used.
    pub done: [bool; 3],
}

impl Welcome {
    pub fn new() -> Self {
        Self { start: Instant::now(), done: [false; 3] }
    }
}

fn marker() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/bramble/welcomed")
}

pub fn first_run() -> bool {
    !marker().exists()
}

const LINES: [&str; 4] = ["Hello, hunter.", "Your laptop is glass. Everything real runs on the VM.", "Agents hunt while you sleep. You wake up to the story.", "Nothing here is a chat window."];

/// Paint the wolf at `t` seconds: every piece starts somewhere else, spinning, and lands in turn.
fn paint_wolf(b: Bounds<Pixels>, t: f32, window: &mut Window) {
    let s = f32::from(b.size.width.min(b.size.height)) / 100.0;
    let (ox, oy) = (f32::from(b.origin.x), f32::from(b.origin.y));
    let at = |x: f32, y: f32| point(px(ox + x * s), px(oy + y * s));
    for (i, (name, v)) in crate::logo::PIECES.iter().enumerate() {
        let e = out_quint(((t - 0.09 * i as f32) / 1.2).clamp(0.0, 1.0));
        if e <= 0.0 {
            continue;
        }
        let n = v.len() as f32;
        let (cx, cy) = (v.iter().map(|p| p.0).sum::<f32>() / n, v.iter().map(|p| p.1).sum::<f32>() / n);
        // where this piece comes from: the golden angle spreads them evenly round the mark
        let a = i as f32 * 2.399;
        let far = 150.0 + 90.0 * ((i as f32 * 0.618).fract());
        let spin = ((i % 5) as f32 - 2.0) * 0.9 * (1.0 - e);
        let (dx, dy) = (a.cos() * far * (1.0 - e), a.sin() * far * (1.0 - e));
        let mut pb = PathBuilder::fill();
        for (k, &(x, y)) in v.iter().enumerate() {
            let (rx, ry) = (x - cx, y - cy);
            let (px_, py_) = (cx + rx * spin.cos() - ry * spin.sin() + dx, cy + rx * spin.sin() + ry * spin.cos() + dy);
            if k == 0 {
                pb.move_to(at(px_, py_));
            } else {
                pb.line_to(at(px_, py_));
            }
        }
        pb.close();
        if let Ok(path) = pb.build() {
            // the eyes open last, in saffron
            let (color, glow) = if *name == "eye" {
                let o = out_quint(((t - 1.9) / 0.5).clamp(0.0, 1.0));
                (mix(FG, ACCENT, o), if t > 1.9 { 0.8 + 0.2 * (t * 2.2).sin() } else { 1.0 })
            } else {
                (FG, 1.0)
            };
            window.paint_path(path, alpha(color, e * glow));
        }
    }
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 0xff) as f32, ((b >> s) & 0xff) as f32);
        (x + (y - x) * t) as u32
    };
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

impl Brambler {
    pub(crate) fn close_welcome(&mut self) {
        self.welcome = None;
        let _ = std::fs::create_dir_all(marker().parent().unwrap());
        let _ = std::fs::write(marker(), "1");
    }

    pub(crate) fn welcome_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let w = self.welcome.as_ref()?;
        let t = w.start.elapsed().as_secs_f32();
        let size = (self.win_h * 0.34).clamp(170.0, 300.0);

        // the name, rising letter by letter
        let mut name = div().flex().items_end().gap(px(2.));
        for (i, ch) in "bramble".chars().enumerate() {
            let e = out_quint(((t - 1.3 - 0.07 * i as f32) / 0.7).clamp(0.0, 1.0));
            name = name.child(div().text_size(px(86.)).line_height(px(92.)).text_color(alpha(FG, e)).mt(px((1.0 - e) * 36.0)).child(ch.to_string()));
        }
        // a line of attitude at a time, cross-fading
        let slot = ((t - 2.8).max(0.0) / 3.2) as usize % LINES.len();
        let local = (t - 2.8).max(0.0) % 3.2;
        let fade = (local / 0.5).min(1.0).min(((3.2 - local) / 0.5).clamp(0.0, 1.0));
        let line = div().h(px(30.)).text_size(px(20.)).text_color(alpha(MUTED, if t > 2.8 { fade } else { 0.0 })).child(LINES[slot]);

        // day-one cards
        let show = out_quint(((t - 3.4) / 0.8).clamp(0.0, 1.0));
        let cw = ((self.win_w - 120.0) / 3.0).clamp(170.0, 250.0);
        let card = |i: usize, title: &'static str, text: &'static str, action: &'static str, done: bool| -> Stateful<Div> {
            div()
                .id(ElementId::Name(format!("wl-{i}").into()))
                .w(px(cw))
                .p(px(18.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .rounded(px(16.))
                .bg(alpha(PANEL, 0.9))
                .border_1()
                .border_color(if done { alpha(GREEN, 0.7) } else { alpha(LINE, 1.0) })
                .cursor_pointer()
                .hover(|d| d.bg(rgb(PANEL_HI)).border_color(rgb(ACCENT)))
                .child(div().text_size(px(19.)).text_color(rgb(FG)).child(title))
                .child(div().text_size(px(13.)).line_height(px(18.)).text_color(rgb(MUTED)).child(text))
                .child(div().mt(px(4.)).text_size(px(12.)).text_color(rgb(if done { GREEN } else { ACCENT })).child(if done { "done" } else { action }))
        };
        let cards = div()
            .flex()
            .flex_wrap()
            .justify_center()
            .gap(px(16.))
            .opacity(show)
            .mt(px((1.0 - show) * 24.0))
            .child(card(0, "Pair your phone", "A QR and you are in your pocket, same agents, same story.", "show the QR", w.done[0]).on_click(cx.listener(|this, _, _, cx| {
                if let Some(w) = this.welcome.as_mut() {
                    w.done[0] = true;
                }
                this.open_pair();
                cx.notify();
            })))
            .child(card(1, "Hear about it", "A tap on the shoulder when an agent needs you or finishes.", "send me a test", w.done[1]).on_click(cx.listener(|this, _, _, cx| {
                if let Some(w) = this.welcome.as_mut() {
                    w.done[1] = true;
                }
                crate::tools::notify_mac("Hello, hunter", "That is how I will tell you an agent needs you.");
                cx.notify();
            })))
            .child(card(2, "Build your library", "Recipes and one-tap nudges that are yours. Race three agents on one bug.", "open my library", w.done[2]).on_click(cx.listener(|this, _, _, cx| {
                this.close_welcome();
                this.ext_open = true;
                cx.notify();
            })));
        let go = div().mt(px(6.)).opacity(show).child(keycap("wl-go", "start hunting".into(), Some("enter".into()), true, false).on_click(cx.listener(|this, _, _, cx| {
            this.close_welcome();
            cx.notify();
        })));

        // faint rings that drift behind everything
        let rings = canvas(
            |_, _, _| {},
            move |b: Bounds<Pixels>, _, window: &mut Window, _: &mut App| {
                let c = b.center();
                for k in 0..5 {
                    let r = 120.0 + 90.0 * k as f32 + 8.0 * (t * 0.6 + k as f32).sin();
                    let mut pb = PathBuilder::stroke(px(1.));
                    for n in 0..=72 {
                        let a = TAU * n as f32 / 72.0;
                        let p = point(c.x + px(r * a.cos()), c.y + px(r * a.sin() * 0.62));
                        if n == 0 {
                            pb.move_to(p);
                        } else {
                            pb.line_to(p);
                        }
                    }
                    if let Ok(path) = pb.build() {
                        window.paint_path(path, alpha(STEEL, (0.07 - 0.01 * k as f32).max(0.015) * out_quint((t / 1.5).min(1.0))));
                    }
                }
            },
        );
        let _ = FAINT;
        Some(
            div()
                .id("welcome")
                .absolute()
                .size_full()
                .top_0()
                .left_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(14.))
                .bg(rgb(BG))
                .font_family(UI)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(rings.absolute().size_full())
                .child(div().relative().size(px(size)).child(canvas(|_, _, _| {}, move |b: Bounds<Pixels>, _, window: &mut Window, _: &mut App| paint_wolf(b, t, window)).absolute().size_full()))
                .child(name)
                .child(line)
                .child(div().h(px(14.)))
                .child(cards)
                .child(go)
                .child(div().absolute().bottom(px(18.)).text_size(px(11.)).text_color(rgb(FAINT)).child("esc skips"))
                .into_any_element(),
        )
    }
}
