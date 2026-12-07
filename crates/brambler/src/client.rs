//! Client: an API tester and a database client. Both run on the VM, so
//! `localhost` means the VM's dev servers and databases.

use std::rc::Rc;

use bramble_proto::ClientMsg;
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::*;

use crate::view::{STEEL, alpha, keycap, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MONO, MUTED, PANEL, PANEL_HI, RED, UI};
use crate::Brambler;

const METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];
const COL_W: f32 = 180.0;

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Http,
    Sql,
}

pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub truncated: bool,
    pub ms: u32,
    pub error: Option<String>,
}

pub struct Rows {
    pub columns: Vec<String>,
    pub rows: Rc<Vec<Vec<Option<String>>>>,
    pub affected: u64,
    pub truncated: bool,
    pub ms: u32,
    pub error: Option<String>,
}

pub struct Client {
    pub tab: Tab,
    method: usize,
    pub url: Entity<InputState>,
    pub headers: Entity<TextareaState>,
    pub body: Entity<TextareaState>,
    pub reply: Option<Reply>,
    raw: bool,
    sent: Option<u32>,
    /// ponytail: history and connections live for this run only; a file in
    /// ~/.config/bramble when they need to survive restarts (mind passwords in URLs)
    history: Vec<(usize, String)>,
    pub db: Entity<InputState>,
    pub sql: Entity<TextareaState>,
    pub result: Option<Rows>,
    tables: Vec<String>,
    asked: Option<u32>,
    asked_tables: Option<u32>,
    pub connections: Vec<String>,
}

impl Client {
    pub fn new(window: &mut Window, cx: &mut Context<Brambler>) -> Self {
        fn area(ph: &'static str, window: &mut Window, cx: &mut Context<Brambler>) -> Entity<TextareaState> {
            cx.new(|cx| TextareaState::new(window, cx).placeholder(ph))
        }
        fn line(ph: &'static str, window: &mut Window, cx: &mut Context<Brambler>) -> Entity<InputState> {
            cx.new(|cx| InputState::new(window, cx).placeholder(ph))
        }
        Self {
            tab: Tab::Http,
            method: 0,
            url: line("http://localhost:3000/api  (runs on the VM)", window, cx),
            headers: area("Header: value, one per line", window, cx),
            body: area("request body", window, cx),
            reply: None,
            raw: false,
            sent: None,
            history: Vec::new(),
            db: line("~/work/app.db  or  postgres://user@localhost/db", window, cx),
            sql: area("select * from ...   (cmd+enter runs)", window, cx),
            result: None,
            tables: Vec::new(),
            asked: None,
            asked_tables: None,
            connections: Vec::new(),
        }
    }
}

/// "Name: value" lines; anything without a colon is skipped.
pub fn parse_headers(text: &str) -> Vec<(String, String)> {
    text.lines().filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).filter(|(k, _)| !k.is_empty()).collect()
}

/// JSON laid out with two-space indents; anything else as it came.
pub fn pretty(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body).ok().and_then(|v| serde_json::to_string_pretty(&v).ok()).unwrap_or_else(|| body.to_string())
}

fn tables_sql(db: &str) -> &'static str {
    if db.starts_with("postgres://") || db.starts_with("postgresql://") {
        "select table_schema || '.' || table_name from information_schema.tables where table_schema not in ('pg_catalog','information_schema') order by 1"
    } else {
        "select name from sqlite_master where type in ('table','view') order by 1"
    }
}

impl Brambler {
    fn client_id(&mut self) -> u32 {
        self.next_exec += 1;
        self.next_exec
    }

