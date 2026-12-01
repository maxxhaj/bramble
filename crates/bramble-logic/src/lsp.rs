//! LSP base-protocol framing. The server's LSP bridge pipes stdio raw, so
//! `LspOut` chunks are not message-aligned: feed every chunk to a `Deframer`
//! and take out whole JSON bodies.

/// Wrap one JSON-RPC body in `Content-Length` framing, ready for `LspIn`.
pub fn frame(body: &str) -> Vec<u8> {
    let mut v = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    v.extend_from_slice(body.as_bytes());
    v
}

/// Accumulates raw `LspOut` bytes and yields complete message bodies.
#[derive(Default)]
pub struct Deframer {
    buf: Vec<u8>,
}

impl Deframer {
    pub fn push(&mut self, data: &[u8]) -> Vec<String> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        loop {
            let Some(h) = self.buf.windows(4).position(|w| w == b"\r\n\r\n") else { break };
            let head = String::from_utf8_lossy(&self.buf[..h]).to_string();
            let len = head
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.trim().eq_ignore_ascii_case("content-length").then(|| v.trim().parse::<usize>().ok()).flatten()
                })
                .unwrap_or(0);
            let start = h + 4;
            if self.buf.len() < start + len {
                break;
            }
            out.push(String::from_utf8_lossy(&self.buf[start..start + len]).to_string());
            self.buf.drain(..start + len);
        }
        out
    }
}

#[cfg(test)]
mod t {
    use super::*;
    #[test]
    fn split_and_joined_chunks() {
        let a = frame(r#"{"id":1}"#);
        let b = frame(r#"{"id":2,"x":"é"}"#);
        let all: Vec<u8> = [a.clone(), b.clone()].concat();
        let mut d = Deframer::default();
        let mut got = Vec::new();
        for c in all.chunks(5) {
            got.extend(d.push(c));
        }
        assert_eq!(got, vec![r#"{"id":1}"#.to_string(), r#"{"id":2,"x":"é"}"#.to_string()]);
    }
}
