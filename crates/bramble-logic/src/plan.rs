//! Editable plan cards: what the human's version looks like on the wire.

/// The answer a plan card sends back: one line per step.
pub fn plan_answer(items: &[(char, String)]) -> String {
    items.iter().map(|(m, t)| format!("[{m}] {t}")).collect::<Vec<_>>().join("\n")
}


#[cfg(test)]
mod tests {
    use super::plan_answer;

    #[test]
    fn a_plan_comes_back_as_lines() {
        assert_eq!(plan_answer(&[('x', "a".into()), (' ', "b".into()), ('-', "c".into())]), "[x] a\n[ ] b\n[-] c");
    }
}
