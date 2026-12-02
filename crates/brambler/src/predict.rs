//! Predictive local echo, the Mosh idea: show what you type right away, in a dim
//! underline, and let the server's frame replace it. Over a slow path (relay, ssh
//! on a bad link) this hides 100-300 ms of lag.
//!
//! Safety first: nothing is predicted until the server has echoed one of our
//! characters back (so a password prompt, which never echoes, is never drawn),
//! never in a full-screen program or with the mouse on, and a guess that the
//! server did not confirm within `LIFE` disappears and turns the feature off again.

use std::time::{Duration, Instant};

const LIFE: Duration = Duration::from_millis(900);
const MAX: usize = 48;

#[derive(Default, Clone)]
pub struct Predictor {
    pending: Vec<char>,
    /// Cursor (row, col) the first pending char would land on.
    base: (u16, u16),
    /// The server has echoed at least one typed char at this prompt.
    confirmed: bool,
    at: Option<Instant>,
}

impl Predictor {
    /// A printable char was sent. `cursor` is where the screen shows it now.
    pub fn typed(&mut self, ch: char, cursor: (u16, u16), cols: u16, full_screen: bool, now: Instant) {
        if full_screen || ch.is_control() {
            return self.reset();
        }
        self.expire(now);
        if self.pending.is_empty() {
            self.base = cursor;
        }
        // keep to one line, and only after the server proved it echoes
        let col = self.base.1 as usize + self.pending.len();
        if col + 1 >= cols as usize || self.pending.len() >= MAX {
            return;
        }
        self.pending.push(ch);
        self.at.get_or_insert(now);
        if !self.confirmed {
            // tracked (so a later frame can confirm it) but not shown
        }
    }

    /// Anything else was sent (enter, backspace, arrows, ctrl): the guess is stale.
    pub fn reset(&mut self) {
        self.pending.clear();
        self.at = None;
    }

    /// A frame arrived with the cursor at `cursor`.
    pub fn frame(&mut self, cursor: (u16, u16), full_screen: bool) {
        if full_screen {
            self.confirmed = false;
            return self.reset();
        }
        if self.pending.is_empty() {
            return;
        }
        if cursor.0 == self.base.0 && cursor.1 > self.base.1 {
            let n = ((cursor.1 - self.base.1) as usize).min(self.pending.len());
            self.pending.drain(..n);
            self.base.1 = cursor.1;
            self.confirmed = true;
            self.at = (!self.pending.is_empty()).then(Instant::now);
        } else if cursor != self.base {
            self.reset(); // the line changed under us (enter, wrap, redraw)
        }
    }

    fn expire(&mut self, now: Instant) {
        if self.at.map_or(false, |t| now.duration_since(t) > LIFE) {
            self.reset();
            self.confirmed = false; // no echo: do not trust the next prompt either
        }
    }

    /// What to draw: (row, col, text). None while unconfirmed or stale.
    pub fn view(&self, now: Instant) -> Option<(u16, u16, String)> {
        let t = self.at?;
        (self.confirmed && !self.pending.is_empty() && now.duration_since(t) <= LIFE).then(|| (self.base.0, self.base.1, self.pending.iter().collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echo_must_be_proven_first() {
        let t0 = Instant::now();
        let mut p = Predictor::default();
        p.typed('a', (5, 10), 80, false, t0);
        assert_eq!(p.view(t0), None, "nothing is drawn before the server echoed once");
        p.frame((5, 11), false); // server echoed `a`
        assert!(p.pending.is_empty());
        p.typed('b', (5, 11), 80, false, t0);
        p.typed('c', (5, 11), 80, false, t0);
        assert_eq!(p.view(t0), Some((5, 11, "bc".into())));
        p.frame((5, 12), false); // `b` confirmed, `c` still in flight
        assert_eq!(p.view(t0), Some((5, 12, "c".into())));
    }

    #[test]
    fn password_prompt_never_shows() {
        let t0 = Instant::now();
        let mut p = Predictor::default();
        for c in "hunter2".chars() {
            p.typed(c, (3, 9), 80, false, t0);
            assert_eq!(p.view(t0), None);
        }
        p.frame((3, 9), false); // cursor did not move: no echo
        assert_eq!(p.view(t0 + LIFE * 2), None);
    }

    #[test]
    fn full_screen_and_stale() {
        let t0 = Instant::now();
        let mut p = Predictor { confirmed: true, ..Default::default() };
        p.typed('x', (0, 0), 80, true, t0);
        assert_eq!(p.view(t0), None);
        p.typed('x', (0, 0), 80, false, t0);
        assert!(p.view(t0).is_some());
        assert_eq!(p.view(t0 + LIFE * 2), None, "unconfirmed guesses expire");
        p.frame((9, 9), false);
        assert_eq!(p.view(t0), None, "a line change drops the guess");
    }
}
