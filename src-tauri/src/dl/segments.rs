//! Pure download maths: how a file is cut into segments (one per
//! connection), how a running segment is split in two when a connection frees
//! up (IDM's dynamic segmentation), what survives a restart, the speed
//! limiter's token bucket, and retry back-off. Unit tested.

use serde::{Deserialize, Serialize};

/// The smallest piece worth its own connection.
pub const MIN_SEGMENT: u64 = 1024 * 1024;
/// `end` of a segment whose size the server didn't say.
pub const UNKNOWN_END: u64 = u64::MAX;

/// Bytes `start..end` of the file (end exclusive); `done` of them are written.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub start: u64,
    pub end: u64,
    pub done: u64,
}

impl Segment {
    pub fn pos(&self) -> u64 {
        self.start + self.done
    }
    pub fn remaining(&self) -> u64 {
        self.end.saturating_sub(self.pos())
    }
    pub fn is_complete(&self) -> bool {
        self.pos() >= self.end
    }
}

/// Bytes written so far.
pub fn received(segments: &[Segment]) -> u64 {
    segments.iter().map(|s| s.done).sum()
}

/// Cuts a file of `size` bytes into up to `connections` equal segments of at
/// least `min` bytes each. Unknown size: one open-ended segment.
pub fn initial_segments(size: Option<u64>, connections: usize, min: u64) -> Vec<Segment> {
    let Some(size) = size else {
        return vec![Segment {
            start: 0,
            end: UNKNOWN_END,
            done: 0,
        }];
    };
    if size == 0 {
        return vec![Segment {
            start: 0,
            end: 0,
            done: 0,
        }];
    }
    let n = (connections.max(1) as u64).min((size / min.max(1)).max(1));
    let len = size / n;
    (0..n)
        .map(|i| Segment {
            start: i * len,
            end: if i == n - 1 { size } else { (i + 1) * len },
            done: 0,
        })
        .collect()
}

/// Dynamic segmentation: a connection is free, so the busy segment with the
/// most left is cut in half and the new half (returned as its index, pushed
/// at the end) goes to the free connection. The running connection just
/// stops at the new end. Segments with less than `2 * min` left are not cut.
pub fn split_largest(segments: &mut Vec<Segment>, busy: &[bool], min: u64) -> Option<usize> {
    let (idx, _) = segments
        .iter()
        .enumerate()
        .filter(|(i, s)| {
            busy.get(*i).copied().unwrap_or(false)
                && s.end != UNKNOWN_END
                && s.remaining() >= 2 * min
        })
        .max_by_key(|(_, s)| s.remaining())?;
    let seg = segments[idx];
    let mid = seg.pos() + seg.remaining() / 2;
    segments[idx].end = mid;
    segments.push(Segment {
        start: mid,
        end: seg.end,
        done: 0,
    });
    Some(segments.len() - 1)
}

/// When part `idx` is finished, its connection carries on into the part
/// that starts where it ended, if no connection has that part: the two
/// become one (the next one keeps what it already has, emptied in place so
/// no index moves). True when it took one.
pub fn adopt_next(segments: &mut [Segment], idx: usize, busy: &[bool]) -> bool {
    let end = segments[idx].end;
    if end == UNKNOWN_END || !segments[idx].is_complete() {
        return false;
    }
    let Some(j) = segments
        .iter()
        .enumerate()
        .position(|(j, s)| j != idx && s.start == end && !s.is_complete() && !busy.get(j).copied().unwrap_or(false))
    else {
        return false;
    };
    let next = segments[j];
    let me = &mut segments[idx];
    me.done = (me.end - me.start) + next.done;
    me.end = next.end;
    segments[j].end = segments[j].start;
    segments[j].done = 0;
    true
}

/// The next segment with bytes left and no connection on it.
pub fn next_idle(segments: &[Segment], busy: &[bool]) -> Option<usize> {
    segments
        .iter()
        .enumerate()
        .find(|(i, s)| !s.is_complete() && !busy.get(*i).copied().unwrap_or(false))
        .map(|(i, _)| i)
}

/// Whether every byte is written (an open-ended segment is closed by its
/// connection when the server ends the body).
pub fn all_complete(segments: &[Segment]) -> bool {
    !segments.is_empty() && segments.iter().all(|s| s.is_complete())
}

