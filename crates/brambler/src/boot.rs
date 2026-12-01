//! Cold boot, the way a console does it: the app boots *into the VM*. Every
//! line is a real event (ssh dial, link, handshake, vitals, sessions); the
//! screen holds until the machine answered, then hands over to the grid.

use std::time::{Duration, Instant};

use gpui_kit::*;

use crate::view::{alpha, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MONO, MUTED, RED, SERIF_D};
use crate::Brambler;

pub struct Boot {
    pub start: Instant,
    /// (seconds since start, text, state) — state: 0 pending, 1 ok, 2 failed
    pub lines: Vec<(f32, String, u8)>,
    pub steps: u8,
    seen: u8,
    pub done_at: Option<Instant>,
}

pub const TOTAL_STEPS: u8 = 6;
const MIN_SHOW: f32 = 1.6;

impl Boot {
    pub fn new(host: &str) -> Self {
        let mut b = Boot { start: Instant::now(), lines: Vec::new(), steps: 0, seen: 0, done_at: None };
        b.log("bramble os 0.1 / cold boot on this mac".to_string(), 1);
        b.log(format!("route: ssh {host} -> brambled bridge"), 1);
        b
    }

    pub fn log(&mut self, text: String, state: u8) {
        let t = self.start.elapsed().as_secs_f32();
        // the previous pending line resolves when the next event arrives
        if let Some(last) = self.lines.last_mut() {
            if last.2 == 0 && state != 2 {
                last.2 = 1;
            }
        }
        self.lines.push((t, text, state));
    }

    /// A boot stage (bit 0..5), logged once however often the event repeats.
    pub fn step(&mut self, bit: u8, text: String) {
        if self.seen & (1 << bit) != 0 {
            return;
        }
        self.seen |= 1 << bit;
        self.steps = (self.steps + 1).min(TOTAL_STEPS);
        self.log(text, 0);
    }

    /// Ready to hand over: the machine answered and the screen was seen.
    pub fn ready(&self) -> bool {
        let t = self.start.elapsed().as_secs_f32();
        // all stages seen, or the VM shook hands and 5 s passed (a slow list never blocks the boot)
        (self.steps >= TOTAL_STEPS && t >= MIN_SHOW) || (self.seen & 0b100 != 0 && t >= 5.0)
    }
}

impl Brambler {
    /// Repaint ~30 fps while booting so the cursor and bar move.
    pub(crate) fn boot_ticker(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(33)).await;
            let alive = this
                .update(cx, |app, cx| {
                    if let Some(b) = &mut app.boot {
                        if b.ready() && b.done_at.is_none() {
                            b.log("handing over to the grid".into(), 1);
                            if std::env::var("BRAMBLER_LOG").is_ok() {
                                eprintln!("[brambler] boot handed over after {:.2}s, {}/{} stages", b.start.elapsed().as_secs_f32(), b.steps, TOTAL_STEPS);
                            }
                            b.done_at = Some(Instant::now());
                        }
                        if b.done_at.map_or(false, |d| d.elapsed() > Duration::from_millis(450)) {
                            app.boot = None;
                        }
                        cx.notify();
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
            if !alive {
                break;
            }
        })
    }

    pub(crate) fn boot_view(&self) -> Div {
        let Some(b) = &self.boot else { return div() };
        let t = b.start.elapsed().as_secs_f32();
        let frac = (b.steps as f32 / TOTAL_STEPS as f32).min(1.0);
        let fade = b.done_at.map_or(1.0, |d| (1.0 - d.elapsed().as_secs_f32() / 0.45).clamp(0.0, 1.0));
        let blink = (t * 2.2) as u32 % 2 == 0;
        let mut log = div().flex().flex_col().gap(px(3.)).font_family(MONO).text_size(px(12.5));
        let n = b.lines.len();
        for (i, (at, text, st)) in b.lines.iter().enumerate().skip(n.saturating_sub(14)) {
            let (tag, c) = match st {
                1 => ("  OK  ", GREEN),
                2 => (" FAIL ", RED),
                _ => (" .... ", AMBER),
            };
            let last = i + 1 == n;
            log = log.child(
                div()
                    .flex()
                    .gap(px(14.))
                    .child(div().w(px(78.)).flex_none().text_color(rgb(FAINT)).child(format!("[{at:>7.3}]")))
                    .child(div().flex_1().min_w_0().truncate().text_color(rgb(if last { FG } else { MUTED })).child(text.clone()))
                    .child(div().flex_none().px(px(4.)).border_1().border_color(alpha(c, 0.6)).text_color(rgb(c)).child(tag))
                    .children((last && *st == 0 && blink).then(|| div().w(px(8.)).h(px(15.)).bg(rgb(FG)))),
            );
        }
        let host = if self.server.is_empty() { self.host.clone() } else { self.server.clone() };
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(alpha(BG, fade))
            .opacity(fade)
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(720.))
                    .flex()
                    .flex_col()
                    .gap(px(22.))
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .justify_between()
                            .child(div().font_family(SERIF_D).text_size(px(92.)).line_height(px(92.)).text_color(rgb(FG)).child("bramble"))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_end()
                                    .gap(px(4.))
                                    .child(crate::view::label("remote os", FAINT))
                                    .child(crate::view::label(&format!("target / {host}"), MUTED)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(div().w_full().h(px(2.)).bg(rgb(LINE)).child(div().h_full().w(relative(frac)).bg(rgb(ACCENT))))
                            .child(div().flex().justify_between().child(crate::view::label(&format!("vm link {}/{}", b.steps, TOTAL_STEPS), FAINT)).child(crate::view::label(if b.done_at.is_some() { "ready" } else { "booting" }, if b.done_at.is_some() { GREEN } else { AMBER }))),
                    )
                    .child(div().min_h(px(300.)).child(log))
                    .child(crate::view::label("any key or click skips", FAINT)),
            )
    }
}
