//! Where each beat falls when the tempo changes within a song.

use serde::{Deserialize, Serialize};

/// From this beat on, the song has another tempo. Kept in beats, so that it
/// stays in its bar when an earlier tempo is edited.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TempoChange {
    pub id: u64,
    pub beat: f64,
    pub bpm: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TempoMap {
    /// Time in seconds, beat and tempo where each part begins.
    parts: Vec<(f64, f64, f64)>,
}

impl TempoMap {
    pub fn new(bpm: f64, changes: &[TempoChange]) -> Self {
        let mut parts = vec![(0.0, 0.0, bpm.max(1.0))];
        let mut order: Vec<&TempoChange> = changes.iter().filter(|c| c.beat > 0.0).collect();
        order.sort_by(|a, b| a.beat.total_cmp(&b.beat));
        for c in order {
            let (time, beat, bpm) = *parts.last().unwrap();
            parts.push((time + (c.beat - beat) * 60.0 / bpm, c.beat, c.bpm.max(1.0)));
        }
        TempoMap { parts }
    }

    fn part(&self, inside: impl Fn(&(f64, f64, f64)) -> bool) -> (f64, f64, f64) {
        self.parts[self.parts.partition_point(inside).max(1) - 1]
    }

    pub fn beat(&self, t: f64) -> f64 {
        let (time, beat, bpm) = self.part(|p| p.0 <= t);
        beat + (t - time) * bpm / 60.0
    }

    pub fn time(&self, b: f64) -> f64 {
        let (time, beat, bpm) = self.part(|p| p.1 <= b);
        time + (b - beat) * 60.0 / bpm
    }

    pub fn bpm(&self, t: f64) -> f64 {
        // A place that was rounded to a sample may lie just before the change.
        self.part(|p| p.0 <= t + 1e-4).2
    }

    pub fn fastest(&self) -> f64 {
        self.parts.iter().map(|p| p.2).fold(0.0, f64::max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beats_and_times_go_both_ways() {
        let change = |beat, bpm| TempoChange { id: 0, beat, bpm };
        // Out of order on purpose: 120 until beat 8, 60 until beat 12, then 240.
        let m = TempoMap::new(120.0, &[change(12.0, 240.0), change(8.0, 60.0)]);
        for (b, t) in [(0.0, 0.0), (4.0, 2.0), (8.0, 4.0), (10.0, 6.0), (12.0, 8.0), (16.0, 9.0), (-2.0, -1.0)] {
            assert!((m.time(b) - t).abs() < 1e-9 && (m.beat(t) - b).abs() < 1e-9, "{b} {t}");
        }
        assert_eq!([3.9, 4.0, 7.9, 8.0].map(|t| m.bpm(t)), [120.0, 60.0, 60.0, 240.0]);
        assert_eq!(m.fastest(), 240.0);
    }
}
