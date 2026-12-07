//! Race board: `/best 3 task` starts three hunts on one prompt. Here they stand side by side, with how big
//! each change is, and one tap keeps the winner (merge) and throws the others away.

use bramble_proto::*;
use gpui_kit::*;

use crate::view::{alpha, keycap, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MONO, MUTED, PANEL, RED, UI};
use crate::Brambler;

/// "fix the bug (race 2/3)" -> ("fix the bug", 2, 3)
pub fn split_title(t: &str) -> Option<(&str, u32, u32)> {
    let t = t.trim_end();
    let open = t.rfind(" (race ")?;
    let inner = t[open + 7..].strip_suffix(')')?;
    let (k, n) = inner.split_once('/')?;
    Some((&t[..open], k.parse().ok()?, n.parse().ok()?))
}

/// Open races: tasks sharing a title stem, newest race first; each with its contestants in order.
pub fn groups(tasks: &[TaskInfo]) -> Vec<(String, Vec<&TaskInfo>)> {
    let mut out: Vec<(String, Vec<&TaskInfo>)> = vec![];
    for t in tasks {
        let Some((stem, _, _)) = split_title(&t.title) else { continue };
        match out.iter_mut().find(|(s, v)| s == stem && v[0].repo == t.repo) {
            Some((_, v)) => v.push(t),
            None => out.push((stem.to_string(), vec![t])),
        }
    }
    for (_, v) in &mut out {
        v.sort_by_key(|t| split_title(&t.title).map_or(0, |x| x.1));
    }
    out.retain(|(_, v)| v.iter().any(|t| !matches!(t.state, TaskState::Merged | TaskState::Discarded)));
    out.sort_by_key(|(_, v)| std::cmp::Reverse(v.iter().map(|t| t.created_at).max()));
    out
}

/// The leanest finished contestant: the smallest change among those ready for review.
pub fn leanest(v: &[&TaskInfo]) -> Option<TaskId> {
    v.iter().filter(|t| t.state == TaskState::Review).min_by_key(|t| t.added + t.removed).map(|t| t.id)
}

impl Brambler {
    /// After a merge was asked for: when the winner shows as merged, drop the rest; if it did not merge, drop nothing.
    pub(crate) fn race_settle(&mut self) {
        let Some((win, losers)) = self.race_keep.clone() else { return };
        match self.tasks.iter().find(|t| t.id == win).map(|t| t.state) {
            Some(TaskState::Merged) | None => {
                self.race_keep = None;
                for l in losers {
                    self.send(ClientMsg::TaskAction { task: l, action: TaskAction::Discard });
                }
                self.say(false, "kept the winner, dropped the rest".into());
            }
            Some(TaskState::Discarded) => self.race_keep = None,
            // still Review or Working: wait for the next task list; a failed merge leaves everything untouched
            Some(_) => {}
        }
    }

    pub(crate) fn open_races(&self) -> usize {
        groups(&self.tasks).len()
    }

