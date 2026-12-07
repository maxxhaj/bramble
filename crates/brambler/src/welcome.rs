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

// The wolf of geo.py, left half; the right half is its mirror. Points then facets (indices into POINTS).
const POINTS: [(f32, f32); 15] = [
    (23., 3.),   // 0 ear tip
    (40., 27.),  // 1 ear inner
    (50., 28.),  // 2 top of the forehead
    (13., 40.),  // 3 temple
    (34., 38.),  // 4 brow
    (20., 49.),  // 5 eye, outer
    (43., 55.),  // 6 eye, inner
    (33., 59.),  // 7 eye, low
    (6., 68.),   // 8 cheek
    (22., 86.),  // 9 jaw
    (41., 73.),  // 10 muzzle
    (44., 91.),  // 11 muzzle low
    (50., 100.), // 12 nose
    (50., 66.),  // 13 bridge
    (50., 52.),  // 14 stop
];
const FACETS: [[usize; 3]; 17] = [
    [0, 1, 3],
    [1, 2, 4],
    [2, 14, 4],
    [1, 4, 3],
    [3, 4, 5],
    [4, 14, 6],
    [4, 6, 5],
    [3, 5, 8],
    [5, 7, 8],
    [7, 6, 10],
    [8, 7, 9],
    [7, 10, 9],
    [6, 14, 13],
    [6, 13, 10],
    [9, 10, 11],
    [10, 13, 11],
    [11, 13, 12],
];
const TONES: [u32; 3] = [FG, STEEL, 0xa9acc9];
const LINES: [&str; 4] = ["Hello, hunter.", "Your laptop is glass. Everything real runs on the VM.", "Agents hunt while you sleep. You wake up to the story.", "Nothing here is a chat window."];

/// Paint the wolf at `t` seconds: every facet starts somewhere else, spinning, and lands in turn.
fn paint_wolf(b: Bounds<Pixels>, t: f32, window: &mut Window) {
    let s = f32::from(b.size.width.min(b.size.height)) / 100.0;
    let (ox, oy) = (f32::from(b.origin.x), f32::from(b.origin.y));
    let at = |x: f32, y: f32| point(px(ox + x * s), px(oy + y * s));
    for (i, f) in FACETS.iter().enumerate() {
        for m in 0..2 {
            let id = i * 2 + m;
            let e = out_quint(((t - 0.04 * id as f32) / 1.15).clamp(0.0, 1.0));
            if e <= 0.0 {
                continue;
            }
            let mirror = |(x, y): (f32, f32)| if m == 1 { (100.0 - x, y) } else { (x, y) };
            let v: Vec<(f32, f32)> = f.iter().map(|&k| mirror(POINTS[k])).collect();
            let (cx, cy) = (v.iter().map(|p| p.0).sum::<f32>() / 3.0, v.iter().map(|p| p.1).sum::<f32>() / 3.0);
            // where this facet comes from: the golden angle spreads them evenly round the mark
            let a = id as f32 * 2.399;
            let far = 150.0 + 90.0 * ((id as f32 * 0.618).fract());
            let spin = ((id % 5) as f32 - 2.0) * 0.9 * (1.0 - e);
            let (dx, dy) = (a.cos() * far * (1.0 - e), a.sin() * far * (1.0 - e));
            let mut pb = PathBuilder::fill();
            for (k, &(x, y)) in v.iter().enumerate() {
                // pulled in toward the centre a little so thin gaps separate the facets
                let (mut px_, mut py_) = (cx + (x - cx) * 0.9, cy + (y - cy) * 0.9);
                let (rx, ry) = (px_ - cx, py_ - cy);
                px_ = cx + rx * spin.cos() - ry * spin.sin() + dx;
                py_ = cy + rx * spin.sin() + ry * spin.cos() + dy;
                if k == 0 {
                    pb.move_to(at(px_, py_));
                } else {
                    pb.line_to(at(px_, py_));
                }
            }
            pb.close();
            if let Ok(path) = pb.build() {
                window.paint_path(path, alpha(TONES[id % 3], e));
            }
        }
    }
    // the eyes open last, in saffron
    let open = out_quint(((t - 1.7) / 0.5).clamp(0.0, 1.0));
    if open > 0.0 {
        let glow = 0.75 + 0.25 * (t * 2.2).sin();
        for m in 0..2 {
            let mut pb = PathBuilder::fill();
            for (k, &i) in [5usize, 6, 7].iter().enumerate() {
                let (x, y) = POINTS[i];
                let x = if m == 1 { 100.0 - x } else { x };
                let (x, y) = (50.0 + (x - 50.0) * 0.96, 56.0 + (y - 56.0) * (0.35 + 0.6 * open));
                if k == 0 {
                    pb.move_to(at(x, y));
                } else {
                    pb.line_to(at(x, y));
                }
            }
            pb.close();
            if let Ok(path) = pb.build() {
                window.paint_path(path, alpha(ACCENT, open * glow));
            }
        }
    }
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
            .child(card(2, "Meet the pack", "Every agent on the VM, what it is doing right now.", "take me home", w.done[2]).on_click(cx.listener(|this, _, _, cx| {
                this.close_welcome();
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