/// On resume (after a pause, a crash or a reboot): the saved segments are
/// kept only when the part file is still there, the server still serves
/// ranges and the file is the same size. Otherwise the download starts over.
pub fn reconcile_on_resume(
    saved: &[Segment],
    saved_size: Option<u64>,
    part_len: Option<u64>,
    server_size: Option<u64>,
    server_ranges: bool,
) -> Option<Vec<Segment>> {
    let size = saved_size?;
    if saved.is_empty() || !server_ranges || server_size != Some(size) || part_len.is_none() {
        return None;
    }
    let part_len = part_len?;
    // Every written byte must be inside the part file and the pieces must
    // cover the file without gaps.
    let mut sorted: Vec<Segment> = saved.to_vec();
    sorted.sort_by_key(|s| s.start);
    let mut expect = 0;
    for s in &sorted {
        if s.start != expect || s.end > size || s.done > s.end - s.start || s.pos() > part_len {
            return None;
        }
        expect = s.end;
    }
    (expect == size).then_some(sorted)
}

/// Token bucket shared by every connection under one limit. Returns the new
/// token count and how long to wait (seconds) after taking `n` bytes.
/// Tokens may go negative: that is the debt the wait pays off.
pub fn bucket_take(tokens: f64, rate: f64, elapsed_s: f64, n: f64) -> (f64, f64) {
    if rate <= 0.0 {
        return (0.0, 0.0);
    }
    // Up to a quarter second of burst.
    let cap = rate / 4.0;
    let t = (tokens + elapsed_s * rate).min(cap) - n;
    let wait = if t < 0.0 { -t / rate } else { 0.0 };
    (t, wait)
}

/// Wait before retry `attempt` (1-based): 1, 2, 4, 8, 16, then 30 s.
pub fn backoff_secs(attempt: u32) -> u64 {
    match attempt {
        0 | 1 => 1,
        n => (1u64 << (n - 1).min(5)).min(30),
    }
}

/// Seconds left at `speed` bytes/s, if it can be known.
pub fn eta_secs(received: u64, size: Option<u64>, speed: u64) -> Option<u64> {
    let size = size?;
    (speed > 0 && size >= received).then(|| (size - received).div_ceil(speed))
}

const GB: u64 = 1_000_000_000;

