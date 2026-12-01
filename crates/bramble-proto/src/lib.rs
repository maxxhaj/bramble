//! Wire protocol shared by brambled and every client.
//!
//! Framing: `u32 LE length` + `u8 flags` + payload. Payload is postcard; if
//! flags & 1 it is zstd-compressed first. The server sends *state*, never
//! pixels: session lists, and screen frames as changed rows since the last
//! frame this client received (mosh-style: always the newest state).

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const VERSION: u16 = 3;
pub const MAX_FRAME: usize = 16 << 20;
const COMPRESS_OVER: usize = 512;

pub type SessionId = u32;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Desktop,
    Phone,
    Cli,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum ClientMsg {
    Hello { version: u16, device: String, kind: DeviceKind },
    /// Start receiving frames for a session. The first frame is a full snapshot.
    Subscribe { session: SessionId },
    Unsubscribe { session: SessionId },
    Input { session: SessionId, data: Vec<u8> },
    /// The sending device becomes the size owner of this session.
    Resize { session: SessionId, cols: u16, rows: u16 },
    /// View history: `offset` lines above the live bottom (0 = live).
    /// Per subscription; the server clamps it and keeps the view anchored
    /// while new output arrives, so reading never jumps.
    Scroll { session: SessionId, offset: u32 },
    Spawn { name: String, cwd: Option<String>, cmd: Vec<String> },
    Kill { session: SessionId },
    ListSessions,
    Ping(u64),
    /// Save the Field layout (whole set of cards); broadcast to every device.
    SetLayout(Vec<Card>),
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum ServerMsg {
    Welcome { version: u16, server: String },
    Sessions(Vec<SessionInfo>),
    Spawned { session: SessionId },
    Frame(Frame),
    Exited { session: SessionId, code: Option<u32> },
    Pong(u64),
    Error(String),
    /// Machine vitals, about every 2 s while they change.
    Machine(Machine),
    /// Git repos under ~/work (whole list, sent when anything changes).
    Repos(Vec<Repo>),
    /// TCP servers listening on bramble (whole list, sent on change).
    Ports(Vec<Port>),
    /// The Field layout, shared by all devices.
    Layout(Vec<Card>),
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Machine {
    pub host: String,
    /// 0..=1 across all cores since the last sample.
    pub cpu: f32,
    pub cores: u16,
    pub load1: f32,
    pub mem_used: u64,
    pub mem_total: u64,
    pub disk_used: u64,
    pub disk_total: u64,
    pub uptime_s: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    pub path: String,
    pub name: String,
    pub branch: String,
    /// changed + untracked files
    pub dirty: u32,
    pub ahead: u32,
    pub behind: u32,
    pub last_commit: String,
    /// unix seconds of the last commit
    pub last_commit_at: i64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Port {
    pub port: u16,
    /// true when bound to loopback only
    pub local_only: bool,
    pub pid: Option<u32>,
    pub process: String,
    pub cwd: String,
}

/// One card on the Field. `key` names what it shows:
/// "session:<id>", "repo:<path>", "port:<n>", "machine", "file:<path>".
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Card {
    pub key: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SessionInfo {
    pub id: SessionId,
    pub name: String,
    pub cwd: String,
    pub title: String,
    pub cols: u16,
    pub rows: u16,
    pub alive: bool,
    pub status: AgentStatus,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentStatus {
    Unknown,
    Idle,
    Working,
    NeedsYou,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Frame {
    pub session: SessionId,
    pub seq: u64,
    pub cols: u16,
    pub rows: u16,
    /// true: every row is present and the client must drop what it had.
    pub full: bool,
    pub cursor: Cursor,
    pub title: Option<String>,
    pub changed: Vec<(u16, Row)>,
    /// Current view offset above the live bottom (0 = live).
    pub offset: u32,
    /// Lines of history available above the screen.
    pub history: u32,
    /// The app is on the alternate screen (vim, less, full-screen TUIs):
    /// wheel should become arrow keys / mouse reports, not scrollback.
    pub alt_screen: bool,
    /// The app asked for mouse reporting (send SGR mouse sequences as Input).
    pub mouse: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cursor {
    pub row: u16,
    pub col: u16,
    pub visible: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Row {
    pub runs: Vec<Run>,
}

impl Row {
    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub style: Style,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Style {
    pub fg: Color,
    pub bg: Color,
    pub flags: u8,
}

impl Style {
    pub const BOLD: u8 = 1;
    pub const ITALIC: u8 = 2;
    pub const UNDERLINE: u8 = 4;
    pub const INVERSE: u8 = 8;
    pub const DIM: u8 = 16;
    pub const STRIKE: u8 = 32;
    /// This run is ONE cell of width 2 (CJK / emoji). The server decides
    /// widths, so clients never guess with their own unicode tables.
    pub const WIDE: u8 = 64;
    /// This run is ONE cell holding a grapheme cluster (base + combining marks).
    /// Every other run is exactly one cell per `char`.
    pub const CLUSTER: u8 = 128;
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Color {
    #[default]
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

pub fn encode<T: Serialize>(msg: &T) -> Result<Vec<u8>> {
    let raw = postcard::to_stdvec(msg)?;
    let (flags, body) = if raw.len() > COMPRESS_OVER {
        (1u8, zstd::bulk::compress(&raw, 3)?)
    } else {
        (0u8, raw)
    };
    let mut out = Vec::with_capacity(body.len() + 5);
    out.extend_from_slice(&((body.len() + 1) as u32).to_le_bytes());
    out.push(flags);
    out.extend_from_slice(&body);
    Ok(out)
}

pub fn decode<T: for<'de> Deserialize<'de>>(flags: u8, body: &[u8]) -> Result<T> {
    if flags & 1 == 1 {
        let raw = zstd::bulk::decompress(body, MAX_FRAME)?;
        Ok(postcard::from_bytes(&raw)?)
    } else {
        Ok(postcard::from_bytes(body)?)
    }
}

pub async fn write_msg<W: AsyncWrite + Unpin, T: Serialize>(w: &mut W, msg: &T) -> Result<()> {
    w.write_all(&encode(msg)?).await?;
    w.flush().await?;
    Ok(())
}

/// Returns Ok(None) on clean EOF.
pub async fn read_msg<R: AsyncRead + Unpin, T: for<'de> Deserialize<'de>>(r: &mut R) -> Result<Option<T>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let len = u32::from_le_bytes(len) as usize;
    if len == 0 || len > MAX_FRAME {
        bail!("bad frame length {len}");
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf).await?;
    Ok(Some(decode(buf[0], &buf[1..])?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_small_and_compressed() {
        let row = Row { runs: vec![Run { text: "x".repeat(2000), style: Style::default() }] };
        let f = ServerMsg::Frame(Frame {
            session: 1, seq: 9, cols: 80, rows: 24, full: true,
            cursor: Cursor::default(), title: None, changed: vec![(0, row)],
            offset: 0, history: 0, alt_screen: false, mouse: false,
        });
        let bytes = encode(&f).unwrap();
        assert!(bytes.len() < 200, "compressed to {}", bytes.len());
        let back: ServerMsg = decode(bytes[4], &bytes[5..]).unwrap();
        match back { ServerMsg::Frame(fr) => assert_eq!(fr.changed[0].1.text().len(), 2000), _ => panic!() }
        let p = encode(&ClientMsg::Ping(5)).unwrap();
        assert_eq!(p[4], 0);
    }
}
