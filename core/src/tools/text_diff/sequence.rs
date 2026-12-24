//! Differences between two sequences of numbers, where each distinct element
//! has its own number.

use std::collections::HashMap;
use std::ops::Range;

/// The elements `a` of the first sequence were replaced by the elements `b` of the second.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub a: Range<usize>,
    pub b: Range<usize>,
}

/// Edits to look for before giving up on the smallest difference.
const MAX_EDITS: usize = 1500;

/// Finds a small set of changes. It is the smallest one (Myers) unless the
/// texts are large and very different; then lines that appear once in both
/// texts split the problem (patience), so the time stays bounded.
pub fn diff(a: &[u32], b: &[u32]) -> Vec<Change> {
    let mut changes: Vec<Change> = Vec::new();
    let mut add = |new: Change| {
        if new.a.is_empty() && new.b.is_empty() {
            return;
        }
        match changes.last_mut() {
            Some(last) if last.a.end == new.a.start && last.b.end == new.b.start => {
                last.a.end = new.a.end;
                last.b.end = new.b.end;
            }
            _ => changes.push(new),
        }
    };
    // Ranges to compare, the next one last.
    let mut pending = vec![(0..a.len(), 0..b.len())];
    while let Some((mut x, mut y)) = pending.pop() {
        while !x.is_empty() && !y.is_empty() && a[x.start] == b[y.start] {
            x.start += 1;
            y.start += 1;
        }
        while !x.is_empty() && !y.is_empty() && a[x.end - 1] == b[y.end - 1] {
            x.end -= 1;
            y.end -= 1;
        }
        if x.is_empty() || y.is_empty() {
            add(Change { a: x, b: y });
            continue;
        }
        if let Some(exact) = myers(&a[x.clone()], &b[y.clone()]) {
            for change in exact {
                add(Change { a: x.start + change.a.start..x.start + change.a.end, b: y.start + change.b.start..y.start + change.b.end });
            }
            continue;
        }
        let anchors = unique_anchors(a, x.clone(), b, y.clone());
        if anchors.is_empty() {
            add(Change { a: x, b: y });
            continue;
        }
        let mut ranges = Vec::with_capacity(anchors.len() + 1);
        let (mut previous_a, mut previous_b) = (x.start, y.start);
        for (i, j) in anchors {
            ranges.push((previous_a..i, previous_b..j));
            (previous_a, previous_b) = (i + 1, j + 1);
        }
        ranges.push((previous_a..x.end, previous_b..y.end));
        pending.extend(ranges.into_iter().rev());
    }
    changes
}

/// Myers' greedy algorithm. `None` when it needs more than `MAX_EDITS`.
fn myers(a: &[u32], b: &[u32]) -> Option<Vec<Change>> {
    let limit = (a.len() + b.len()).min(MAX_EDITS);
    let offset = limit + 1;
    // Furthest element of `a` reached in each diagonal.
    let mut reach = vec![0i32; 2 * limit + 3];
    let mut trace: Vec<Vec<i32>> = Vec::new();
    for edits in 0..=limit {
        // Only the diagonals from -edits to edits are needed to walk back.
        trace.push(reach[offset - edits - 1..offset + edits + 2].to_vec());
        let mut at = offset - edits;
        while at <= offset + edits {
            let down = at == offset - edits || (at != offset + edits && reach[at - 1] < reach[at + 1]);
            let mut x = if down { reach[at + 1] as usize } else { reach[at - 1] as usize + 1 };
            let mut y = x + offset - at;
            while x < a.len() && y < b.len() && a[x] == b[y] {
                x += 1;
                y += 1;
            }
            reach[at] = x as i32;
            if x >= a.len() && y >= b.len() {
                return Some(walk_back(&trace, a.len(), b.len()));
            }
            at += 2;
        }
    }
    None
}

