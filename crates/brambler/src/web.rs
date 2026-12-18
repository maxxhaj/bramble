//! Preview: a small browser (WebKit, with the Web Inspector) for dev servers and
//! HTML artifacts on the VM, reached through a forwarded port.
//!
//! The page is a native view laid over the window, so it is hidden whenever
//! something of ours has to appear on top of it, and it stops above the dock.
//! Pages get no bridge back into the app.

use bramble_proto::{Artifact, ClientMsg};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::*;
use gpui_webview::WebView;

use crate::sys::Mode;
use crate::view::{STEEL, alpha, icon, keycap, ACCENT, BG, FAINT, FG, GREEN, LINE, MUTED, PANEL, PANEL_HI, UI};
use crate::Brambler;

pub struct Web {
    pub view: Option<Entity<WebView>>,
    pub address: Entity<InputState>,
    /// The page to show; loaded as soon as the view exists.
    pub url: String,
    /// A port whose tunnel is opening for this screen, and the path to show on it.
    pub waiting: Option<u16>,
    pub path: String,
    /// A page the VM asked us to show (JupyterLab), picked up after the event.
    pub jump: Option<(u16, String)>,
    /// What the VM called the page it pushed (shown next to the address).
    pub title: String,
    /// Text for the address bar, applied on the next render (setting it needs the window).
    pub show_address: Option<String>,
    /// Page zoom, and the modification time of the artifact on screen when last listed (reload when it changes).
    pub zoom: f32,
    pub shown_mtime: Option<i64>,
    /// Recent viewable files on the VM, and the URL they are served under.
    pub files: Option<(String, Vec<Artifact>)>,
    /// Newest artifact time already seen, the newest announced, and how many are unseen.
    pub seen: i64,
    announced: i64,
    pub fresh: usize,
    building: bool,
}

impl Web {
    pub fn new(address: Entity<InputState>) -> Self {
        Self { view: None, address, url: String::new(), waiting: None, path: String::new(), jump: None, title: String::new(), show_address: None, zoom: 1.0, shown_mtime: None, files: None, seen: 0, announced: 0, fresh: 0, building: false }
    }
}

/// What the address bar means: a bare port, or an http(s) address.
pub fn parse_address(text: &str) -> Result<Result<u16, String>, &'static str> {
    let t = text.trim();
    if let Ok(port) = t.trim_start_matches(':').parse::<u16>() {
        return if port > 0 { Ok(Ok(port)) } else { Err("that is not a port") };
    }
    if t.is_empty() || t.contains(char::is_whitespace) {
        return Err("type a port or a web address");
    }
    match t.split_once("://") {
        Some(("http" | "https", _)) => Ok(Err(t.to_string())),
        Some(_) => Err("only http and https pages open here"),
        None if t.starts_with("localhost") || t.starts_with("127.0.0.1") => Ok(Err(format!("http://{t}"))),
        None => Ok(Err(format!("https://{t}"))),
    }
}

