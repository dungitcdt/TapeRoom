//! Second voices made from a sung one: each note is moved to another step of the key.

use crate::notes::Note;
use crate::stretch::Key;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Part {
    OctaveAbove,
    FifthAbove,
    ThirdAbove,
    ThirdBelow,
    SixthBelow,
    OctaveBelow,
}

/// From the highest to the lowest.
pub const ALL: [Part; 6] = [Part::OctaveAbove, Part::FifthAbove, Part::ThirdAbove, Part::ThirdBelow, Part::SixthBelow, Part::OctaveBelow];

impl Part {
    pub fn name(self) -> &'static str {
        use crate::i18n::tr;
        match self {
            Part::OctaveAbove => tr("Octave above"),
            Part::FifthAbove => tr("Fifth above"),
            Part::ThirdAbove => tr("Third above"),
            Part::ThirdBelow => tr("Third below"),
            Part::SixthBelow => tr("Sixth below"),
            Part::OctaveBelow => tr("Octave below"),
        }
    }

    /// Steps of the scale.
    fn steps(self) -> i32 {
        match self {
            Part::OctaveAbove => 7,
            Part::FifthAbove => 4,
            Part::ThirdAbove => 2,
            Part::ThirdBelow => -2,
            Part::SixthBelow => -5,
            Part::OctaveBelow => -7,
        }
    }

    /// Where this voice sings while the lead sings `pitch`, in semitones.
    fn pitch(self, pitch: f32, key: Key) -> f32 {
        // An octave follows the lead wherever it goes, in the key or not.
        if self.steps().abs() == 7 {
            return pitch + 12.0 * self.steps().signum() as f32;
        }
        let scale: [i32; 7] = if key.minor { [0, 2, 3, 5, 7, 8, 10] } else { [0, 2, 4, 5, 7, 9, 11] };
        let at = |step: i32| (key.note as i32 + 12 * step.div_euclid(7) + scale[step.rem_euclid(7) as usize]) as f32;
        let near = ((pitch - key.note as f32) / 12.0 * 7.0).round() as i32;
        let step = (near - 2..=near + 2).min_by(|a, b| (at(*a) - pitch).abs().total_cmp(&(at(*b) - pitch).abs())).unwrap_or(near);
        at(step + self.steps())
    }

    /// The notes of the lead, moved to where this voice sings. `raised` is by
    /// how much the whole clip is transposed.
    pub fn sing(self, lead: &[Note], raised: f32, key: Key) -> Vec<Note> {
        lead.iter().map(|n| Note { shift: self.pitch(n.pitch() + raised, key) - raised - n.sung, steady: n.steady.max(0.25), ..*n }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voices_stay_in_the_key() {
        let c = Key { note: 0, minor: false };
        // C E G B over C major: thirds are major or minor as the key wants it.
        let up: Vec<f32> = [60.0, 64.0, 67.0, 71.0].map(|p| Part::ThirdAbove.pitch(p, c)).to_vec();
        assert_eq!(up, [64.0, 67.0, 71.0, 74.0]);
        let down: Vec<f32> = [60.0, 64.0, 67.0].map(|p| Part::ThirdBelow.pitch(p, c)).to_vec();
        assert_eq!(down, [57.0, 60.0, 64.0]);
        assert_eq!((Part::FifthAbove.pitch(60.0, c), Part::SixthBelow.pitch(60.0, c)), (67.0, 52.0));
        // A minor and B flat minor, sung a little flat.
        assert_eq!(Part::ThirdAbove.pitch(68.8, Key { note: 9, minor: true }), 72.0);
        assert_eq!(Part::ThirdAbove.pitch(57.7, Key { note: 10, minor: true }), 61.0);
        assert_eq!(Part::OctaveBelow.pitch(61.2, c), 49.2);

        // A clip that is transposed, with a note that was corrected already.
        let n = Note { from: 0.0, to: 1.0, sung: 57.6, shift: 0.4, steady: 0.0 };
        let new = Part::ThirdAbove.sing(&[n], 2.0, c)[0];
        assert!((new.sung + new.shift + 2.0 - 64.0).abs() < 1e-4 && new.sung == n.sung);
    }
}
