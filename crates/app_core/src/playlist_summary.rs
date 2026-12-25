//! What a playlist's header says about its tracks.

use std::collections::HashMap;

/// The first `limit` distinct ids, in order of first appearance.
pub fn distinct_ids(ids: impl Iterator<Item = Option<i64>>, limit: usize) -> Vec<i64> {
    let mut out: Vec<i64> = Vec::with_capacity(limit);
    for id in ids.flatten() {
        if out.len() == limit {
            break;
        }
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

pub fn total_ms(durations: impl Iterator<Item = Option<i64>>) -> i64 {
    durations.flatten().filter(|ms| *ms > 0).sum()
}

/// The `limit` most frequent non-empty names, most tracks first; a tie keeps
/// the order the names first appear in.
pub fn top_names<'a>(names: impl Iterator<Item = &'a str>, limit: usize) -> Vec<&'a str> {
    // name → (tracks, first appearance); All tracks can be a whole library
    let mut counts: HashMap<&str, (usize, usize)> = HashMap::new();
    for (ix, name) in names.filter(|n| !n.is_empty()).enumerate() {
        counts.entry(name).or_insert((0, ix)).0 += 1;
    }
    let mut ranked: Vec<(&str, (usize, usize))> = counts.into_iter().collect();
    ranked.sort_unstable_by_key(|(_, (count, first))| (std::cmp::Reverse(*count), *first));
    ranked.into_iter().take(limit).map(|(n, _)| n).collect()
}

/// `1:02:03` from an hour up, else `4:05`: digits read the same in every
/// language.
pub fn fmt_total(ms: i64) -> String {
    let secs = ms.max(0) / 1_000;
    let (h, m, s) = (secs / 3_600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinct_ids_keep_first_appearance_and_skip_missing() {
        let ids = [Some(3), None, Some(1), Some(3), Some(2), Some(1), Some(9)];
        assert_eq!(distinct_ids(ids.into_iter(), 3), vec![3, 1, 2]);
        assert_eq!(distinct_ids(ids.into_iter(), 10), vec![3, 1, 2, 9]);
        assert!(distinct_ids([None, None].into_iter(), 4).is_empty());
    }

    #[test]
    fn total_ignores_unknown_and_negative_durations() {
        let durations = [Some(60_000), None, Some(-5), Some(1_500)];
        assert_eq!(total_ms(durations.into_iter()), 61_500);
    }

    #[test]
    fn top_names_rank_by_count_then_first_appearance() {
        let names = ["B", "A", "", "A", "C", "B", "D"];
        assert_eq!(top_names(names.into_iter(), 3), vec!["B", "A", "C"]);
        assert_eq!(top_names(["X"].into_iter(), 3), vec!["X"]);
        assert!(top_names([""].into_iter(), 3).is_empty());
    }

    #[test]
    fn totals_read_as_clock_time() {
        assert_eq!(fmt_total(0), "0:00");
        assert_eq!(fmt_total(65_000), "1:05");
        assert_eq!(fmt_total(59 * 60_000 + 59_999), "59:59");
        assert_eq!(fmt_total(3_600_000), "1:00:00");
        assert_eq!(fmt_total(2 * 3_600_000 + 13 * 60_000 + 5_000), "2:13:05");
    }
}