/// A file path as part of a URL: everything but the plain characters escaped.
pub fn url_path(rel: &str) -> String {
    rel.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// The artifact server's port and the path of `rel` on it.
pub fn artifact_target(base: &str, rel: &str) -> Option<(u16, String)> {
    let (port, prefix) = base.strip_prefix("http://127.0.0.1:")?.split_once('/')?;
    Some((port.parse().ok()?, format!("{prefix}{}", url_path(rel))))
}

impl Brambler {
    /// While the preview is open, ask for the file list every couple of seconds: it is how a changed page is noticed.
    pub(crate) fn web_poll(&mut self) {
        if self.conn == crate::Conn::Online {
            self.list_artifacts();
        }
    }

    /// Reload the page when the artifact on screen was rewritten on the VM (an agent regenerating a report).
    pub(crate) fn web_autoreload(&mut self, cx: &mut Context<Self>) {
        let Some((_, items)) = &self.web.files else { return };
        let now = items.iter().find(|a| self.web.url.split(['?', '#']).next().map_or(false, |u| u.ends_with(&url_path(&a.rel)))).map(|a| a.mtime);
        if let (Some(old), Some(new)) = (self.web.shown_mtime, now) {
            if new != old {
                self.preview_script("location.reload()", cx);
            }
        }
        self.web.shown_mtime = now;
    }

    /// A file landed on the VM while you were elsewhere: say so once, and mark Artifacts in the left bar.
    pub(crate) fn web_news(&mut self) {
        let Some((_, items)) = &self.web.files else { return };
        let newest = items.iter().map(|a| a.mtime).max().unwrap_or(0);
        if self.mode == Mode::Web || self.web.seen == 0 {
            self.web.seen = newest;
            self.web.announced = newest;
            self.web.fresh = 0;
            return;
        }
        self.web.fresh = items.iter().filter(|a| a.mtime > self.web.seen).count();
        if newest > self.web.announced {
            self.web.announced = newest;
            if let Some(a) = items.iter().find(|a| a.mtime == newest) {
                let msg = format!("New {} in {}: {}", a.kind, a.project, a.rel.rsplit('/').next().unwrap_or(&a.rel));
                self.say(false, msg);
            }
        }
    }

    pub(crate) fn web_zoom(&mut self, by: f32, cx: &mut Context<Self>) {
        self.web.zoom = (self.web.zoom + by).clamp(0.5, 3.0);
        let z = self.web.zoom;
        self.preview_script(&format!("document.documentElement.style.zoom='{z}'"), cx);
    }

    pub(crate) fn list_artifacts(&mut self) {
        self.send(ClientMsg::Artifacts { days: 14, max: 80 });
    }

    fn open_artifact(&mut self, rel: &str, cx: &mut Context<Self>) {
        let Some((port, path)) = self.web.files.as_ref().and_then(|(base, _)| artifact_target(base, rel)) else {
            self.say(true, "the VM sent an artifact address this app does not understand".into());
            return;
        };
        self.preview_port(port, path, cx);
    }

    /// Show a VM port in the preview, forwarding it first if needed.
    pub(crate) fn preview_port(&mut self, port: u16, path: String, cx: &mut Context<Self>) {
        self.set_mode(Mode::Web);
        self.web.path = path;
        if self.web.waiting == Some(port) {
            return;
        }
        if port == crate::tunnel::PORT && self.pj.tunnel {
            return self.preview_url(format!("http://127.0.0.1:{port}/{}", self.web.path), cx);
        }
        match self.tunnels.get(&port).map(|t| t.1) {
            Some(local) => self.preview_url(format!("http://127.0.0.1:{local}/{}", self.web.path), cx),
            None => {
                self.web.waiting = Some(port);
                self.toggle_tunnel(port, cx);
            }
        }
    }

    pub(crate) fn preview_url(&mut self, url: String, cx: &mut Context<Self>) {
        self.web.url = url.clone();
        self.web.show_address = Some(url.clone());
        if let Some(v) = &self.web.view {
            v.update(cx, |v, cx| {
                v.load_url(&url);
                cx.notify();
            });
        }
    }

    pub(crate) fn preview_enter(&mut self, text: String, cx: &mut Context<Self>) {
        match parse_address(&text) {
            Ok(Ok(port)) => self.preview_port(port, String::new(), cx),
            Ok(Err(url)) => self.preview_url(url, cx),
            Err(e) => self.say(true, e.into()),
        }
    }

    fn preview_script(&mut self, script: &str, cx: &mut Context<Self>) {
        if let Some(v) = &self.web.view {
            let _ = v.read(cx).raw().evaluate_script(script);
        }
    }

    /// A preview asked for before the link was up starts once it is.
    pub(crate) fn start_waiting_preview(&mut self, cx: &mut Context<Self>) {
        if let Some((port, path)) = self.web.jump.take() {
            self.preview_port(port, path, cx);
        }
        if self.conn == crate::Conn::Online {
            if let Some(p) = self.web.waiting.filter(|p| !self.tunnels.contains_key(p)) {
                self.toggle_tunnel(p, cx);
            }
        }
    }

    /// Called every render: create the view on first use and keep it hidden
    /// unless the preview is on screen with nothing over it.
    pub(crate) fn sync_web(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.web.show_address.take() {
            self.web.address.update(cx, |s, cx| s.set_value(text, window, cx));
        }
        let want = self.mode == Mode::Web
            && !self.web.url.is_empty()
            && !self.drawer_open
            && !self.new_menu
            && self.palette.is_none()
            && self.boot.is_none()
            && self.confirm.is_none();
        match &self.web.view {
            Some(v) => {
                if v.read(cx).visible() != want {
                    v.update(cx, |v, cx| {
                        if want {
                            v.show();
                        } else {
                            // give the keyboard back before the page disappears
                            let _ = v.raw().focus_parent();
                            v.hide();
                        }
                        cx.notify();
                    });
                }
            }
            None if want && !self.web.building => {
                self.web.building = true;
                // building a native view is not something to do in the middle of a frame
                cx.defer_in(window, |this, window, cx| {
                    let builder = wry::WebViewBuilder::new().with_url(this.web.url.clone()).with_devtools(true);
                    match WebView::build(builder, window, cx) {
                        Ok(view) => this.web.view = Some(cx.new(|_| view)),
                        Err(e) => this.say(true, format!("the preview could not start: {e}")),
                    }
                    this.web.building = false;
                    cx.notify();
                });
            }
            None => {}
        }
    }

    /// Pages, images, PDFs and notebooks the VM changed lately, newest first.
    fn artifact_list(&self, cx: &mut Context<Self>) -> Div {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        let mut list = div().id("w-files").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().px(px(6.));
        match &self.web.files {
            None => list = list.child(div().p(px(6.)).text_size(px(11.)).text_color(rgb(FAINT)).child("looking...")),
            Some((_, items)) if items.is_empty() => {
                list = list.child(div().p(px(6.)).text_size(px(11.)).text_color(rgb(FAINT)).child("no pages, images, PDFs or notebooks changed in the last 14 days"))
            }
            Some((_, items)) => {
                for (i, a) in items.iter().enumerate() {
                    let rel = a.rel.clone();
                    let name = a.rel.rsplit('/').next().unwrap_or(&a.rel).to_string();
                    let ago = (now - a.mtime).max(0);
                    let ago = if ago < 3600 { format!("{}m", ago / 60) } else if ago < 86400 { format!("{}h", ago / 3600) } else { format!("{}d", ago / 86400) };
                    let on = self.web.url.ends_with(&url_path(&a.rel));
                    list = list.child(
                        div()
                            .id(ElementId::Name(format!("w-a{i}").into()))
                            .flex_none()
                            .h(px(36.))
                            .px(px(6.))
                            .flex()
                            .flex_col()
                            .justify_center()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .bg(if on { alpha(ACCENT, 0.16) } else { alpha(BG, 0.0) })
                            .hover(|d| d.bg(rgb(PANEL_HI)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_artifact(&rel, cx);
                                cx.notify();
                            }))
                            .child(div().truncate().text_size(px(11.)).text_color(rgb(if on { FG } else { MUTED })).child(name))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.))
                                    .text_size(px(9.5))
                                    .child(div().min_w_0().truncate().text_color(rgb(FAINT)).child(format!("{}  ·  {}  ·  {ago}", a.kind, a.project)))
                                    .children((a.kind == "notebook").then(|| {
                                        let full = format!("~/work/{}", a.rel);
                                        div().id(ElementId::Name(format!("w-j{i}").into())).flex_none().text_color(rgb(STEEL)).child("jupyter").on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.open_jupyter(full.clone());
                                            cx.notify();
                                        }))
                                    })),
                            ),
                    );
                }
            }
        }
        div()
            .w(px(240.))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(alpha(PANEL, 0.7))
            .border_r_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(12.))
                    .py(px(6.))
                    .child(div().text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(FAINT)).child("RECENT FILES"))
                    .child(div().id("w-refresh").cursor_pointer().child(icon("rotate-cw", 11., MUTED)).on_click(cx.listener(|this, _, _, _| this.list_artifacts()))),
            )
            .child(list)
    }


    /// What Artifacts shows before a page is open: everything new on the VM, grouped by project, newest first.
    fn artifact_gallery(&self, cx: &mut Context<Self>) -> Div {
        let now = crate::activity::now_s();
        let mut col = div().flex().flex_col().gap(px(4.)).max_w(px(900.));
        match &self.web.files {
            None => col = col.child(div().py(px(20.)).text_size(px(13.)).text_color(rgb(MUTED)).child("Looking...")),
            Some((_, items)) if items.is_empty() => {
                col = col.child(div().py(px(20.)).text_size(px(13.)).text_color(rgb(MUTED)).child("Nothing new in the last 14 days. Pages, images, PDFs and notebooks your agents write to an out or artifacts folder show up here by themselves."))
            }
            Some((_, items)) => {
                let mut projects: Vec<&str> = Vec::new();
                for a in items {
                    if !projects.contains(&a.project.as_str()) {
                        projects.push(a.project.as_str());
                    }
                }
                for (pi, p) in projects.iter().enumerate() {
                    col = col.child(div().mt(px(if pi == 0 { 0. } else { 14. })).mb(px(4.)).text_size(px(12.)).text_color(rgb(FAINT)).child(p.to_string()));
                    for (i, a) in items.iter().filter(|a| a.project == *p).take(8).enumerate() {
                        let rel = a.rel.clone();
                        let name = a.rel.rsplit('/').next().unwrap_or(&a.rel).to_string();
                        let new = a.mtime > self.web.seen.saturating_sub(1) && self.web.fresh > 0;
                        col = col.child(
                            div()
                                .id(ElementId::Name(format!("ag-{pi}-{i}").into()))
                                .h(px(40.))
                                .px(px(12.))
                                .flex()
                                .items_center()
                                .gap(px(12.))
                                .rounded(px(8.))
                                .cursor_pointer()
                                .hover(|d| d.bg(rgb(PANEL)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_artifact(&rel, cx);
                                    cx.notify();
                                }))
                                .child(div().w(px(8.)).flex_none().child(div().size(px(6.)).rounded_full().bg(if new { rgb(ACCENT) } else { alpha(BG, 0.0).into() })))
                                .child(div().flex_1().min_w_0().truncate().text_size(px(14.)).text_color(rgb(FG)).child(name))
                                .child(div().flex_none().font_family(crate::view::MONO).text_size(px(11.)).text_color(rgb(MUTED)).child(a.kind.clone()))
                                .child(div().flex_none().w(px(70.)).font_family(crate::view::MONO).text_size(px(11.)).text_color(rgb(FAINT)).child(crate::activity::age(a.mtime, now))),
                        );
                    }
                }
            }
        }
        div().flex_1().min_h_0().flex().flex_col().child(div().id("w-gallery").flex_1().min_h_0().overflow_y_scroll().px(px(24.)).py(px(18.)).child(col))
    }

    pub(crate) fn web_view(&self, cx: &mut Context<Self>) -> Div {
        let button = |id: &'static str, name: &'static str| {
            div()
                .id(id)
                .size(px(28.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|d| d.bg(rgb(PANEL_HI)))
                .child(icon(name, 14., MUTED))
        };
        let address = div()
            .flex_1()
            .min_w_0()
            .h(px(28.))
            .px(px(8.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .bg(rgb(BG))
            .border_1()
            .border_color(rgb(LINE))
            .text_size(px(11.5))
            .child(Input::new(&self.web.address).appearance(false));
        let bar = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(10.))
            .py(px(6.))
            .bg(alpha(PANEL, 0.9))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(self.files_tabs(cx))
            .children((!self.web.url.is_empty()).then(|| keycap("w-all", "All".into(), None, false, false).on_click(cx.listener(|this, _, _, cx| {
                this.web.url.clear();
                cx.notify();
            }))))
            .child(button("w-back", "arrow-left").on_click(cx.listener(|this, _, _, cx| this.preview_script("history.back()", cx))))
            .child(button("w-forward", "arrow-right").on_click(cx.listener(|this, _, _, cx| this.preview_script("history.forward()", cx))))
            .child(button("w-reload", "rotate-cw").on_click(cx.listener(|this, _, _, cx| this.preview_script("location.reload()", cx))))
            .child(address)
            .children((!self.web.title.is_empty()).then(|| div().flex_none().max_w(px(180.)).truncate().text_size(px(11.)).text_color(rgb(MUTED)).child(self.web.title.clone())))
            .child(button("w-zout", "minus").on_click(cx.listener(|this, _, _, cx| this.web_zoom(-0.1, cx))))
            .child(button("w-zin", "plus").on_click(cx.listener(|this, _, _, cx| this.web_zoom(0.1, cx))))
            .child(keycap("w-inspect", "inspect".into(), None, false, false).on_click(cx.listener(|this, _, _, cx| {
                if let Some(v) = &this.web.view {
                    v.read(cx).raw().open_devtools();
                }
            })))
            .child(keycap("w-out", "open in browser".into(), Some("cmd+shift+O".into()), false, false).on_click(cx.listener(|this, _, _, cx| {
                if !this.web.url.is_empty() {
                    cx.open_url(&this.web.url);
                }
            })));

        let bar = if self.web.url.is_empty() { div().flex_none().flex().items_center().px(px(14.)).py(px(8.)).border_b_1().border_color(rgb(LINE)).child(self.files_tabs(cx)) } else { bar };
        let mut ports = div().flex_none().flex().flex_wrap().gap(px(5.)).px(px(10.)).py(px(6.));
        let mut open: Vec<_> = self.ports.iter().filter(|p| p.port != 22 && p.port != 53).collect();
        open.sort_by_key(|p| p.port);
        for p in &open {
            let port = p.port;
            let on = self.tunnels.get(&port).map_or(false, |t| self.web.url.ends_with(&format!(":{}", t.1)));
            ports = ports.child(
                div()
                    .id(ElementId::Name(format!("w-p{port}").into()))
                    .h(px(22.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .bg(if on { alpha(ACCENT, 0.2) } else { alpha(PANEL_HI, 0.9) })
                    .hover(|d| d.bg(rgb(LINE)))
                    .text_size(px(10.5))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.preview_port(port, String::new(), cx);
                        cx.notify();
                    }))
                    .child(div().text_color(rgb(if self.tunnels.contains_key(&port) { GREEN } else { FG })).child(format!(":{port}")))
                    .child(div().text_color(rgb(FAINT)).child(p.process.clone())),
            );
        }

        let gallery = self.artifact_gallery(cx);
        let page = match &self.web.view {
            Some(v) if !self.web.url.is_empty() => div().flex_1().min_h_0().child(v.clone()),
            _ => gallery,
        };
        // the native view cannot be drawn over, so it ends above the dock
        let main = div().flex_1().min_w_0().h_full().flex().flex_col().child(ports).child(page);
        let side = (self.win_w >= 900.0 && !self.web.url.is_empty()).then(|| self.artifact_list(cx));
        div()
            .size_full()
            .flex()
            .flex_col()
            .pb(px(8.))
            .font_family(UI)
            .child(bar)
            .child(div().flex_1().min_h_0().flex().children(side).child(main))
    }
}

#[cfg(test)]
mod tests {
    use super::{artifact_target, parse_address};

    #[test]
    fn artifact_urls() {
        assert_eq!(artifact_target("http://127.0.0.1:8421/tok/", "a b/out/x#1.html"), Some((8421, "tok/a%20b/out/x%231.html".into())));
        assert_eq!(artifact_target("https://elsewhere/", "x"), None);
    }

    #[test]
    fn addresses() {
        assert_eq!(parse_address("8421"), Ok(Ok(8421)));
        assert_eq!(parse_address(":3000"), Ok(Ok(3000)));
        assert_eq!(parse_address("localhost:3000/x"), Ok(Err("http://localhost:3000/x".into())));
        assert_eq!(parse_address("example.com"), Ok(Err("https://example.com".into())));
        assert!(parse_address("file:///etc/passwd").is_err());
        assert!(parse_address("javascript:alert(1) x").is_err());
        assert!(parse_address("0").is_err());
    }
}
