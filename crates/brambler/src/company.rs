//! The "company" on Home: each open task with its lead, how many workers it has, and the last thing it did,
//! plus the mesh messages that belong to a task (context "bramble-task-N"), shown inside that task.

use bramble_proto::{AgentStatus, MeshMsg, Role, RunInfo, TaskInfo, TaskState};
use gpui_kit::*;

use crate::view::{alpha, ACCENT, AMBER, FAINT, FG, LINE, MUTED, RED, UI};
use crate::Brambler;

impl Brambler {
    /// The lead run of a task and how many workers it has going.
    pub(crate) fn crew(&self, t: &TaskInfo) -> (Option<&RunInfo>, usize) {
        let mine = |r: &&RunInfo| r.task == Some(t.id) || t.runs.contains(&r.id);
        let lead = self.runs.iter().filter(mine).find(|r| r.role == Role::Lead);
        let workers = self.runs.iter().filter(mine).filter(|r| r.role == Role::Worker && r.alive).count();
        (lead, workers)
    }

    /// Mesh messages for one task, oldest first.
    pub(crate) fn task_mail(&self, id: u32) -> Vec<&MeshMsg> {
        let ctx = format!("bramble-task-{id}");
        let mut v: Vec<&MeshMsg> = self.mesh.recent.iter().filter(|m| m.context == ctx).collect();
        v.sort_by_key(|m| m.at);
        v
    }

    /// "lead" or "lead + 2 workers", for the task rows.
    pub(crate) fn crew_label(&self, t: &TaskInfo) -> String {
        let crew = match self.crew(t) {
            (Some(_), 0) => "lead".to_string(),
            (Some(_), n) => format!("lead + {n} worker{}", if n == 1 { "" } else { "s" }),
            (None, _) => String::new(),
        };
        // who started it (server 38+); tasks from before that show nothing
        match self.task_by.get(&t.id) {
            Some(by) if crew.is_empty() => format!("by {by}"),
            Some(by) => format!("{crew} · by {by}"),
            None => crew,
        }
    }

    pub(crate) fn mail_view(&self, id: u32) -> Option<Div> {
        let mail = self.task_mail(id);
        if mail.is_empty() {
            return None;
        }
        let mut col = div().flex().flex_col().gap(px(4.)).p(px(10.)).rounded(px(6.)).border_1().border_color(rgb(LINE)).child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("messages for this task"));
        for m in mail.iter().rev().take(6).rev() {
            let who = if m.from.is_empty() { "you".to_string() } else { m.from.clone() };
            col = col.child(div().flex().gap(px(8.)).text_size(px(11.)).child(div().flex_none().text_color(rgb(MUTED)).child(who)).child(div().flex_1().min_w_0().text_color(rgb(FG)).child(m.text.chars().take(240).collect::<String>())));
        }
        Some(col)
    }

    /// Home strip: open leads and what they are up to. Hidden when nobody is working.
    pub(crate) fn company_view(&self, cx: &mut Context<Self>) -> Option<Div> {
        let open: Vec<&TaskInfo> = self.tasks.iter().filter(|t| !matches!(t.state, TaskState::Merged | TaskState::Discarded) && self.crew(t).0.is_some()).collect();
        if open.is_empty() {
            return None;
        }
        let mut col = div().flex().flex_col().gap(px(2.)).child(div().text_size(px(11.)).text_color(rgb(FAINT)).pb(px(4.)).child(format!("company · {} open", open.len())));
        for t in open {
            let id = t.id;
            let (lead, _) = self.crew(t);
            let lead_id = lead.map(|r| r.id);
            let (c, st) = match t.state {
                TaskState::NeedsYou => (RED, "needs you"),
                TaskState::Working => (ACCENT_BLUE, "working"),
                _ => (AMBER, "review"),
            };
            let said = lead
                .map(|r| if !r.activity.is_empty() { r.activity.clone() } else if r.status == AgentStatus::Idle { "idle".into() } else { String::new() })
                .unwrap_or_default();
            let last_mail = self.task_mail(id).last().map(|m| m.text.chars().take(80).collect::<String>());
            col = col.child(
                div()
                    .id(ElementId::Name(format!("co-{id}").into()))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h(px(28.))
                    .px(px(4.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|d| d.bg(alpha(ACCENT, 0.08)))
                    // the lead's own transcript; with no lead on record, the task's diff
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(run) = lead_id {
                            this.go(crate::View::Run(run));
                        } else {
                            this.set_mode(crate::sys::Mode::Git);
                            this.git.file = None;
                            this.git.task = Some((id, Vec::new()));
                            this.send(bramble_proto::ClientMsg::GetDiff { task: id });
                        }
                        cx.notify();
                    }))
                    .child(div().size(px(7.)).flex_none().rounded_full().bg(rgb(c)))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(rgb(FG)).child(t.title.clone()))
                    .child(div().flex_none().text_size(px(11.)).text_color(rgb(FAINT)).child(self.crew_label(t)))
                    .child(div().flex_none().max_w(px(220.)).truncate().text_size(px(11.)).text_color(rgb(MUTED)).child(last_mail.unwrap_or(said)))
                    .child(div().flex_none().text_size(px(11.)).text_color(rgb(c)).child(st)),
            );
        }
        Some(col.font_family(UI))
    }
}

const ACCENT_BLUE: u32 = 0x58a6ff;
