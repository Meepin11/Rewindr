//! Pure, hardware-free logic for the rolling replay buffer.
//!
//! The recorder writes short MPEG-TS segments. Every segment is stamped with the
//! wall-clock time (unix epoch milliseconds) at which it started, so that a hotkey
//! press (also a wall-clock time) can be mapped to an exact range of segments.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// A gap larger than this between two adjacent segments means footage is missing
/// (capture restarted, monitor switched, PC slept...). Clips never silently bridge it.
pub const GAP_TOLERANCE_MS: i64 = 750;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub file: PathBuf,
    /// Wall clock start, unix epoch ms.
    pub start_ms: i64,
    pub dur_ms: i64,
    /// Incremented whenever the capture pipeline is (re)started or the source monitor
    /// changes. Segments from different epochs are never joined into one clip.
    pub epoch: u32,
}

impl Segment {
    pub fn end_ms(&self) -> i64 {
        self.start_ms + self.dur_ms
    }
}

/// What to export: a list of segments plus where inside the first one to begin.
#[derive(Debug, Clone, PartialEq)]
pub struct Selection {
    pub segments: Vec<Segment>,
    /// Milliseconds to skip at the start of the first segment (used with `-ss`).
    pub trim_start_ms: i64,
    /// Requested clip length in ms (what `-t` should be, from the trimmed start).
    pub duration_ms: i64,
    /// Actual footage available at the front is shorter than requested.
    pub short_at_start_ms: i64,
    /// Actual footage available at the end is shorter than requested.
    pub short_at_end_ms: i64,
}

/// Wall-clock window of a clip: `[press - pre, press + post]`.
pub fn clip_window(press_ms: i64, pre_s: u32, post_s: u32) -> (i64, i64) {
    (press_ms - pre_s as i64 * 1000, press_ms + post_s as i64 * 1000)
}

/// True once the buffer contains footage up to `end_ms` (with the segment currently
/// being written not counted, since it is not finished yet).
pub fn covers_end(segments: &[Segment], end_ms: i64) -> bool {
    segments.last().map(|s| s.end_ms() >= end_ms).unwrap_or(false)
}

/// Pick the segments needed for `[start_ms, end_ms]`.
///
/// Only the contiguous run (same epoch, no gaps) that contains the press point
/// (`anchor_ms`) is used so a clip never jumps across missing footage.
pub fn select_segments(
    segments: &[Segment],
    start_ms: i64,
    end_ms: i64,
    anchor_ms: i64,
) -> Option<Selection> {
    if segments.is_empty() || end_ms <= start_ms {
        return None;
    }
    // Split into contiguous runs.
    let mut runs: Vec<Vec<&Segment>> = Vec::new();
    for s in segments {
        match runs.last_mut() {
            Some(run)
                if run.last().map(|p| p.epoch == s.epoch).unwrap_or(false)
                    && (s.start_ms - run.last().unwrap().end_ms()).abs() <= GAP_TOLERANCE_MS =>
            {
                run.push(s)
            }
            _ => runs.push(vec![s]),
        }
    }
    // Run that contains the anchor, else the run whose end is nearest to it.
    let run = runs
        .iter()
        .find(|r| r.first().unwrap().start_ms <= anchor_ms && r.last().unwrap().end_ms() >= anchor_ms)
        .or_else(|| {
            runs.iter()
                .min_by_key(|r| (r.last().unwrap().end_ms() - anchor_ms).abs())
        })?;

    let run_start = run.first().unwrap().start_ms;
    let run_end = run.last().unwrap().end_ms();
    let eff_start = start_ms.max(run_start);
    let eff_end = end_ms.min(run_end);
    if eff_end <= eff_start {
        return None;
    }
    let chosen: Vec<Segment> = run
        .iter()
        .filter(|s| s.end_ms() > eff_start && s.start_ms < eff_end)
        .map(|s| (*s).clone())
        .collect();
    if chosen.is_empty() {
        return None;
    }
    let trim = (eff_start - chosen[0].start_ms).max(0);
    Some(Selection {
        segments: chosen,
        trim_start_ms: trim,
        duration_ms: eff_end - eff_start,
        short_at_start_ms: (eff_start - start_ms).max(0),
        short_at_end_ms: (end_ms - eff_end).max(0),
    })
}

/// Segments that can be deleted: older than `keep_ms` before `now_ms` and not inside
/// any pinned window (windows of clip requests that are still pending / exporting).
pub fn prunable(
    segments: &[Segment],
    now_ms: i64,
    keep_ms: i64,
    pinned: &[(i64, i64)],
) -> Vec<Segment> {
    let cutoff = now_ms - keep_ms;
    segments
        .iter()
        .filter(|s| s.end_ms() < cutoff)
        .filter(|s| !pinned.iter().any(|(a, b)| s.end_ms() > *a && s.start_ms < *b))
        .cloned()
        .collect()
}

/// Length (ms) of the newest continuous stretch of footage: the last segment plus every earlier
/// one of the same epoch with no gap. This is what a clip pressed *now* could actually contain.
pub fn contiguous_tail_ms(segments: &[Segment]) -> i64 {
    let Some(last) = segments.last() else { return 0 };
    let mut start = last.start_ms;
    for s in segments.iter().rev().skip(1) {
        if s.epoch == last.epoch && (start - s.end_ms()).abs() <= GAP_TOLERANCE_MS {
            start = s.start_ms;
        } else {
            break;
        }
    }
    last.end_ms() - start
}

