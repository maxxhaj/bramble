//! Language-server plumbing: the VM pipes a server's stdio raw (v10 LspIn /
//! LspOut), so framing is ours. `Frames` cuts the byte stream into JSON
//! messages; `frame` wraps one for sending.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use anyhow::Result;
use bramble_proto::ClientMsg;
use futures::channel::oneshot;
use gpui_kit::component::input::{
    CompletionProvider, DefinitionProvider, HoverProvider, Rope, RopeExt,
};
use gpui_kit::{App, Context, Task, Window};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;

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

/// Which server (v10 names) handles a file, and what the editor calls its language.
pub fn server_for(path: &str) -> Option<(&'static str, &'static str)> {
    Some(match path.rsplit('.').next()? {
        "rs" => ("rust-analyzer", "rust"),
        "py" => ("pyright", "python"),
        "ts" | "tsx" => ("typescript", "typescript"),
        "js" | "jsx" | "mjs" => ("typescript", "javascript"),
        "go" => ("gopls", "go"),
        "c" | "h" => ("clangd", "c"),
        "cc" | "cpp" | "hpp" | "cxx" => ("clangd", "cpp"),
        _ => return None,
    })
}

struct Inner {
    tx: UnboundedSender<ClientMsg>,
    id: u32,
    next: i64,
    pending: HashMap<i64, oneshot::Sender<Value>>,
    frames: Frames,
    ready: bool,
    queued: Vec<Value>, // notifications that wait for `initialized`
    uri: String,
    version: i32,
    diags: Vec<lsp_types::Diagnostic>,
}

/// One language server for the file that is open. Cheap to clone; the editor's
/// providers and the app share it. Not Send: everything runs on the UI thread.
#[derive(Clone)]
pub struct Client(Rc<RefCell<Inner>>);

impl Client {
    /// Starts `server` in `root` and opens `text` once it has initialised.
    pub fn start(tx: UnboundedSender<ClientMsg>, id: u32, root: &str, server: &str, path: &str, lang: &str, text: &str) -> Self {
        let uri = format!("file://{path}");
        let c = Client(Rc::new(RefCell::new(Inner {
            tx,
            id,
            next: 1,
            pending: HashMap::new(),
            frames: Frames::default(),
            ready: false,
            queued: vec![json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"languageId":lang,"version":1,"text":text}}})],
            uri,
            version: 1,
            diags: vec![],
        })));
        let i = c.0.borrow();
        let _ = i.tx.send(ClientMsg::LspStart { id, root: root.into(), server: server.into() });
        drop(i);
        let init = json!({"processId":null,"rootUri":format!("file://{root}"),"capabilities":{
            "textDocument":{"publishDiagnostics":{},"hover":{"contentFormat":["markdown","plaintext"]},
                "completion":{"completionItem":{"snippetSupport":false,"documentationFormat":["markdown","plaintext"]}},
                "definition":{"linkSupport":true},"synchronization":{"didSave":false}},
            "workspace":{"configuration":true}}});
        c.0.borrow_mut().next = 2;
        c.write(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":init}));
        c
    }

    pub fn id(&self) -> u32 {
        self.0.borrow().id
    }

    pub fn uri(&self) -> String {
        self.0.borrow().uri.clone()
    }

    fn write(&self, v: &Value) {
        let i = self.0.borrow();
        let _ = i.tx.send(ClientMsg::LspIn { id: i.id, data: frame(v) });
    }

    pub fn stop(&self) {
        let i = self.0.borrow();
        let _ = i.tx.send(ClientMsg::LspStop { id: i.id });
    }

    /// Full-text sync: valid for every server whatever sync kind it announces.
    pub fn changed(&self, text: &str) {
        let (uri, version, ready) = {
            let mut i = self.0.borrow_mut();
            i.version += 1;
            (i.uri.clone(), i.version, i.ready)
        };
        if ready {
            self.write(&json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":text}]}}));
        }
    }

    pub fn request(&self, method: &str, params: Value) -> oneshot::Receiver<Value> {
        let (tx, rx) = oneshot::channel();
        let id = {
            let mut i = self.0.borrow_mut();
            i.next += 1;
            let id = i.next;
            i.pending.insert(id, tx);
            id
        };
        self.write(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}));
        rx
    }

    pub fn doc_at(&self, text: &Rope, offset: usize) -> Value {
        json!({"textDocument":{"uri":self.uri()},"position":text.offset_to_position(offset)})
    }

    /// Feeds server output. Returns true when the diagnostics changed.
    pub fn on_out(&self, data: &[u8]) -> bool {
        let msgs = self.0.borrow_mut().frames.push(data);
        let mut changed = false;
        for m in msgs {
            let (id, method) = (m.get("id").cloned(), m.get("method").and_then(Value::as_str).map(String::from));
            match (id, method) {
                (Some(id), None) => {
                    let Some(n) = id.as_i64() else { continue };
                    if n == 1 {
                        self.ready();
                    } else if let Some(tx) = self.0.borrow_mut().pending.remove(&n) {
                        let _ = tx.send(m.get("result").cloned().unwrap_or(Value::Null));
                    }
                }
                (Some(id), Some(method)) => {
                    // the server asks us something: answer so it never blocks
                    let n = m["params"]["items"].as_array().map_or(0, |a| a.len());
                    let result = if method == "workspace/configuration" { json!(vec![Value::Null; n]) } else { Value::Null };
                    self.write(&json!({"jsonrpc":"2.0","id":id,"result":result}));
                }
                (None, Some(method)) if method == "textDocument/publishDiagnostics" => {
                    if m["params"]["uri"] == self.uri() {
                        if let Ok(d) = serde_json::from_value(m["params"]["diagnostics"].clone()) {
                            self.0.borrow_mut().diags = d;
                            changed = true;
                        }
                    }
                }
                _ => {}
            }
        }
        changed
    }

    fn ready(&self) {
        self.write(&json!({"jsonrpc":"2.0","method":"initialized","params":{}}));
        let q = {
            let mut i = self.0.borrow_mut();
            i.ready = true;
            std::mem::take(&mut i.queued)
        };
        for m in q {
            self.write(&m);
        }
    }

    pub fn diagnostics(&self) -> Vec<lsp_types::Diagnostic> {
        self.0.borrow().diags.clone()
    }
}