    pub(crate) fn send_request(&mut self, cx: &mut Context<Self>) {
        let url = self.client.url.read(cx).value().trim().to_string();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            self.say(true, "the address must start with http:// or https://".into());
            return;
        }
        let headers = parse_headers(&self.client.headers.read(cx).value());
        let body = self.client.body.read(cx).value().to_string().into_bytes();
        let method = METHODS[self.client.method].to_string();
        let id = self.client_id();
        self.client.sent = Some(id);
        self.client.history.retain(|h| *h != (self.client.method, url.clone()));
        self.client.history.insert(0, (self.client.method, url.clone()));
        self.client.history.truncate(40);
        self.send(ClientMsg::Http { id, method, url, headers, body, timeout_ms: 30_000 });
    }

    pub(crate) fn on_http(&mut self, id: u32, reply: Reply) {
        if self.client.sent == Some(id) {
            self.client.sent = None;
            self.client.reply = Some(reply);
        }
    }

    pub(crate) fn run_sql(&mut self, cx: &mut Context<Self>) {
        let db = self.client.db.read(cx).value().trim().to_string();
        let sql = self.client.sql.read(cx).value().trim().to_string();
        if db.is_empty() || sql.is_empty() {
            self.say(true, "choose a database and write a statement".into());
            return;
        }
        let id = self.client_id();
        self.client.asked = Some(id);
        self.send(ClientMsg::DbQuery { id, db: db.clone(), sql, max_rows: 5000 });
        self.load_tables(db);
    }

    fn load_tables(&mut self, db: String) {
        if !self.client.connections.contains(&db) {
            self.client.connections.insert(0, db.clone());
        }
        let id = self.client_id();
        self.client.asked_tables = Some(id);
        self.send(ClientMsg::DbQuery { id, sql: tables_sql(&db).into(), db, max_rows: 1000 });
    }

    pub(crate) fn on_db(&mut self, id: u32, r: Rows) {
        if self.client.asked_tables == Some(id) {
            self.client.asked_tables = None;
            self.client.tables = r.rows.iter().filter_map(|row| row.first().cloned().flatten()).collect();
        } else if self.client.asked == Some(id) {
            self.client.asked = None;
            self.client.result = Some(r);
        }
    }

    pub(crate) fn client_view(&self, cx: &mut Context<Self>) -> Div {
        let c = &self.client;
        let tab = |id: &'static str, name: &'static str, t: Tab| {
            keycap(id, name.into(), None, c.tab == t, false).on_click(cx.listener(move |this, _, _, cx| {
                this.client.tab = t;
                cx.notify();
            }))
        };
        let head = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(14.))
            .py(px(8.))
            .bg(alpha(PANEL, 0.9))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(tab("c-http", "api", Tab::Http))
            .child(tab("c-sql", "database", Tab::Sql))
            .child(div().ml(px(8.)).text_size(px(10.5)).text_color(rgb(FAINT)).child("requests and queries run on the VM"));
        let body = match c.tab {
            Tab::Http => self.http_view(cx),
            Tab::Sql => self.sql_view(cx),
        };
        div().size_full().flex().flex_col().pb(px(8.)).font_family(UI).child(head).child(div().flex_1().min_h_0().flex().child(body))
    }

    fn http_view(&self, cx: &mut Context<Self>) -> Div {
        let c = &self.client;
        let box_ = || div().rounded(px(6.)).bg(rgb(BG)).border_1().border_color(rgb(LINE)).px(px(8.)).py(px(5.)).text_size(px(11.5)).font_family(MONO);
        let method = div()
            .id("c-method")
            .flex_none()
            .w(px(78.))
            .h(px(30.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .bg(alpha(ACCENT, 0.14))
            .cursor_pointer()
            .hover(|d| d.bg(alpha(ACCENT, 0.24)))
            .text_size(px(11.5))
            .text_color(rgb(FG))
            .on_click(cx.listener(|this, _, _, cx| {
                this.client.method = (this.client.method + 1) % METHODS.len();
                cx.notify();
            }))
            .child(METHODS[c.method]);
        let send = keycap("c-send", if c.sent.is_some() { "sending...".into() } else { "send".into() }, Some("enter".into()), true, false).on_click(cx.listener(|this, _, _, cx| {
            this.send_request(cx);
            cx.notify();
        }));
        let request = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .child(div().flex().gap(px(6.)).items_center().child(method).child(box_().flex_1().h(px(30.)).flex().items_center().child(Input::new(&c.url).appearance(false))).child(send))
            .child(div().text_size(px(10.)).text_color(rgb(FAINT)).child("HEADERS"))
            .child(box_().h(px(90.)).child(Textarea::new(&c.headers).appearance(false).h_full()))
            .child(div().text_size(px(10.)).text_color(rgb(FAINT)).child("BODY"))
            .child(box_().flex_1().min_h(px(80.)).child(Textarea::new(&c.body).appearance(false).h_full()));

        let mut history = div().id("c-hist").flex_none().w(px(if self.win_w > 900. { 230. } else { 130. })).h_full().overflow_y_scroll().p(px(6.)).border_r_1().border_color(rgb(LINE)).bg(alpha(PANEL, 0.6)).child(div().px(px(6.)).py(px(4.)).text_size(px(10.)).text_color(rgb(FAINT)).child("HISTORY"));
        if c.history.is_empty() {
            history = history.child(div().px(px(6.)).text_size(px(10.5)).text_color(rgb(FAINT)).child("requests you send show up here"));
        }
        for (i, (m, url)) in c.history.iter().enumerate() {
            let (m, url) = (*m, url.clone());
            history = history.child(
                div()
                    .id(ElementId::Name(format!("c-h{i}").into()))
                    .h(px(26.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(PANEL_HI)))
                    .text_size(px(10.5))
                    .child(div().w(px(46.)).flex_none().text_color(rgb(STEEL)).child(METHODS[m]))
                    .child(div().min_w_0().truncate().text_color(rgb(MUTED)).child(url.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.client.method = m;
                        this.client.url.update(cx, |s, cx| s.set_value(url.clone(), window, cx));
                        cx.notify();
                    })),
            );
        }

        let mut response = div().flex_1().min_w_0().flex().flex_col().border_l_1().border_color(rgb(LINE));
        match &c.reply {
            None => response = response.child(div().p(px(14.)).text_size(px(11.)).text_color(rgb(FAINT)).child(if c.sent.is_some() { "waiting for the reply..." } else { "the reply shows here" })),
            Some(r) if r.status == 0 => response = response.child(div().m(px(12.)).p(px(10.)).rounded(px(6.)).bg(alpha(RED, 0.12)).text_size(px(11.)).text_color(rgb(RED)).child(r.error.clone().unwrap_or_else(|| "the request failed".into()))),
            Some(r) => {
                let col = match r.status {
                    200..=299 => GREEN,
                    300..=399 => STEEL,
                    400..=499 => AMBER,
                    _ => RED,
                };
                let ctype = r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type")).map(|h| h.1.clone()).unwrap_or_default();
                let url = c.url.read(cx).value().to_string();
                let local = crate::apps::loopback_target(&url).filter(|_| ctype.contains("html"));
                let text = if c.raw { r.body.clone() } else { pretty(&r.body) };
                let mut bar = div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(8.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(div().px(px(7.)).py(px(2.)).rounded(px(5.)).bg(alpha(col, 0.18)).text_size(px(11.)).text_color(rgb(col)).child(r.status.to_string()))
                    .child(div().text_size(px(10.5)).text_color(rgb(MUTED)).child(format!("{} ms  ·  {}{}", r.ms, crate::view::human_bytes(r.body.len() as u64), if r.truncated { "  ·  cut at 8 MB" } else { "" })))
                    .child(div().flex_1())
                    .child(keycap("c-raw", if c.raw { "raw".into() } else { "pretty".into() }, None, false, false).on_click(cx.listener(|this, _, _, cx| {
                        this.client.raw = !this.client.raw;
                        cx.notify();
                    })));
                if let Some((port, path)) = local {
                    bar = bar.child(keycap("c-view", "preview".into(), None, false, false).on_click(cx.listener(move |this, _, _, cx| {
                        this.preview_port(port, path.clone(), cx);
                        cx.notify();
                    })));
                }
                let mut heads = div().flex_none().flex().flex_col().px(px(12.)).py(px(6.)).border_b_1().border_color(rgb(LINE)).font_family(MONO).text_size(px(10.5));
                for (k, v) in r.headers.iter().take(30) {
                    heads = heads.child(div().flex().gap(px(8.)).child(div().flex_none().text_color(rgb(FAINT)).child(format!("{k}:"))).child(div().min_w_0().truncate().text_color(rgb(MUTED)).child(v.clone())));
                }
                let lines: Rc<Vec<SharedString>> = Rc::new(text.lines().map(|l| SharedString::from(l.replace('\t', "    "))).collect());
                let n = lines.len();
                let body = uniform_list("c-body", n, move |range, _, _| range.map(|i| div().h(px(16.)).px(px(12.)).whitespace_nowrap().text_color(rgb(FG)).child(lines[i].clone())).collect()).size_full();
                response = response.child(bar).child(heads).child(div().flex_1().min_h_0().font_family(MONO).text_size(px(11.)).child(body));
            }
        }
        div().size_full().flex().child(history).child(request).child(response)
    }

    fn sql_view(&self, cx: &mut Context<Self>) -> Div {
        let c = &self.client;
        let box_ = || div().rounded(px(6.)).bg(rgb(BG)).border_1().border_color(rgb(LINE)).px(px(8.)).py(px(5.)).text_size(px(11.5)).font_family(MONO);

        let mut side = div().id("c-tables").flex_none().w(px(if self.win_w > 900. { 230. } else { 130. })).h_full().overflow_y_scroll().p(px(6.)).border_r_1().border_color(rgb(LINE)).bg(alpha(PANEL, 0.6));
        side = side.child(div().px(px(6.)).py(px(4.)).text_size(px(10.)).text_color(rgb(FAINT)).child("CONNECTIONS"));
        for (i, db) in c.connections.iter().enumerate() {
            let db = db.clone();
            side = side.child(
                div()
                    .id(ElementId::Name(format!("c-db{i}").into()))
                    .h(px(24.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(PANEL_HI)))
                    .text_size(px(10.5))
                    .text_color(rgb(MUTED))
                    .child(div().min_w_0().truncate().child(db.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.client.db.update(cx, |s, cx| s.set_value(db.clone(), window, cx));
                        this.load_tables(db.clone());
                        cx.notify();
                    })),
            );
        }
        side = side.child(div().px(px(6.)).pt(px(10.)).pb(px(4.)).text_size(px(10.)).text_color(rgb(FAINT)).child("TABLES"));
        if c.tables.is_empty() {
            side = side.child(div().px(px(6.)).text_size(px(10.5)).text_color(rgb(FAINT)).child("run a statement to list them"));
        }
        for (i, t) in c.tables.iter().enumerate() {
            let t = t.clone();
            side = side.child(
                div()
                    .id(ElementId::Name(format!("c-t{i}").into()))
                    .h(px(22.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(PANEL_HI)))
                    .text_size(px(10.5))
                    .text_color(rgb(FG))
                    .child(div().min_w_0().truncate().child(t.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let q = format!("select * from {t} limit 200");
                        this.client.sql.update(cx, |s, cx| s.set_value(q, window, cx));
                        this.run_sql(cx);
                        cx.notify();
                    })),
            );
        }

        let run = keycap("c-run", if c.asked.is_some() { "running...".into() } else { "run".into() }, Some("cmd+enter".into()), true, false).on_click(cx.listener(|this, _, _, cx| {
            this.run_sql(cx);
            cx.notify();
        }));
        let editor = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(div().flex().gap(px(6.)).items_center().child(box_().flex_1().h(px(30.)).flex().items_center().child(Input::new(&c.db).appearance(false))).child(run))
            .child(box_().h(px(120.)).child(Textarea::new(&c.sql).appearance(false).h_full()));

        let mut result = div().flex_1().min_h_0().flex().flex_col();
        match &c.result {
            None => result = result.child(div().p(px(14.)).text_size(px(11.)).text_color(rgb(FAINT)).child("results show here. the last statement's result comes back.")),
            Some(r) if r.error.is_some() => result = result.child(div().m(px(12.)).p(px(10.)).rounded(px(6.)).bg(alpha(RED, 0.12)).text_size(px(11.)).text_color(rgb(RED)).child(r.error.clone().unwrap_or_default())),
            Some(r) if r.columns.is_empty() => result = result.child(div().p(px(14.)).text_size(px(11.5)).text_color(rgb(GREEN)).child(format!("{} rows changed  ·  {} ms", r.affected, r.ms))),
            Some(r) => {
                let ncol = r.columns.len();
                let width = ncol as f32 * COL_W + 24.0;
                let cell = |text: Option<String>| match text {
                    Some(t) => div().w(px(COL_W)).flex_none().pr(px(10.)).truncate().text_color(rgb(FG)).child(t),
                    None => div().w(px(COL_W)).flex_none().pr(px(10.)).text_color(rgb(FAINT)).italic().child("NULL"),
                };
                let mut header = div().flex_none().flex().h(px(26.)).items_center().px(px(12.)).bg(rgb(PANEL_HI)).border_b_1().border_color(rgb(LINE));
                for name in &r.columns {
                    header = header.child(div().w(px(COL_W)).flex_none().pr(px(10.)).truncate().font_weight(FontWeight::SEMIBOLD).text_color(rgb(MUTED)).child(name.clone()));
                }
                let rows = r.rows.clone();
                let n = rows.len();
                let grid = uniform_list("c-grid", n, move |range, _, _| {
                    range
                        .map(|i| {
                            let mut line = div().flex().h(px(22.)).items_center().px(px(12.)).border_b_1().border_color(alpha(LINE, 0.5));
                            for v in rows[i].iter().take(ncol) {
                                line = line.child(cell(v.clone()));
                            }
                            line
                        })
                        .collect()
                })
                .size_full();
                result = result
                    .child(div().id("c-wide").flex_1().min_h_0().overflow_x_scroll().font_family(MONO).text_size(px(11.)).child(div().w(px(width)).h_full().flex().flex_col().child(header).child(div().flex_1().min_h_0().child(grid))))
                    .child(div().flex_none().px(px(12.)).py(px(5.)).border_t_1().border_color(rgb(LINE)).text_size(px(10.5)).text_color(rgb(if r.truncated { AMBER } else { FAINT })).child(format!("{n} rows  ·  {} ms{}", r.ms, if r.truncated { "  ·  cut at 5000" } else { "" })));
            }
        }
        div().size_full().flex().child(side).child(div().flex_1().min_w_0().flex().flex_col().child(editor).child(result))
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_headers, pretty};

    #[test]
    fn headers_and_json() {
        assert_eq!(parse_headers("A: 1\nbad\n Content-Type : text/x \n"), vec![("A".into(), "1".into()), ("Content-Type".into(), "text/x".into())]);
        assert_eq!(pretty("{\"a\":[1]}"), "{\n  \"a\": [\n    1\n  ]\n}");
        assert_eq!(pretty("<p>hi"), "<p>hi");
    }
}