    pub(crate) fn race_view(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.race_open {
            return None;
        }
        let all: Vec<TaskInfo> = self.tasks.iter().chain(self.demo_tasks.iter()).cloned().collect();
        let gs = groups(&all);
        let w = (self.win_w - 60.0).min(1000.0);
        let mut body = div().id("race-body").flex().flex_col().gap(px(22.)).max_h(px((self.win_h - 200.0).max(240.0))).overflow_y_scroll();
        if gs.is_empty() {
            body = body.child(div().text_size(px(15.)).text_color(rgb(MUTED)).child("No race is running. Type /best 3 and a task in the command bar."));
        }
        for (gi, (stem, v)) in gs.iter().enumerate() {
            let best = leanest(v);
            let ids: Vec<TaskId> = v.iter().map(|t| t.id).collect();
            let mut row = div().flex().gap(px(12.));
            for t in v.iter() {
                let (c, st) = match t.state {
                    TaskState::Working => (AMBER, "hunting"),
                    TaskState::NeedsYou => (RED, "needs you"),
                    TaskState::Review => (GREEN, "ready"),
                    TaskState::Merged => (ACCENT, "kept"),
                    TaskState::Discarded => (FAINT, "dropped"),
                };
                let k = split_title(&t.title).map_or(0, |x| x.1);
                let (id, others): (TaskId, Vec<TaskId>) = (t.id, ids.iter().copied().filter(|i| *i != t.id).collect());
                let live = !matches!(t.state, TaskState::Merged | TaskState::Discarded);
                let key = format!("race{gi}k{id}");
                let big = |n: String, label: &'static str, color: u32| div().flex().flex_col().child(div().font_family(MONO).text_size(px(24.)).text_color(rgb(color)).child(n)).child(div().text_size(px(11.)).text_color(rgb(FAINT)).child(label));
                row = row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .p(px(16.))
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .rounded(px(16.))
                        .bg(rgb(BG))
                        .border_1()
                        .border_color(if best == Some(id) { alpha(GREEN, 0.8) } else { alpha(LINE, 1.0) })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(div().font_family(MONO).text_size(px(18.)).text_color(rgb(FG)).child(format!("#{k}")))
                                .child(div().size(px(8.)).rounded_full().bg(rgb(c)))
                                .child(div().text_size(px(13.)).text_color(rgb(c)).child(st))
                                .child(div().flex_1())
                                .children((best == Some(id)).then(|| div().px(px(8.)).py(px(2.)).rounded_full().bg(alpha(GREEN, 0.18)).text_size(px(11.)).text_color(rgb(GREEN)).child("leanest"))),
                        )
                        .child(div().flex().gap(px(20.)).child(big(format!("+{}", t.added), "added", GREEN)).child(big(format!("-{}", t.removed), "removed", RED)).child(big(t.files.to_string(), "files", FG)))
                        .child(div().truncate().font_family(MONO).text_size(px(11.)).text_color(rgb(FAINT)).child(t.branch.clone()))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(8.))
                                .child(keycap(ElementId::Name(format!("race-rd{gi}-{id}").into()), "read it".into(), None, false, false).on_click(cx.listener(move |this, _, _, cx| {
                                    this.race_open = false;
                                    this.set_mode(crate::sys::Mode::Git);
                                    this.git.file = None;
                                    this.git.task = Some((id, Vec::new()));
                                    this.send(ClientMsg::GetDiff { task: id });
                                    cx.notify();
                                })))
                                .children(live.then(|| {
                                    let key2 = key.clone();
                                    let hot = self.git.armed.as_deref() == Some(key.as_str());
                                    keycap(ElementId::Name(key.clone().into()), if hot { "click again: keep".into() } else { "keep this one".into() }, None, true, hot).on_click(cx.listener(move |this, _, _, cx| {
                                        if this.confirmed(&key2) {
                                            // merge first; the others are dropped only once the merge has really landed
                                            this.send(ClientMsg::TaskAction { task: id, action: TaskAction::Merge });
                                            this.race_keep = Some((id, others.clone()));
                                            this.say(false, "merging the winner...".into());
                                        }
                                        cx.notify();
                                    }))
                                })),
                        ),
                );
            }
            body = body.child(div().flex().flex_col().gap(px(10.)).child(div().text_size(px(20.)).text_color(rgb(FG)).child(stem.clone())).child(row));
        }
        Some(
            div()
                .id("race")
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(alpha(BG, 0.88))
                .font_family(UI)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.race_open = false;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("race-card")
                        .w(px(w))
                        .p(px(26.))
                        .flex()
                        .flex_col()
                        .gap(px(16.))
                        .rounded(px(18.))
                        .bg(rgb(PANEL))
                        .border_1()
                        .border_color(rgb(LINE))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(div().text_size(px(30.)).text_color(rgb(FG)).child("The race"))
                        .child(div().text_size(px(13.)).text_color(rgb(MUTED)).child("Same task, several hunters, each in its own worktree. Read what they did, keep the best, the rest are dropped."))
                        .child(body)
                        .child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("esc to close"))
                        .with_animation(crate::fx::id("race", 0), crate::fx::ms(320, crate::fx::out_back), |el, e| el.opacity(e.clamp(0.0, 1.0)).mt(px((1.0 - e) * 26.0))),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{groups, leanest, split_title};
    use bramble_proto::{TaskInfo, TaskState};

    fn task(id: u32, title: &str, state: TaskState, n: u32) -> TaskInfo {
        TaskInfo { id, title: title.into(), repo: "/r".into(), worktree: String::new(), branch: format!("b{id}"), base: "main".into(), state, runs: vec![], added: n, removed: 0, files: 1, created_at: id as u64 }
    }

    #[test]
    fn races_group_and_pick_the_leanest() {
        let ts = vec![
            task(1, "fix it (race 1/3)", TaskState::Review, 40),
            task(2, "fix it (race 2/3)", TaskState::Review, 12),
            task(3, "fix it (race 3/3)", TaskState::Working, 1),
            task(4, "plain task", TaskState::Review, 5),
            task(5, "old (race 1/2)", TaskState::Merged, 5),
            task(6, "old (race 2/2)", TaskState::Discarded, 5),
        ];
        let g = groups(&ts);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].0, "fix it");
        assert_eq!(g[0].1.len(), 3);
        assert_eq!(leanest(&g[0].1), Some(2));
        assert_eq!(split_title("a (race 2/3)"), Some(("a", 2, 3)));
        assert_eq!(split_title("a (not a race)"), None);
    }
}
