//! v29 session replay. Every tmux session's output is recorded through
//! `tmux pipe-pane` into `brambled rec`, which writes segments
//! `<dir>/<name>/<start_ms>.rec`:
//!   header line `BRREC1 <start_ms> <cols> <rows>\n`, then frames
//!   `[t_ms u32 le][len u32 le][bytes]` (t_ms since the segment start).
//!   A len with the top bit set is a resize: 4 bytes `cols u16 le, rows u16 le`.
//! Each segment opens with a snapshot of the screen (`capture-pane -e`), so
//! playback can start at any segment. Segments roll at 2 MB or 10 min; each
//! session keeps 16 MB, all sessions 64 MB (oldest dropped first).

use anyhow::{Context, Result};
use bramble_proto::{Recording, ServerMsg};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SEG_BYTES: u64 = 2 << 20;
const SEG_SECS: u64 = 600;
const PER_SESSION: u64 = 16 << 20;
const TOTAL: u64 = 64 << 20;

pub fn dir() -> PathBuf {
    std::env::var_os("BRAMBLE_REC_DIR").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/state/bramble/rec")
    })
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn safe(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect()
}

fn tmux_out(args: &[&str]) -> String {
    std::process::Command::new("tmux").args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

/// Start recording sessions that aren't yet (called on every tmux change).
pub fn ensure(names: &[String]) {
    static ON: parking_lot::Mutex<Option<HashSet<String>>> = parking_lot::Mutex::new(None);
    if std::env::var_os("BRAMBLE_NO_REC").is_some() {
        return;
    }
    let mut g = ON.lock();
    let on = g.get_or_insert_with(HashSet::new);
    on.retain(|n| names.contains(n));
    let Ok(exe) = std::env::current_exe() else { return };
    for n in names {
        if on.contains(n) {
            continue;
        }
        let target = format!("={n}:");
        // is a pipe already open on the active pane? (ours from before a restart)
        if tmux_out(&["display", "-p", "-t", &target, "#{pane_pipe}"]).trim() != "1" {
            let d = dir().join(safe(n));
            let _ = std::fs::create_dir_all(&d);
            let _ = std::fs::write(d.join("name"), n);
            let cmd = format!(
                "exec {} rec {} {}",
                shell_quote(&exe.to_string_lossy()),
                shell_quote(&d.to_string_lossy()),
                shell_quote(n)
            );
            let _ = std::process::Command::new("tmux").args(["pipe-pane", "-o", "-t", &target, &cmd]).status();
        }
        on.insert(n.clone());
    }
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

struct Seg {
    f: std::io::BufWriter<std::fs::File>,
    start: i64,
    opened: Instant,
    bytes: u64,
    size: (u16, u16),
    checked: Instant,
}

const RESIZE: u32 = 0x8000_0000;

fn pane_size(target: &str) -> (u16, u16) {
    let size = tmux_out(&["display", "-p", "-t", target, "#{pane_width} #{pane_height}"]);
    let mut it = size.split_whitespace().map(|x| x.parse::<u16>().unwrap_or(0));
    (it.next().unwrap_or(80).max(1), it.next().unwrap_or(24).max(1))
}

fn open_seg(d: &Path, name: &str) -> Result<Seg> {
    std::fs::create_dir_all(d)?;
    let start = now_ms();
    let target = format!("={name}:");
    let (cols, rows) = pane_size(&target);
    let mut f = std::io::BufWriter::new(std::fs::File::create(d.join(format!("{start}.rec")))?);
    writeln!(f, "BRREC1 {start} {cols} {rows}")?;
    let mut seg = Seg { f, start, opened: Instant::now(), bytes: 0, size: (cols, rows), checked: Instant::now() };
    // screen snapshot: clear, home, the visible screen with colours, cursor
    let snap = tmux_out(&["capture-pane", "-p", "-e", "-t", &target]);
    let cur = tmux_out(&["display", "-p", "-t", &target, "#{cursor_y} #{cursor_x}"]);
    let mut c = cur.split_whitespace().map(|x| x.parse::<u32>().unwrap_or(0));
    let (y, x) = (c.next().unwrap_or(0), c.next().unwrap_or(0));
    let mut data = b"\x1b[0m\x1b[H\x1b[2J".to_vec();
    data.extend(snap.trim_end_matches('\n').replace('\n', "\r\n").as_bytes());
    data.extend(format!("\x1b[{};{}H", y + 1, x + 1).as_bytes());
    frame(&mut seg, 0, &data)?;
    Ok(seg)
}

fn frame(seg: &mut Seg, t: u32, data: &[u8]) -> Result<()> {
    seg.f.write_all(&t.to_le_bytes())?;
    seg.f.write_all(&(data.len() as u32).to_le_bytes())?;
    seg.f.write_all(data)?;
    seg.bytes += 8 + data.len() as u64;
    Ok(())
}

/// `brambled rec DIR NAME`: the pipe-pane end. Reads the pane's output.
pub fn record(d: &Path, name: &str) -> Result<()> {
    let mut seg = open_seg(d, name)?;
    prune();
    let mut stdin = std::io::stdin().lock();
    let mut buf = vec![0u8; 64 << 10];
    loop {
        let n = match stdin.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        let t = (now_ms() - seg.start).clamp(0, u32::MAX as i64) as u32;
        // a resize redraws, so output follows it: check (at most 1/s) before writing
        if seg.checked.elapsed() >= Duration::from_secs(1) {
            seg.checked = Instant::now();
            let sz = pane_size(&format!("={name}:"));
            if sz != seg.size {
                seg.size = sz;
                let mut d = sz.0.to_le_bytes().to_vec();
                d.extend(sz.1.to_le_bytes());
                seg.f.write_all(&t.to_le_bytes())?;
                seg.f.write_all(&(RESIZE | 4).to_le_bytes())?;
                seg.f.write_all(&d)?;
                seg.bytes += 12;
            }
        }
        frame(&mut seg, t, &buf[..n])?;
        seg.f.flush()?;
        if seg.bytes >= SEG_BYTES || seg.opened.elapsed() >= Duration::from_secs(SEG_SECS) {
            seg = open_seg(d, name)?;
            prune();
        }
    }
    Ok(())
}

struct SegInfo {
    path: PathBuf,
    start: i64,
    cols: u16,
    rows: u16,
    bytes: u64,
}

fn header(p: &Path) -> Option<(i64, u16, u16, usize)> {
    let mut f = std::fs::File::open(p).ok()?;
    let mut b = [0u8; 64];
    let n = f.read(&mut b).ok()?;
    let line_end = b[..n].iter().position(|&c| c == b'\n')?;
    let s = std::str::from_utf8(&b[..line_end]).ok()?;
    let mut w = s.split(' ');
    (w.next()? == "BRREC1").then_some(())?;
    Some((w.next()?.parse().ok()?, w.next()?.parse().ok()?, w.next()?.parse().ok()?, line_end + 1))
}

fn segments(session_dir: &Path) -> Vec<SegInfo> {
    let mut v: Vec<SegInfo> = std::fs::read_dir(session_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "rec"))
        .filter_map(|e| {
            let (start, cols, rows, _) = header(&e.path())?;
            Some(SegInfo { path: e.path(), start, cols, rows, bytes: e.metadata().ok()?.len() })
        })
        .collect();
    v.sort_by_key(|s| s.start);
    v
}

fn prune() {
    let mut all = vec![];
    for e in std::fs::read_dir(dir()).into_iter().flatten().flatten() {
        let mut segs = segments(&e.path());
        let mut size: u64 = segs.iter().map(|s| s.bytes).sum();
        // per session: drop oldest, never the newest (it's being written)
        while size > PER_SESSION && segs.len() > 1 {
            let s = segs.remove(0);
            size -= s.bytes;
            let _ = std::fs::remove_file(&s.path);
        }
        let n = segs.len();
        all.extend(segs.into_iter().take(n.saturating_sub(1)));
    }
    let mut size: u64 = all.iter().map(|s| s.bytes).sum();
    all.sort_by_key(|s| s.start);
    for s in all {
        if size <= TOTAL {
            break;
        }
        size -= s.bytes;
        let _ = std::fs::remove_file(&s.path);
    }
}

fn last_frame_ms(s: &SegInfo) -> i64 {
    let mut end = s.start;
    let _ = for_frames(&s.path, |t, _e| {
        end = s.start + t as i64;
        true
    });
    end
}

#[derive(Debug, PartialEq)]
enum Ev<'a> {
    Out(&'a [u8]),
    Size(u16, u16),
}

fn for_frames(p: &Path, mut f: impl FnMut(u32, Ev) -> bool) -> Result<()> {
    let (_, _, _, skip) = header(p).context("not a recording")?;
    let b = std::fs::read(p)?;
    let mut i = skip;
    while i + 8 <= b.len() {
        let t = u32::from_le_bytes(b[i..i + 4].try_into()?);
        let raw = u32::from_le_bytes(b[i + 4..i + 8].try_into()?);
        let n = (raw & !RESIZE) as usize;
        if i + 8 + n > b.len() {
            break; // partial tail while being written
        }
        let d = &b[i + 8..i + 8 + n];
        let ev = if raw & RESIZE != 0 && n == 4 {
            Ev::Size(u16::from_le_bytes([d[0], d[1]]), u16::from_le_bytes([d[2], d[3]]))
        } else {
            Ev::Out(d)
        };
        if !f(t, ev) {
            break;
        }
        i += 8 + n;
    }
    Ok(())
}

pub fn list() -> Vec<Recording> {
    let mut v = vec![];
    for e in std::fs::read_dir(dir()).into_iter().flatten().flatten() {
        let segs = segments(&e.path());
        let (Some(first), Some(last)) = (segs.first(), segs.last()) else { continue };
        let name = std::fs::read_to_string(e.path().join("name")).unwrap_or_else(|_| e.file_name().to_string_lossy().into_owned());
        v.push(Recording {
            tmux: name.trim().to_string(),
            start: first.start / 1000,
            end: last_frame_ms(last) / 1000,
            bytes: segs.iter().map(|s| s.bytes).sum(),
            cols: last.cols,
            rows: last.rows,
        });
    }
    v.sort_by(|a, b| b.end.cmp(&a.end));
    v
}

/// Stream a recording: frames before `from` go out at once (t_ms 0) to build
/// the screen, then the rest paced by `speed` (0 = no waiting).
pub async fn replay(
    tx: tokio::sync::mpsc::Sender<ServerMsg>,
    stream: u32,
    tmux: String,
    from: i64,
    to: i64,
    speed: f32,
    stop: Arc<AtomicBool>,
    resize: bool,
) -> Result<()> {
    // unix seconds, or ms when it is obviously ms
    let ms = |x: i64, end: bool| if x > 100_000_000_000 { x } else if end { x * 1000 + 999 } else { x * 1000 };
    let d = dir().join(safe(&tmux));
    let segs = tokio::task::spawn_blocking(move || segments(&d)).await?;
    let (from_ms, to_ms) = (ms(from.max(0), false), if to <= 0 { i64::MAX } else { ms(to, true) });
    // the last segment starting at or before `from`, so its snapshot sets the screen
    let first = segs.iter().rposition(|s| s.start <= from_ms).unwrap_or(0);
    let Some(s0) = segs.get(first) else {
        tx.send(ServerMsg::ReplayStart { stream, cols: 80, rows: 24, start: from_ms }).await?;
        tx.send(ServerMsg::ReplayEnd { stream }).await?;
        return Ok(());
    };
    let base = from_ms.max(s0.start);
    enum F {
        Out(Vec<u8>),
        Size(u16, u16),
    }
    // ReplayStart carries the size at `base`; work out what that is first
    let mut size = (s0.cols, s0.rows);
    let mut pre: Vec<u8> = vec![];
    let mut queued: Vec<(i64, F)> = vec![];
    for (k, s) in segs[first..].iter().enumerate() {
        if s.start > to_ms {
            break;
        }
        let (start, p, hdr) = (s.start, s.path.clone(), (s.cols, s.rows));
        let frames = tokio::task::spawn_blocking(move || {
            let mut v: Vec<(i64, F)> = vec![(start, F::Size(hdr.0, hdr.1))];
            for_frames(&p, |t, e| {
                v.push((start + t as i64, match e {
                    Ev::Out(d) => F::Out(d.to_vec()),
                    Ev::Size(c, r) => F::Size(c, r),
                }));
                true
            })
            .map(|_| v)
        })
        .await??;
        for (at, f) in frames {
            if at > to_ms {
                break;
            }
            if at < base || (k == 0 && queued.is_empty() && at == base && matches!(f, F::Size(..))) {
                match f {
                    F::Size(c, r) => size = (c, r),
                    F::Out(d) => pre.extend_from_slice(&d),
                }
            } else {
                queued.push((at, f));
            }
        }
        if stop.load(Ordering::Relaxed) {
            break;
        }
    }
    tx.send(ServerMsg::ReplayStart { stream, cols: size.0, rows: size.1, start: base }).await?;
    for c in pre.chunks(256 << 10) {
        tx.send(ServerMsg::ReplayFrame { stream, t_ms: 0, data: c.to_vec() }).await?;
    }
    let clock = Instant::now();
    let mut skew = Duration::ZERO;
    for (at, f) in queued {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let rel = (at - base).max(0);
        let t_ms = rel.min(u32::MAX as i64) as u32;
        if speed > 0.0 {
            let due = Duration::from_millis((rel as f64 / speed as f64) as u64);
            let el = clock.elapsed() + skew;
            if due > el {
                // long idle gaps collapse to 2 s
                let wait = due - el;
                let cap = Duration::from_secs(2);
                if wait > cap {
                    skew += wait - cap;
                }
                tokio::time::sleep(wait.min(cap)).await;
            }
        }
        match f {
            F::Out(data) => tx.send(ServerMsg::ReplayFrame { stream, t_ms, data }).await?,
            F::Size(c, r) => {
                if (c, r) != size {
                    size = (c, r);
                    if resize {
                        tx.send(ServerMsg::ReplayResize { stream, t_ms, cols: c, rows: r }).await?;
                    }
                }
            }
        }
    }
    tx.send(ServerMsg::ReplayEnd { stream }).await?;
    Ok(())
}

#[cfg(test)]
mod t {
    use super::*;
    #[test]
    fn segment_roundtrip() {
        let d = std::env::temp_dir().join(format!("bramble-rec-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("1000.rec");
        let mut seg = Seg { f: std::io::BufWriter::new(std::fs::File::create(&p).unwrap()), start: 1000, opened: Instant::now(), bytes: 0, size: (100, 30), checked: Instant::now() };
        writeln!(seg.f, "BRREC1 1000 100 30").unwrap();
        frame(&mut seg, 0, b"snap").unwrap();
        frame(&mut seg, 500, b"hello").unwrap();
        seg.f.write_all(&600u32.to_le_bytes()).unwrap();
        seg.f.write_all(&(RESIZE | 4).to_le_bytes()).unwrap();
        seg.f.write_all(&[120, 0, 40, 0]).unwrap();
        seg.f.flush().unwrap();
        let mut got = vec![];
        for_frames(&p, |t, e| {
            got.push(match e {
                Ev::Out(d) => (t, String::from_utf8_lossy(d).into_owned()),
                Ev::Size(c, r) => (t, format!("{c}x{r}")),
            });
            true
        })
        .unwrap();
        assert_eq!(got, vec![(0, "snap".into()), (500, "hello".into()), (600, "120x40".into())]);
        let s = segments(&d);
        assert_eq!((s[0].start, s[0].cols, s[0].rows), (1000, 100, 30));
        assert_eq!(last_frame_ms(&s[0]), 1600);
        std::fs::remove_dir_all(&d).ok();
    }
}