/// How long the buffer must be retained: the longest preset plus a safety margin.
pub fn required_retention_ms(max_pre_s: u32, segment_ms: i64) -> i64 {
    max_pre_s as i64 * 1000 + segment_ms * 3 + 2000
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(i: i64, epoch: u32) -> Segment {
        Segment {
            file: PathBuf::from(format!("seg_{i}.ts")),
            start_ms: 1_000_000 + i * 2000,
            dur_ms: 2000,
            epoch,
        }
    }
    fn run(n: i64, epoch: u32) -> Vec<Segment> {
        (0..n).map(|i| seg(i, epoch)).collect()
    }

    #[test]
    fn window_math_with_post_duration() {
        // press at 10:00:00 with 60s pre and 15s post => 09:59:00 .. 10:00:15
        let press = 36_000_000;
        let (a, b) = clip_window(press, 60, 15);
        assert_eq!(a, press - 60_000);
        assert_eq!(b, press + 15_000);
    }

    #[test]
    fn default_zero_post_ends_at_press() {
        let (a, b) = clip_window(500_000, 30, 0);
        assert_eq!((a, b), (470_000, 500_000));
    }

    #[test]
    fn selects_exact_range_with_trim() {
        let segs = run(30, 0); // 60s of footage starting at 1_000_000
        let press = 1_000_000 + 41_000;
        let (a, b) = clip_window(press, 10, 0);
        let sel = select_segments(&segs, a, b, press).unwrap();
        // start = 1_031_000 -> falls in segment index 15 (starts 1_030_000) with 1000ms trim
        assert_eq!(sel.segments.first().unwrap().file, PathBuf::from("seg_15.ts"));
        assert_eq!(sel.trim_start_ms, 1000);
        assert_eq!(sel.duration_ms, 10_000);
        assert_eq!(sel.short_at_start_ms, 0);
        assert_eq!(sel.short_at_end_ms, 0);
        assert!(sel.segments.last().unwrap().end_ms() >= b);
    }

    #[test]
    fn short_buffer_reports_shortfall() {
        let segs = run(5, 0); // 10s of footage
        let press = 1_000_000 + 10_000;
        let (a, b) = clip_window(press, 60, 0);
        let sel = select_segments(&segs, a, b, press).unwrap();
        assert_eq!(sel.duration_ms, 10_000);
        assert_eq!(sel.short_at_start_ms, 50_000);
    }

    #[test]
    fn post_hotkey_waits_for_future_segments() {
        let mut segs = run(10, 0); // 20s
        let press = 1_000_000 + 20_000;
        let (_, end) = clip_window(press, 10, 15);
        assert!(!covers_end(&segs, end));
        for i in 10..18 {
            segs.push(seg(i, 0));
        }
        assert!(covers_end(&segs, end));
        let (a, b) = clip_window(press, 10, 15);
        let sel = select_segments(&segs, a, b, press).unwrap();
        assert_eq!(sel.duration_ms, 25_000);
        assert_eq!(sel.short_at_end_ms, 0);
    }

    #[test]
    fn never_bridges_epoch_change() {
        let mut segs = run(10, 0);
        // monitor switched: new epoch, contiguous in time but different source
        for i in 10..20 {
            segs.push(seg(i, 1));
        }
        let press = 1_000_000 + 38_000; // inside epoch 1
        let (a, b) = clip_window(press, 30, 0);
        let sel = select_segments(&segs, a, b, press).unwrap();
        assert!(sel.segments.iter().all(|s| s.epoch == 1));
        assert_eq!(sel.short_at_start_ms, 30_000 - 18_000);
    }

    #[test]
    fn never_bridges_time_gap() {
        let mut segs = run(5, 0);
        let mut later = run(5, 0);
        for s in later.iter_mut() {
            s.start_ms += 60_000; // 50s gap (sleep / capture crash)
        }
        segs.extend(later);
        let press = segs.last().unwrap().end_ms();
        let (a, b) = clip_window(press, 120, 0);
        let sel = select_segments(&segs, a, b, press).unwrap();
        assert_eq!(sel.segments.len(), 5);
        assert!(sel.short_at_start_ms > 0);
    }

    #[test]
    fn overlapping_requests_pin_shared_segments() {
        let segs = run(100, 0);
        let now = segs.last().unwrap().end_ms();
        // two overlapping pending clips
        let pinned = vec![(now - 120_000, now - 30_000), (now - 90_000, now)];
        let del = prunable(&segs, now, 20_000, &pinned);
        // everything older than now-120s is deletable; nothing inside either window
        assert!(del.iter().all(|s| s.end_ms() <= now - 120_000 + 2000));
        assert!(!del.is_empty());
        let none = prunable(&segs, now, 20_000, &[(0, now)]);
        assert!(none.is_empty());
    }

    #[test]
    fn empty_or_inverted_returns_none() {
        assert!(select_segments(&[], 0, 10, 5).is_none());
        let segs = run(3, 0);
        assert!(select_segments(&segs, 10, 5, 7).is_none());
        // window entirely before the buffer
        assert!(select_segments(&segs, 0, 1000, 500).is_none());
    }

    #[test]
    fn contiguous_tail_ignores_old_epochs_and_gaps() {
        assert_eq!(contiguous_tail_ms(&[]), 0);
        let mut segs = run(10, 0); // 20 s old epoch
        for i in 10..13 {
            segs.push(seg(i, 1)); // 6 s new epoch, time-contiguous but a different source
        }
        assert_eq!(contiguous_tail_ms(&segs), 6_000);
        let mut gap = run(5, 0);
        let mut later = run(3, 0);
        for s in later.iter_mut() {
            s.start_ms += 60_000;
        }
        gap.extend(later);
        assert_eq!(contiguous_tail_ms(&gap), 6_000);
        assert_eq!(contiguous_tail_ms(&run(7, 2)), 14_000);
    }

    #[test]
    fn retention_covers_longest_preset() {
        assert!(required_retention_ms(300, 2000) > 300_000);
    }
}
