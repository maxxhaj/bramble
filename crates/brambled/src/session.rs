//! One session = one PTY + one alacritty_terminal grid. Sessions outlive
//! client connections (this replaces tmux/herdr as the owner of terminals).

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, TermMode};
use alacritty_terminal::vte::ansi::{self, NamedColor};
use alacritty_terminal::Term;
use anyhow::{Context, Result};
use bramble_proto::{AgentStatus, Color, Cursor, Row, Run, SessionId, SessionInfo, Style};
use parking_lot::Mutex;
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use tokio::sync::{mpsc, watch};

#[derive(Clone)]
pub struct Listener {
    pty_tx: mpsc::UnboundedSender<Vec<u8>>,
    title: Arc<Mutex<String>>,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        match event {
            Event::PtyWrite(s) => {
                let _ = self.pty_tx.send(s.into_bytes());
            }
            Event::Title(t) => *self.title.lock() = t,
            Event::ResetTitle => self.title.lock().clear(),
            _ => {}
        }
    }
}

pub struct Session {
    pub id: SessionId,
    pub name: String,
    pub cwd: String,
    term: Mutex<Term<Listener>>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    /// PID of the child we spawned (a session leader via setsid). Only this
    /// group is ever signalled.
    child_pid: Option<u32>,
    killer: Mutex<Box<dyn portable_pty::ChildKiller + Send + Sync>>,
    input: mpsc::UnboundedSender<Vec<u8>>,
    title: Arc<Mutex<String>>,
    alive: AtomicBool,
    pub exit_code: Mutex<Option<u32>>,
    size: Mutex<(u16, u16)>,
    /// Bumped on every change; subscribers wait on it.
    pub changed: watch::Sender<u64>,
    pub status: Mutex<AgentStatus>,
}

impl Session {
    pub fn spawn(
        id: SessionId,
        name: String,
        cwd: Option<String>,
        cmd: Vec<String>,
    ) -> Result<Arc<Self>> {
        let (cols, rows) = (100u16, 30u16);
        let pair = native_pty_system()
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("openpty")?;
        let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
        let cwd = cwd.unwrap_or(home);
        let mut cb = if cmd.is_empty() {
            let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into());
            let mut c = CommandBuilder::new(shell);
            c.arg("-l");
            c
        } else {
            let mut c = CommandBuilder::new(&cmd[0]);
            c.args(&cmd[1..]);
            c
        };
        cb.cwd(&cwd);
        cb.env("TERM", "xterm-256color");
        cb.env("COLORTERM", "truecolor");
        cb.env("BRAMBLE_SESSION", id.to_string());
        let mut child = pair.slave.spawn_command(cb).context("spawn")?;
        drop(pair.slave);
        let child_pid = child.process_id();
        let killer = child.clone_killer();

