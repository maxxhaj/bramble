//! Language-server plumbing: the VM pipes a server's stdio raw (v10 LspIn /
//! LspOut), so framing is ours. `Frames` cuts the byte stream into JSON
//! messages; `frame` wraps one for sending.

use serde_json::Value;

/// One message with its `Content-Length` header.
pub fn frame(v: &Value) -> Vec<u8> {
    let body = v.to_string();
    format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
}

/// Reassembles messages from arbitrary chunks of server output.
#[derive(Default)]
pub struct Frames(Vec<u8>);

impl Frames {
    pub fn push(&mut self, data: &[u8]) -> Vec<Value> {
        self.0.extend_from_slice(data);
        let mut out = Vec::new();
        loop {
            let Some(end) = self.0.windows(4).position(|w| w == b"\r\n\r\n") else { break };
            let head = String::from_utf8_lossy(&self.0[..end]).to_ascii_lowercase();
            let len = head.lines().find_map(|l| l.strip_prefix("content-length:")?.trim().parse::<usize>().ok());
            let Some(len) = len else {
                self.0.drain(..end + 4); // header without a length: skip it
                continue;
            };
            if self.0.len() < end + 4 + len {
                break; // body not here yet
            }
            if let Ok(v) = serde_json::from_slice(&self.0[end + 4..end + 4 + len]) {
                out.push(v);
            }
            self.0.drain(..end + 4 + len);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn splits_and_joins_messages() {
        let a = frame(&json!({"id":1,"method":"initialize"}));
        let b = frame(&json!({"method":"textDocument/publishDiagnostics","params":{"uri":"file:///é"}}));
        let all = [a.clone(), b.clone()].concat();
        let mut f = Frames::default();
        // fed one byte at a time, including across the multi-byte é
        let got: Vec<Value> = all.iter().flat_map(|c| f.push(&[*c])).collect();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0]["id"], 1);
        assert_eq!(got[1]["params"]["uri"], "file:///é");
        // both at once
        assert_eq!(Frames::default().push(&all).len(), 2);
    }
}
