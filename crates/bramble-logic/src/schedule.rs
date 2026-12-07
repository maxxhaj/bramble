//! Scheduling time maths.

/// When "at 07:30" next happens, in unix seconds (local clock; tomorrow if it has passed).
pub fn next_at(now: i64, tz: i64, h: u32, m: u32) -> i64 {
    let local = now + tz;
    let day = local - local.rem_euclid(86400);
    let mut t = day + h as i64 * 3600 + m as i64 * 60;
    if t <= local + 30 {
        t += 86400;
    }
    t - tz
}


#[cfg(test)]
mod tests {
    use super::next_at;

    #[test]
    fn at_picks_the_next_time_it_is_that_o_clock() {
        let tz = 19800;
        let now = 1_796_670_000;
        let t = next_at(now, tz, 7, 30);
        assert!(t > now && t - now <= 86400 + 60);
        assert_eq!((t + tz) % 86400, 7 * 3600 + 30 * 60);
    }
}