/// Connections for "Auto": more for bigger files.
/// Under 1 GB 4, up to 10 GB 8, over 10 GB 10, over 50 GB 20, over 100 GB 25.
pub fn auto_connections(size: Option<u64>) -> usize {
    match size.unwrap_or(0) {
        s if s > 100 * GB => 25,
        s if s > 50 * GB => 20,
        s if s > 10 * GB => 10,
        s if s >= GB => 8,
        _ => 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_connections_grow_with_the_file() {
        assert_eq!(auto_connections(None), 4);
        assert_eq!(auto_connections(Some(500_000_000)), 4);
        assert_eq!(auto_connections(Some(5 * GB)), 8);
        assert_eq!(auto_connections(Some(20 * GB)), 10);
        assert_eq!(auto_connections(Some(86 * GB)), 20);
        assert_eq!(auto_connections(Some(150 * GB)), 25);
    }

    #[test]
    fn cuts_a_file_into_equal_segments() {
        let segs = initial_segments(Some(10 * MIN_SEGMENT + 3), 4, MIN_SEGMENT);
        assert_eq!(segs.len(), 4);
        assert_eq!(segs[0].start, 0);
        assert_eq!(segs[3].end, 10 * MIN_SEGMENT + 3);
        for w in segs.windows(2) {
            assert_eq!(w[0].end, w[1].start);
        }
        // Small files get fewer connections, never less than one.
        assert_eq!(
            initial_segments(Some(3 * MIN_SEGMENT), 8, MIN_SEGMENT).len(),
            3
        );
        assert_eq!(initial_segments(Some(10), 8, MIN_SEGMENT).len(), 1);
        assert_eq!(
            initial_segments(None, 8, MIN_SEGMENT),
            vec![Segment {
                start: 0,
                end: UNKNOWN_END,
                done: 0
            }]
        );
        assert!(all_complete(&initial_segments(Some(0), 8, MIN_SEGMENT)));
    }

    #[test]
    fn splits_the_busiest_segment_when_a_connection_frees_up() {
        let mut segs = vec![
            Segment {
                start: 0,
                end: 100,
                done: 100,
            },
            Segment {
                start: 100,
                end: 200,
                done: 10,
            },
            Segment {
                start: 200,
                end: 300,
                done: 60,
            },
        ];
        let busy = [false, true, true];
        let new = split_largest(&mut segs, &busy, 10).unwrap();
        assert_eq!(new, 3);
        // Segment 1 had 90 left: cut at 110 + 45.
        assert_eq!(
            segs[1],
            Segment {
                start: 100,
                end: 155,
                done: 10
            }
        );
        assert_eq!(
            segs[3],
            Segment {
                start: 155,
                end: 200,
                done: 0
            }
        );
        // Nothing big enough left: no split.
        let mut small = vec![Segment {
            start: 0,
            end: 15,
            done: 0,
        }];
        assert_eq!(split_largest(&mut small, &[true], 10), None);
        // Idle segments are handed out before anything is split.
        assert_eq!(next_idle(&segs, &[false, true, true, false]), Some(3));
        assert_eq!(received(&segs), 170);
    }

    #[test]
    fn resume_keeps_good_state_and_starts_over_otherwise() {
        let saved = vec![
            Segment {
                start: 50,
                end: 100,
                done: 10,
            },
            Segment {
                start: 0,
                end: 50,
                done: 50,
            },
        ];
        let kept = reconcile_on_resume(&saved, Some(100), Some(100), Some(100), true).unwrap();
        assert_eq!(kept[0].start, 0);
        assert_eq!(received(&kept), 60);
        // Part file gone, file changed on the server, or no ranges: start over.
        assert!(reconcile_on_resume(&saved, Some(100), None, Some(100), true).is_none());
        assert!(reconcile_on_resume(&saved, Some(100), Some(100), Some(120), true).is_none());
        assert!(reconcile_on_resume(&saved, Some(100), Some(100), Some(100), false).is_none());
        // A gap between segments is corrupt state.
        let gap = vec![
            Segment {
                start: 0,
                end: 40,
                done: 40,
            },
            Segment {
                start: 50,
                end: 100,
                done: 0,
            },
        ];
        assert!(reconcile_on_resume(&gap, Some(100), Some(100), Some(100), true).is_none());
        // Written bytes beyond the part file's length can't be trusted.
        assert!(reconcile_on_resume(&saved, Some(100), Some(20), Some(100), true).is_none());
        // Survives a JSON round trip (the state file).
        let json = serde_json::to_string(&kept).unwrap();
        assert_eq!(serde_json::from_str::<Vec<Segment>>(&json).unwrap(), kept);
    }

    #[test]
    fn token_bucket_limits_speed() {
        // 1000 B/s, full bucket (250), take 250: no wait.
        let (t, w) = bucket_take(250.0, 1000.0, 0.0, 250.0);
        assert_eq!((t, w), (0.0, 0.0));
        // Take 500 more right away: half a second of debt.
        let (t, w) = bucket_take(t, 1000.0, 0.0, 500.0);
        assert!((w - 0.5).abs() < 1e-9 && t < 0.0);
        // Unlimited.
        assert_eq!(bucket_take(0.0, 0.0, 1.0, 1e9), (0.0, 0.0));
    }

    #[test]
    fn retries_back_off_and_eta() {
        assert_eq!(
            (1..=8).map(backoff_secs).collect::<Vec<_>>(),
            vec![1, 2, 4, 8, 16, 30, 30, 30]
        );
        assert_eq!(eta_secs(50, Some(150), 10), Some(10));
        assert_eq!(eta_secs(50, None, 10), None);
        assert_eq!(eta_secs(50, Some(150), 0), None);
    }

    #[test]
    fn a_finished_connection_carries_on_into_the_part_nobody_has() {
        let seg = |start, end, done| Segment { start, end, done };
        // Part 1 was refused (no connection); part 0 finished its own bytes.
        let mut segs = vec![seg(0, 100, 100), seg(100, 200, 0), seg(200, 300, 50)];
        assert!(adopt_next(&mut segs, 0, &[true, false, true]));
        assert_eq!(segs[0], seg(0, 200, 100));
        assert!(segs[1].is_complete());
        // Part 2 has a connection: not taken.
        segs[0].done = 200;
        assert!(!adopt_next(&mut segs, 0, &[true, false, true]));
        // Without one, it's taken and keeps the 50 bytes it already had.
        assert!(adopt_next(&mut segs, 0, &[true, false, false]));
        assert_eq!(segs[0], seg(0, 300, 250));
        assert_eq!(segs[0].pos(), 250);
        // An unfinished part never takes another.
        let mut segs = vec![seg(0, 100, 10), seg(100, 200, 0)];
        assert!(!adopt_next(&mut segs, 0, &[true, false]));
    }

}