/// The editor's hooks. Each asks the server and waits on the answer.
pub struct Provider(pub Client);

fn ask<T: DeserializeOwned + Default + 'static>(c: &Client, method: &str, params: Value, cx: &mut App) -> Task<Result<T>> {
    let rx = c.request(method, params);
    cx.spawn(async move |_| {
        let v = rx.await.unwrap_or(Value::Null);
        Ok(serde_json::from_value(v).unwrap_or_default())
    })
}

impl CompletionProvider for Provider {
    // identifiers (by typing) and member access: the usual triggers
    fn is_completion_trigger(&self, _: usize, new_text: &str, _: &mut App) -> bool {
        new_text.chars().last().map_or(false, |c| c.is_alphanumeric() || c == '_' || c == '.' || c == ':')
    }

    fn completions(&self, text: &Rope, offset: usize, trigger: lsp_types::CompletionContext, _: &mut Window, cx: &mut App) -> Task<Result<lsp_types::CompletionResponse>> {
        let mut p = self.0.doc_at(text, offset);
        p["context"] = serde_json::to_value(trigger).unwrap_or(Value::Null);
        let rx = self.0.request("textDocument/completion", p);
        cx.spawn(async move |_| {
            let v = rx.await.unwrap_or(Value::Null);
            Ok(serde_json::from_value(v).unwrap_or(lsp_types::CompletionResponse::Array(vec![])))
        })
    }
}

impl HoverProvider for Provider {
    fn hover(&self, text: &Rope, offset: usize, _: &mut Window, cx: &mut App) -> Task<Result<Option<lsp_types::Hover>>> {
        ask(&self.0, "textDocument/hover", self.0.doc_at(text, offset), cx)
    }
}

impl DefinitionProvider for Provider {
    fn definitions(&self, text: &Rope, offset: usize, _: &mut Window, cx: &mut App) -> Task<Result<Vec<lsp_types::LocationLink>>> {
        let rx = self.0.request("textDocument/definition", self.0.doc_at(text, offset));
        cx.spawn(async move |_| {
            let v = rx.await.unwrap_or(Value::Null);
            Ok(match serde_json::from_value::<Option<lsp_types::GotoDefinitionResponse>>(v) {
                Ok(Some(lsp_types::GotoDefinitionResponse::Link(l))) => l,
                Ok(Some(lsp_types::GotoDefinitionResponse::Scalar(l))) => vec![link(l)],
                Ok(Some(lsp_types::GotoDefinitionResponse::Array(a))) => a.into_iter().map(link).collect(),
                _ => vec![],
            })
        })
    }
}

fn link(l: lsp_types::Location) -> lsp_types::LocationLink {
    lsp_types::LocationLink { origin_selection_range: None, target_uri: l.uri, target_range: l.range, target_selection_range: l.range }
}

#[allow(dead_code)]
type _Unused<'a> = Context<'a, ()>;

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