        let mut reader = pair.master.try_clone_reader()?;
        let mut writer = pair.master.take_writer()?;
        let (input_tx, mut input_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let title = Arc::new(Mutex::new(String::new()));
        let listener = Listener {
            pty_tx: input_tx.clone(),
            title: title.clone(),
        };
        let config = Config {
            scrolling_history: 10_000,
            ..Config::default()
        };
        let term = Term::new(
            config,
            &TermSize::new(cols as usize, rows as usize),
            listener,
        );
        let (changed, _) = watch::channel(0u64);

        let s = Arc::new(Session {
            id,
            name,
            cwd,
            term: Mutex::new(term),
            master: Mutex::new(pair.master),
            child_pid,
            killer: Mutex::new(killer),
            input: input_tx,
            title,
            alive: AtomicBool::new(true),
            exit_code: Mutex::new(None),
            size: Mutex::new((cols, rows)),
            changed,
            status: Mutex::new(AgentStatus::Unknown),
        });

        // Writer thread: keys from clients and terminal replies (DSR etc.).
        std::thread::spawn(move || {
            while let Some(buf) = input_rx.blocking_recv() {
                if writer.write_all(&buf).and_then(|_| writer.flush()).is_err() {
                    break;
                }
            }
        });

        // Reader thread: PTY output -> parser -> grid; then notify.
        let rs = s.clone();
        std::thread::spawn(move || {
            let mut parser: ansi::Processor = ansi::Processor::new();
            let mut buf = vec![0u8; 65536];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        parser.advance(&mut *rs.term.lock(), &buf[..n]);
                        rs.changed.send_modify(|v| *v += 1);
                    }
                }
            }
            let code = child.wait().ok().map(|st| st.exit_code());
            *rs.exit_code.lock() = code;
            rs.alive.store(false, Ordering::SeqCst);
            rs.changed.send_modify(|v| *v += 1);
        });

        Ok(s)
    }

    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    pub fn write(&self, data: Vec<u8>) {
        let _ = self.input.send(data);
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let (cols, rows) = (cols.clamp(10, 500), rows.clamp(3, 300));
        {
            let mut sz = self.size.lock();
            if *sz == (cols, rows) {
                return;
            }
            *sz = (cols, rows);
        }
        let _ = self.master.lock().resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
        self.term
            .lock()
            .resize(TermSize::new(cols as usize, rows as usize));
        self.changed.send_modify(|v| *v += 1);
    }

    pub fn kill(&self) {
        // SIGHUP the child's own process group, never anything else: a bad
        // pid here (0, 1, our own group) would hit the daemon's parents.
        let me = std::process::id();
        if let Some(pid) = self.child_pid.filter(|&p| p > 1 && p != me) {
            let _ = std::process::Command::new("kill")
                .args(["-HUP", "--", &format!("-{pid}")])
                .status();
        }
        let _ = self.killer.lock().kill();
    }

    pub fn info(&self) -> SessionInfo {
        let (cols, rows) = *self.size.lock();
        SessionInfo {
            id: self.id,
            name: self.name.clone(),
            cwd: self.cwd.clone(),
            title: self.title.lock().clone(),
            cols,
            rows,
            alive: self.alive(),
            status: *self.status.lock(),
        }
    }

    pub fn title(&self) -> String {
        self.title.lock().clone()
    }

    /// Guess the agent state from what is on screen. Works for claude and agy
    /// without any hooks installed. Returns true when it changed.
    pub fn detect_status(&self) -> bool {
        let text: String = {
            let term = self.term.lock();
            let grid = term.grid();
            let (rows, cols) = (grid.screen_lines(), grid.columns());
            (0..rows)
                .map(|l| render_row(&grid[Line(l as i32)], cols).text() + "\n")
                .collect()
        };
        let hint = format!("{} {}", self.name, self.title.lock());
        let st = if self.alive() {
            classify(&text, &hint)
        } else {
            AgentStatus::Idle
        };
        let mut cur = self.status.lock();
        let changed = *cur != st;
        *cur = st;
        changed
    }

    /// Lines of history above the screen right now.
    pub fn history(&self) -> u32 {
        self.term.lock().grid().history_size() as u32
    }

    /// Render the screen as seen `offset` lines above the live bottom.
    /// The server's own Term display offset is never moved, so every client
    /// scrolls independently.
    pub fn snapshot(&self, offset: u32) -> Snapshot {
        let term = self.term.lock();
        let grid = term.grid();
        let (rows, cols) = (grid.screen_lines(), grid.columns());
        let history = grid.history_size() as u32;
        let offset = offset.min(history);
        let mut lines = Vec::with_capacity(rows);
        for l in 0..rows {
            lines.push(render_row(&grid[Line(l as i32 - offset as i32)], cols));
        }
        let p = grid.cursor.point;
        let row = p.line.0 + offset as i32;
        let mode = term.mode();
        let cursor = Cursor {
            row: row.clamp(0, rows as i32 - 1) as u16,
            col: p.column.0 as u16,
            visible: mode.contains(TermMode::SHOW_CURSOR) && row < rows as i32,
        };
        Snapshot {
            cols: cols as u16,
            rows: rows as u16,
            lines,
            cursor,
            offset,
            history,
            alt_screen: mode.contains(TermMode::ALT_SCREEN),
            mouse: mode.intersects(TermMode::MOUSE_MODE),
        }
    }
}

pub struct Snapshot {
    pub cols: u16,
    pub rows: u16,
    pub lines: Vec<Row>,
    pub cursor: Cursor,
    pub offset: u32,
    pub history: u32,
    pub alt_screen: bool,
    pub mouse: bool,
}

fn color(c: ansi::Color) -> (Color, bool) {
    match c {
        ansi::Color::Spec(rgb) => (Color::Rgb(rgb.r, rgb.g, rgb.b), false),
        ansi::Color::Indexed(i) => (Color::Indexed(i), false),
        ansi::Color::Named(n) => {
            let v = n as usize;
            if v < 16 {
                (Color::Indexed(v as u8), false)
            } else if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&v) {
                (
                    Color::Indexed((v - NamedColor::DimBlack as usize) as u8),
                    true,
                )
            } else {
                (Color::Default, false)
            }
        }
    }
}