fn walk_back(trace: &[Vec<i32>], mut x: usize, mut y: usize) -> Vec<Change> {
    let mut changes = Vec::with_capacity(trace.len());
    for (edits, reach) in trace.iter().enumerate().skip(1).rev() {
        // The middle of `reach` is the diagonal 0.
        let center = edits + 1;
        let at = center + x - y;
        let down = at == center - edits || (at != center + edits && reach[at - 1] < reach[at + 1]);
        let previous = if down { at + 1 } else { at - 1 };
        let start_a = reach[previous] as usize;
        let start_b = start_a + center - previous;
        let (end_a, end_b) = if down { (start_a, start_b + 1) } else { (start_a + 1, start_b) };
        changes.push(Change { a: start_a..end_a, b: start_b..end_b });
        (x, y) = (start_a, start_b);
    }
    changes.reverse();
    changes
}

/// Elements that appear exactly once in each range, in the longest common order.
fn unique_anchors(a: &[u32], x: Range<usize>, b: &[u32], y: Range<usize>) -> Vec<(usize, usize)> {
    let once = |list: &[u32], range: Range<usize>| {
        let mut found: HashMap<u32, Option<usize>> = HashMap::new();
        for i in range {
            found.entry(list[i]).and_modify(|place| *place = None).or_insert(Some(i));
        }
        found
    };
    let in_b = once(b, y);
    let mut pairs: Vec<(usize, usize)> = once(a, x).into_iter().filter_map(|(value, i)| Some((i?, (*in_b.get(&value)?)?))).collect();
    pairs.sort_unstable();

    // Longest increasing subsequence of the positions in b.
    let mut tails: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = vec![None; pairs.len()];
    for (i, &(_, y)) in pairs.iter().enumerate() {
        let at = tails.partition_point(|&tail| pairs[tail].1 < y);
        if at > 0 {
            before[i] = Some(tails[at - 1]);
        }
        if at < tails.len() {
            tails[at] = i;
        } else {
            tails.push(i);
        }
    }
    let mut anchors = Vec::with_capacity(tails.len());
    let mut next = tails.last().copied();
    while let Some(i) = next {
        anchors.push(pairs[i]);
        next = before[i];
    }
    anchors.reverse();
    anchors
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Small deterministic generator, so failures can be repeated.
    fn random(mut seed: u64) -> impl FnMut(u32) -> u32 {
        move |limit| {
            seed = (seed.wrapping_mul(6_364_136_223_846_793_005)).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 33) % u64::from(limit)) as u32
        }
    }

    fn check(a: &[u32], b: &[u32]) -> usize {
        let (mut x, mut y, mut edits) = (0, 0, 0);
        let end = Change { a: a.len()..a.len(), b: b.len()..b.len() };
        for Change { a: from, b: to } in diff(a, b).into_iter().chain([end]) {
            assert_eq!(a[x..from.start], b[y..to.start]);
            edits += from.len() + to.len();
            (x, y) = (from.end, to.end);
        }
        edits
    }

    #[test]
    fn is_correct_and_the_smallest_for_random_inputs() {
        let mut next = random(7);
        for _ in 0..2000 {
            let mut list = || {
                let length = next(14);
                (0..length).map(|_| next(4)).collect::<Vec<_>>()
            };
            let (a, b) = (list(), list());
            let mut row = vec![0; b.len() + 1];
            for x in &a {
                let mut out = vec![0];
                for (j, y) in b.iter().enumerate() {
                    out.push(if x == y { row[j] + 1 } else { out[j].max(row[j + 1]) });
                }
                row = out;
            }
            assert_eq!(check(&a, &b), a.len() + b.len() - 2 * row[b.len()]);
        }
    }

    #[test]
    fn stays_correct_and_quick_when_large_texts_differ_a_lot() {
        let mut next = random(3);
        let a: Vec<u32> = (0..60_000).collect();
        let mut b = Vec::new();
        for &x in &a {
            if next(10) >= 3 {
                b.push(x);
                if next(10) >= 7 {
                    b.push(100_000 + next(50));
                }
            }
        }
        let start = std::time::Instant::now();
        check(&a, &b);
        let mut noise = || (0..40_000).map(|_| next(9)).collect::<Vec<_>>();
        let (a, b) = (noise(), noise());
        check(&a, &b);
        assert!(start.elapsed().as_secs() < 8);
    }
}
