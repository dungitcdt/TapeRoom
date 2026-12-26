//! Finds the parts of a recording where something is to be heard.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rule {
    /// Sound below this level counts as silence, in dB.
    pub threshold: f32,
    /// Shorter pauses are left alone, in seconds.
    pub pause: f64,
    /// Kept in front of each part and behind it, for breaths and echoes.
    pub before: f64,
    pub after: f64,
}

impl Default for Rule {
    fn default() -> Self {
        Rule { threshold: -45.0, pause: 0.6, before: 0.08, after: 0.2 }
    }
}

/// Length of the pieces that are looked at, in seconds.
pub const STEP: f64 = 0.01;
/// Clicks shorter than this do not count as sound.
const CLICK: f64 = 0.03;

/// The parts to keep, given the peak in dB of each piece. In seconds.
pub fn parts(levels: &[f32], len: f64, rule: &Rule) -> Vec<(f64, f64)> {
    let mut found: Vec<(f64, f64)> = vec![];
    for run in levels.iter().enumerate().collect::<Vec<_>>().chunk_by(|a, b| (*a.1 >= rule.threshold) == (*b.1 >= rule.threshold)) {
        let (from, to) = (run[0].0 as f64 * STEP, (run[0].0 + run.len()) as f64 * STEP);
        if *run[0].1 < rule.threshold {
            continue;
        }
        match found.last_mut() {
            Some(last) if from - last.1 < rule.pause => last.1 = to,
            _ => found.push((from, to)),
        }
    }
    found.retain(|(from, to)| to - from >= CLICK);
    let mut kept: Vec<(f64, f64)> = vec![];
    for (from, to) in found {
        let (from, to) = ((from - rule.before).max(0.0), (to + rule.after).min(len));
        match kept.last_mut() {
            Some(last) if from <= last.1 => last.1 = to,
            _ if to > from => kept.push((from, to)),
            _ => {}
        }
    }
    kept
}

/// A threshold a little above the noise of a recording.
pub fn suggest(levels: &[f32]) -> f32 {
    let mut sorted: Vec<f32> = levels.iter().copied().filter(|l| *l > -90.0).collect();
    if sorted.is_empty() {
        return Rule::default().threshold;
    }
    sorted.sort_by(f32::total_cmp);
    let (noise, loud) = (sorted[sorted.len() / 10], sorted[sorted.len() * 95 / 100]);
    // Without any pause the quietest tenth is singing.
    (noise + 10.0).min(loud - 20.0).clamp(-60.0, -24.0).round()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn levels(parts: &[(usize, f32)]) -> Vec<f32> {
        parts.iter().flat_map(|(n, db)| vec![*db; *n]).collect()
    }

    #[test]
    fn long_pauses_are_found() {
        // A second of noise, singing with a short pause, a long pause with a click, singing.
        let l = levels(&[(100, -62.0), (100, -12.0), (30, -60.0), (100, -10.0), (100, -61.0), (1, -20.0), (100, -60.0), (50, -15.0)]);
        let rule = Rule { threshold: -45.0, pause: 0.6, before: 0.1, after: 0.2 };
        let kept = parts(&l, 5.81, &rule);
        let expected = [(0.9, 3.5), (5.21, 5.81)];
        assert_eq!(kept.len(), 2, "{kept:?}");
        for (a, b) in kept.iter().zip(expected) {
            assert!((a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9, "{kept:?}");
        }
        assert!((-55.0..=-45.0).contains(&suggest(&l)), "{}", suggest(&l));
        assert!(parts(&levels(&[(100, -70.0)]), 1.0, &rule).is_empty());
        // Generous margins that touch make one part.
        assert_eq!(parts(&l, 5.81, &Rule { before: 1.0, after: 1.5, ..rule }), [(0.0, 5.81)]);
    }
}