fn render_row(
    row: &alacritty_terminal::grid::Row<alacritty_terminal::term::cell::Cell>,
    cols: usize,
) -> Row {
    let mut runs: Vec<Run> = Vec::new();
    for c in 0..cols {
        let cell = &row[Column(c)];
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        let (fg, dim1) = color(cell.fg);
        let (bg, _) = color(cell.bg);
        let mut flags = 0u8;
        let f = cell.flags;
        if f.contains(Flags::BOLD) {
            flags |= Style::BOLD;
        }
        if f.contains(Flags::ITALIC) {
            flags |= Style::ITALIC;
        }
        if f.intersects(Flags::ALL_UNDERLINES) {
            flags |= Style::UNDERLINE;
        }
        if f.contains(Flags::INVERSE) {
            flags |= Style::INVERSE;
        }
        if f.contains(Flags::DIM) || dim1 {
            flags |= Style::DIM;
        }
        if f.contains(Flags::STRIKEOUT) {
            flags |= Style::STRIKE;
        }
        let ch = if f.contains(Flags::HIDDEN) {
            ' '
        } else {
            cell.c
        };
        let zw = cell.zerowidth().filter(|z| !z.is_empty());
        let special = f.contains(Flags::WIDE_CHAR) || zw.is_some();
        if special {
            let mut text = ch.to_string();
            if let Some(z) = zw {
                text.extend(z.iter());
            }
            if f.contains(Flags::WIDE_CHAR) {
                flags |= Style::WIDE;
            }
            if zw.is_some() {
                flags |= Style::CLUSTER;
            }
            runs.push(Run {
                text,
                style: Style { fg, bg, flags },
            });
            continue;
        }
        let style = Style { fg, bg, flags };
        match runs.last_mut() {
            Some(r) if r.style == style && r.style.flags & (Style::WIDE | Style::CLUSTER) == 0 => {
                r.text.push(ch)
            }
            _ => runs.push(Run {
                text: ch.to_string(),
                style,
            }),
        }
    }
    // Trim trailing default blanks: most rows shrink to almost nothing.
    if let Some(last) = runs.last_mut() {
        if last.style == Style::default() {
            let t = last.text.trim_end_matches(' ').len();
            last.text.truncate(t);
            if last.text.is_empty() {
                runs.pop();
            }
        }
    }
    Row { runs }
}

/// Claude Code's working line: `✻ Nucleating… (3m 19s · ↓ 15.9k tokens)`.
/// The footer's "esc to interrupt" gets cut off on narrow panes once shells
/// or monitors run in the background, so this line is the reliable signal.
fn spinner(screen: &str) -> bool {
    screen.lines().rev().take(40).any(|l| {
        let Some(i) = l.find("… (") else { return false };
        let head = l[..i].trim_start();
        let rest = &l[i + "… (".len()..];
        let mut w = head.split_whitespace();
        let (Some(glyph), Some(verb), None) = (w.next(), w.next(), w.next()) else { return false };
        glyph.chars().count() == 1
            && verb.chars().all(|c| c.is_alphabetic())
            && rest.starts_with(|c: char| c.is_ascii_digit())
            && rest.split(|c: char| c == '·' || c == ')').next().is_some_and(|t| t.trim().ends_with('s'))
    })
}

/// Agent state from a screen's text. `hint` is the name/title/command that
/// says whether this is an agent at all. Shared by PTYs and tmux panes.
pub fn classify(screen: &str, hint: &str) -> AgentStatus {
    let low = screen.to_lowercase();
    let hint = hint.to_lowercase();
    let agent = ["claude", "agy", "antigravity", "codex", "gemini"]
        .iter()
        .any(|a| hint.contains(a));
    if [
        "do you want to",
        "❯ 1. yes",
        "(y/n)",
        "[y/n]",
        "allow once",
        "approve?",
        "press enter to continue",
    ]
    .iter()
    .any(|p| low.contains(p))
    {
        AgentStatus::NeedsYou
    } else if ["esc to interrupt", "esc to cancel", "ctrl+c to interrupt"]
        .iter()
        .any(|p| low.contains(p))
        || spinner(screen)
    {
        AgentStatus::Working
    } else if agent {
        AgentStatus::Idle
    } else {
        AgentStatus::Unknown
    }
}

#[cfg(test)]
mod classify_tests {
    use super::*;

    #[test]
    fn spinner_without_footer_is_working() {
        let s = "some output\n\n✻ Nucleating… (3m 19s · ↓ 15.9k tokens · thought for 31s)\n\n────\n❯ \n────\n  ⏵⏵ auto mode on · 1 shell, 1 monitor · esc to";
        assert_eq!(classify(s, "herd-vm claude"), AgentStatus::Working);
        let s = "* Cooking… (12s · ↑ 300 tokens)\n❯";
        assert_eq!(classify(s, "x claude"), AgentStatus::Working);
        // prose with an ellipsis is not a spinner
        let s = "I looked at it… (and then) more\n❯ ";
        assert_eq!(classify(s, "x claude"), AgentStatus::Idle);
        let s = "✻ Worked for 3m 10s\n❯ ";
        assert_eq!(classify(s, "x claude"), AgentStatus::Idle);
    }
}
