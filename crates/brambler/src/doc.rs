//! Tiny markdown for agent prose. Not CommonMark: headings, paragraphs, lists,
//! quotes, fenced code, rules, and inline **bold** *italic* `code` [links](u).
//! Agents write this subset; anything else shows as plain text, never lost.

use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mark {
    Bold,
    Italic,
    Code,
    Link,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Inline {
    pub text: String,
    pub spans: Vec<(Range<usize>, Mark)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Md {
    Heading(u8, Inline),
    Para(Inline),
    /// indent level, ordered number if any
    Item(usize, Option<u32>, Inline),
    Quote(Inline),
    /// language (may be empty), source
    Code(String, String),
    /// `- [ ]` / `- [x]`
    Task(usize, bool, Inline),
    /// header cells, body rows
    Table(Vec<Inline>, Vec<Vec<Inline>>),
    Rule,
}

pub fn parse(src: &str) -> Vec<Md> {
    let mut out = Vec::new();
    let mut para: Vec<&str> = Vec::new();
    let mut code: Option<(String, String)> = None;
    let mut table: Vec<&str> = Vec::new();
    let flush = |para: &mut Vec<&str>, out: &mut Vec<Md>| {
        if !para.is_empty() {
            out.push(Md::Para(inline(&para.join(" "))));
            para.clear();
        }
    };
    for line in src.lines() {
        if let Some((_, buf)) = code.as_mut() {
            if line.trim_start().starts_with("```") {
                let (lang, src) = code.take().unwrap();
                out.push(Md::Code(lang, src.trim_end().to_string()));
            } else {
                buf.push_str(line);
                buf.push('\n');
            }
            continue;
        }
        let t = line.trim_start();
        let indent = (line.len() - t.len()) / 2;
        if t.starts_with('|') {
            flush(&mut para, &mut out);
            table.push(t);
            continue;
        }
        end_table(&mut table, &mut out);
        if let Some(l) = t.strip_prefix("```") {
            flush(&mut para, &mut out);
            code = Some((l.trim().to_string(), String::new()));
        } else if t.is_empty() {
            flush(&mut para, &mut out);
        } else if matches!(t, "---" | "***" | "___") {
            flush(&mut para, &mut out);
            out.push(Md::Rule);
        } else if let Some(h) = t.strip_prefix('#') {
            flush(&mut para, &mut out);
            let extra = h.chars().take_while(|c| *c == '#').count();
            out.push(Md::Heading((extra + 1).min(3) as u8, inline(h.trim_start_matches('#').trim())));
        } else if let Some(q) = t.strip_prefix("> ") {
            flush(&mut para, &mut out);
            out.push(Md::Quote(inline(q)));
        } else if let Some(i) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
            flush(&mut para, &mut out);
            match (i.strip_prefix("[ ] "), i.strip_prefix("[x] ").or_else(|| i.strip_prefix("[X] "))) {
                (Some(r), _) => out.push(Md::Task(indent, false, inline(r))),
                (_, Some(r)) => out.push(Md::Task(indent, true, inline(r))),
                _ => out.push(Md::Item(indent, None, inline(i))),
            }
        } else if let Some((n, rest)) = t.split_once(". ").filter(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) {
            flush(&mut para, &mut out);
            out.push(Md::Item(indent, n.parse().ok(), inline(rest)));
        } else {
            para.push(t);
        }
    }
    if let Some((lang, c)) = code {
        out.push(Md::Code(lang, c.trim_end().to_string())); // unterminated fence while streaming
    }
    end_table(&mut table, &mut out);
    flush(&mut para, &mut out);
    out
}

fn cells(l: &str) -> Vec<Inline> {
    l.trim().trim_matches('|').split('|').map(|c| inline(c.trim())).collect()
}

/// Pipe lines become a table when the second one is a `---|---` rule; otherwise they stay text.
fn end_table(t: &mut Vec<&str>, out: &mut Vec<Md>) {
    if t.is_empty() {
        return;
    }
    let rule = t.get(1).map_or(false, |l| l.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) && l.contains('-'));
    if rule {
        out.push(Md::Table(cells(t[0]), t[2..].iter().map(|l| cells(l)).collect()));
    } else {
        for l in t.iter() {
            out.push(Md::Para(inline(l)));
        }
    }
    t.clear();
}

/// Inline spans. An unclosed marker is plain text, so half-streamed `**bo`
/// never flickers into bold.
pub fn inline(s: &str) -> Inline {
    let c: Vec<char> = s.chars().collect();
    let mut o = Inline::default();
    let mut i = 0;
    while i < c.len() {
        let rest = &c[i..];
        let mark = |open: &str, m: Mark, o: &mut Inline, i: &mut usize| -> bool {
            let n = open.chars().count();
            if !rest.starts_with(&open.chars().collect::<Vec<_>>()) {
                return false;
            }
            let close = (n..rest.len().saturating_sub(n - 1)).find(|&k| rest[k..].starts_with(&open.chars().collect::<Vec<_>>()));
            let Some(k) = close.filter(|&k| k > n) else { return false };
            let start = o.text.len();
            o.text.extend(&rest[n..k]);
            o.spans.push((start..o.text.len(), m));
            *i += k + n;
            true
        };
        if mark("**", Mark::Bold, &mut o, &mut i) || mark("`", Mark::Code, &mut o, &mut i) || mark("*", Mark::Italic, &mut o, &mut i) {
            continue;
        }
        if c[i] == '[' {
            if let Some(close) = rest.iter().position(|&x| x == ']') {
                if rest.get(close + 1) == Some(&'(') {
                    if let Some(end) = rest[close..].iter().position(|&x| x == ')') {
                        let start = o.text.len();
                        o.text.extend(&rest[1..close]);
                        o.spans.push((start..o.text.len(), Mark::Link));
                        i += close + end + 1;
                        continue;
                    }
                }
            }
        }
        o.text.push(c[i]);
        i += 1;
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_subset() {
        let md = parse("# Title\n\nHello **bold** and `code` [x](http://y).\nsame para\n\n- a\n  - b\n1. one\n\n```rust\nfn main() {}\n```\n");
        assert_eq!(md[0], Md::Heading(1, inline("Title")));
        let Md::Para(p) = &md[1] else { panic!() };
        assert_eq!(p.text, "Hello bold and code x. same para");
        assert_eq!(p.spans.iter().map(|s| s.1).collect::<Vec<_>>(), [Mark::Bold, Mark::Code, Mark::Link]);
        assert_eq!(&p.text[p.spans[0].0.clone()], "bold");
        assert!(matches!(md[2], Md::Item(0, None, _)) && matches!(md[3], Md::Item(1, None, _)) && matches!(md[4], Md::Item(0, Some(1), _)));
        assert_eq!(md[5], Md::Code("rust".into(), "fn main() {}".into()));
        // streaming: unclosed markers stay literal, unterminated fence still renders
        assert_eq!(inline("a **bo").text, "a **bo");
        assert_eq!(parse("```\nlet x").pop(), Some(Md::Code("".into(), "let x".into())));
        let t = parse("| a | b |\n|---|---|\n| 1 | **2** |\n\n- [x] done\n- [ ] todo");
        assert!(matches!(&t[0], Md::Table(h, r) if h.len() == 2 && r.len() == 1));
        assert!(matches!(t[1], Md::Task(0, true, _)) && matches!(t[2], Md::Task(0, false, _)));
    }
}
