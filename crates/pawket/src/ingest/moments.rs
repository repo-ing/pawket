//! Which moments of a video its key pictures come from.

use pawket_core::SCENE_GAP_MS;

/// Up to `places` moments before `end_ms`, in order: the opening, then scene
/// changes, then evenly spaced ones between those, so a talk with a single
/// shot is covered too. Never two within `SCENE_GAP_MS`.
pub fn choose(changes_ms: &[u64], end_ms: u64, places: usize) -> Vec<u64> {
    if places == 0 {
        return Vec::new();
    }
    let mut chosen = vec![0];
    let mut changes: Vec<u64> = changes_ms
        .iter()
        .copied()
        .filter(|at| *at < end_ms)
        .collect();
    // The change farthest from everything chosen comes first. When there are
    // too many, the ones taken still cover the whole video.
    while chosen.len() < places {
        let farthest = changes
            .iter()
            .enumerate()
            .map(|(index, at)| (distance(&chosen, *at), u64::MAX - at, index))
            // On a tie, the earlier one.
            .max();
        match farthest {
            Some((distance, _, index)) if distance >= SCENE_GAP_MS => {
                chosen.push(changes.swap_remove(index));
            }
            _ => break,
        }
    }
    chosen.sort_unstable();
    fill(chosen, end_ms, places)
}

fn distance(chosen: &[u64], at_ms: u64) -> u64 {
    let distances = chosen.iter().map(|other| other.abs_diff(at_ms));
    distances.min().unwrap_or(u64::MAX)
}

/// Put the remaining places in the widest gaps, evenly within each.
fn fill(chosen: Vec<u64>, end_ms: u64, places: usize) -> Vec<u64> {
    let ends = chosen.iter().skip(1).copied().chain([end_ms]);
    // Each gap: where it starts, its length, and the parts it is cut into.
    let mut gaps: Vec<(u64, u64, u64)> = chosen
        .iter()
        .zip(ends)
        .map(|(start, end)| (*start, end.saturating_sub(*start), 1))
        .collect();
    for _ in chosen.len()..places {
        let widest = gaps
            .iter_mut()
            .filter(|(_, length, parts)| length / (parts + 1) >= SCENE_GAP_MS)
            .max_by_key(|(start, length, parts)| (length / parts, u64::MAX - *start));
        match widest {
            Some((_, _, parts)) => *parts += 1,
            None => break,
        }
    }
    gaps.into_iter()
        .flat_map(|(start, length, parts)| (0..parts).map(move |n| start + length * n / parts))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_video_without_scene_changes_is_covered_evenly() {
        assert_eq!(choose(&[], 120_000, 4), [0, 30_000, 60_000, 90_000]);
        assert_eq!(choose(&[], 600_000, 12).len(), 12);
        assert_eq!(choose(&[], 600_000, 1), [0]);
        assert!(choose(&[], 600_000, 0).is_empty());
    }

    #[test]
    fn scene_changes_come_first_and_the_widest_gaps_are_filled() {
        assert_eq!(
            choose(&[10_000, 20_000], 100_000, 5),
            [0, 10_000, 20_000, 46_666, 73_333]
        );
        // As many changes as places: nothing is added.
        assert_eq!(choose(&[10_000, 20_000], 100_000, 3), [0, 10_000, 20_000]);
    }

    #[test]
    fn too_many_scene_changes_are_thinned_out_across_the_video() {
        // A busy first minute, then one change every minute.
        let changes: Vec<u64> = (1..30)
            .map(|n| n * 2_000)
            .chain((2..10).map(|n| n * 60_000))
            .collect();
        let chosen = choose(&changes, 600_000, 6);
        assert_eq!(chosen.len(), 6);
        assert!(chosen.windows(2).all(|pair| pair[1] - pair[0] >= 60_000));
        assert_eq!(chosen.last(), Some(&540_000));
    }

    #[test]
    fn moments_stay_apart_and_inside_the_video() {
        assert_eq!(choose(&[], 1_500, 12), [0]);
        assert_eq!(choose(&[], 0, 12), [0]);
        assert_eq!(choose(&[], 7_000, 50), [0, 2_333, 4_666]);
        // Changes too close to the opening or past the end are left out.
        assert_eq!(choose(&[500, 9_000], 5_000, 12), [0, 2_500]);
    }
}
