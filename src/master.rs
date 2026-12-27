//! Finishes a mix: brings its balance of low and high notes, its density and
//! its loudness close to those of a finished song.

use crate::engine::{Fx, FxContext};
use crate::fx::{Builtin, Kind, eq_curve};
use crate::loudness::{History, Meter, SILENT};
use crate::spectrum::Fft;
use std::f32::consts::TAU;

/// Middles of the bands that are compared, a third of an octave apart.
const BANDS: usize = 28;
/// Highest peak that is let through, in dB.
pub const CEILING: f32 = -1.0;

fn middle(band: usize) -> f32 {
    31.25 * 2f32.powf(band as f32 / 3.0)
}

/// What a song sounds like as a whole.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Picture {
    /// Level of each band in dB, compared with the middle of the range.
    pub bands: [f32; BANDS],
    pub loudness: f32,
    /// How far the peaks stand out, in dB.
    pub punch: f32,
}

impl Picture {
    /// None if there is nothing to hear.
    pub fn of(l: &[f32], r: &[f32], rate: u32) -> Option<Picture> {
        let loudness = measure(l, r, rate);
        if loudness <= SILENT + 1.0 {
            return None;
        }
        const SIZE: usize = 8192;
        let fft = Fft::new(SIZE);
        let window: Vec<f32> = (0..SIZE).map(|i| 0.5 - 0.5 * (TAU * i as f32 / SIZE as f32).cos()).collect();
        let bin = rate as f32 / SIZE as f32;
        // Some hundred looks tell as much as all of a long song.
        let step = (l.len() / 1500).max(SIZE / 2);
        let mut looks: Vec<[f32; BANDS]> = vec![];
        let mut x = vec![[0f32; 2]; SIZE];
        for from in (0..l.len().saturating_sub(SIZE)).step_by(step) {
            // Both channels fit into one transform: their powers add up.
            for (i, x) in x.iter_mut().enumerate() {
                *x = [l[from + i] * window[i], r[from + i] * window[i]];
            }
            fft.run(&mut x, false);
            looks.push(std::array::from_fn(|b| {
                let edge = |by: f32| middle(b) * 2f32.powf(by / 6.0) / bin;
                let (low, high) = (edge(-1.0), edge(1.0));
                let of = |k: usize| x[k].iter().map(|v| v * v).sum::<f32>() + x[SIZE - k].iter().map(|v| v * v).sum::<f32>();
                // A band may begin and end inside of a bin.
                (low as usize..=(high as usize).min(SIZE / 2 - 1)).map(|k| of(k.max(1)) * ((k as f32 + 1.0).min(high) - (k as f32).max(low)).max(0.0)).sum()
            }));
        }
        // Pauses and quiet beginnings say nothing about the balance.
        let power = |p: &[f32; BANDS]| p.iter().sum::<f32>();
        let most = looks.iter().map(power).fold(0.0, f32::max);
        looks.retain(|p| power(p) > most * 0.003);
        if looks.is_empty() {
            return None;
        }
        let mut bands: [f32; BANDS] = std::array::from_fn(|b| {
            let mean = looks.iter().map(|p| p[b] as f64).sum::<f64>() / looks.len() as f64;
            10.0 * (mean.max(1e-12) as f32).log10()
        });
        let level = level(&bands);
        bands.iter_mut().for_each(|b| *b -= level);
        let peak = l.iter().chain(r).fold(0f32, |m, s| m.max(s.abs()));
        Some(Picture { bands, loudness, punch: 20.0 * peak.max(1e-6).log10() - loudness })
    }

    /// Roughly what finished pop songs have in common.
    pub fn usual() -> Picture {
        const CURVE: [(f32, f32); 10] = [(30.0, -5.0), (50.0, 5.0), (100.0, 5.5), (200.0, 3.0), (400.0, 1.5), (1000.0, 0.0), (2500.0, -2.5), (5000.0, -5.0), (10000.0, -8.5), (16000.0, -14.0)];
        let mut bands = std::array::from_fn(|b| {
            let f = middle(b);
            let i = CURVE.partition_point(|p| p.0 < f).clamp(1, CURVE.len() - 1);
            let ((f0, a), (f1, b)) = (CURVE[i - 1], CURVE[i]);
            a + (b - a) * ((f / f0).ln() / (f1 / f0).ln()).clamp(0.0, 1.0)
        });
        let level = level(&bands);
        bands.iter_mut().for_each(|b| *b -= level);
        Picture { bands, loudness: -14.0, punch: 12.0 }
    }
}

/// Mean between 100 Hz and 8 kHz, where most of a song happens.
fn level(bands: &[f32; BANDS]) -> f32 {
    let of: Vec<f32> = (0..BANDS).filter(|b| (100.0..8000.0).contains(&middle(*b))).map(|b| bands[b]).collect();
    of.iter().sum::<f32>() / of.len() as f32
}

/// Loudness in LUFS.
pub fn measure(l: &[f32], r: &[f32], rate: u32) -> f32 {
    let (mut meter, mut heard) = (Meter::new(rate as f64), History::default());
    for (l, r) in l.iter().zip(r) {
        meter.push([*l, *r]).into_iter().for_each(|p| heard.add(p));
    }
    heard.integrated()
}

/// Settings of the effects that finish a mix.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub eq: Vec<f32>,
    /// Left out if the mix is dense enough.
    pub compressor: Option<Vec<f32>>,
    pub limiter: Vec<f32>,
    pub before: f32,
    pub after: f32,
}

/// Works out how to bring a mix close to `wanted`. `loudness` is the aim in
/// LUFS, `fader` the level in dB that the master is set to behind the effects.
/// None if the mix is silent or `go_on` says no.
pub fn plan(mut l: Vec<f32>, mut r: Vec<f32>, rate: u32, wanted: &Picture, own_song: bool, loudness: f32, fader: f32, go_on: &dyn Fn(f64) -> bool) -> Option<Plan> {
    let now = Picture::of(&l, &r, rate)?;
    // A song picked by the listener is followed further than a rule of thumb.
    let (share, most) = if own_song { (0.8, 7.0) } else { (0.55, 4.0) };
    let mut eq = balance(&now, wanted, share, most, rate as f32);
    if !go_on(0.1) {
        return None;
    }
    run(Kind::Eq, &eq, &mut l, &mut r, rate);
    let peak = |l: &[f32], r: &[f32]| l.iter().chain(r).fold(0f32, |m, s| m.max(s.abs()));
    // A very quiet mix needs more than the limiter can lift.
    let heard = measure(&l, &r, rate);
    let lift = (loudness - fader - heard - 15.0).clamp(0.0, 18.0);
    l.iter_mut().chain(&mut r).for_each(|s| *s *= db(lift));
    let punch = 20.0 * peak(&l, &r).max(1e-6).log10() - heard - lift;
    let compressor = (punch > wanted.punch + 1.5).then(|| {
        // Loud moments, not single peaks, decide where it starts to work.
        let mut tops: Vec<f32> = l.chunks(rate as usize / 20).zip(r.chunks(rate as usize / 20)).map(|(l, r)| peak(l, r)).collect();
        tops.sort_by(f32::total_cmp);
        let loud = 20.0 * tops[(tops.len() - 1) * 9 / 10].max(1e-6).log10();
        vec![(loud - 5.0).clamp(-60.0, 0.0), 1.8, 25.0, 160.0, 10.0, 0.0, 100.0]
    });
    if let Some(c) = &compressor {
        run(Kind::Compressor, c, &mut l, &mut r, rate);
    }
    if !go_on(0.3) {
        return None;
    }
    // The fader comes last, so it must not lift the peaks over the ceiling.
    let ceiling = (CEILING - fader.max(0.0)).clamp(-12.0, 0.0);
    let aim = loudness - fader;
    let mut boost = aim - measure(&l, &r, rate);
    let (mut best, mut after) = (boost, SILENT);
    for round in 0..4 {
        let (mut x, mut y) = (l.clone(), r.clone());
        let low = db(boost.min(0.0));
        x.iter_mut().chain(&mut y).for_each(|s| *s *= low);
        run(Kind::Limiter, &[boost.clamp(0.0, 24.0), ceiling, 120.0], &mut x, &mut y, rate);
        after = measure(&x, &y, rate);
        best = boost;
        if !go_on(0.45 + 0.13 * round as f64) {
            return None;
        }
        if (aim - after).abs() < 0.15 {
            break;
        }
        // Holding down peaks takes away some loudness, which the next round adds.
        boost = (boost + aim - after).clamp(-18.0, 24.0);
    }
    eq[11] = lift + best.min(0.0);
    Some(Plan { eq, compressor, limiter: vec![best.clamp(0.0, 24.0), ceiling, 120.0], before: now.loudness, after: after + fader })
}

fn db(x: f32) -> f32 {
    10f32.powf(x / 20.0)
}

fn run(kind: Kind, values: &[f32], l: &mut [f32], r: &mut [f32], rate: u32) {
    let fx = Builtin::new(kind);
    fx.set(values);
    let ctx = FxContext { playing: true, recording: false, pos: 0, rate: rate as f64, beat: 0.0, bpm: 120.0, beats_per_bar: 4 };
    for (l, r) in l.chunks_mut(512).zip(r.chunks_mut(512)) {
        fx.process(l, r, &ctx);
    }
}

/// Settings of the equalizer that bring one balance closer to another.
fn balance(now: &Picture, wanted: &Picture, share: f32, most: f32, rate: f32) -> Vec<f32> {
    let freqs: Vec<f32> = (0..BANDS).map(middle).collect();
    let raw: Vec<f32> = (0..BANDS).map(|b| (wanted.bands[b] - now.bands[b]) * share).collect();
    // Single notes of a song must not be taken for its sound.
    let aim: Vec<f32> = (0..BANDS).map(|b| {
        let near = &raw[b.saturating_sub(2)..(b + 3).min(BANDS)];
        (near.iter().sum::<f32>() / near.len() as f32).clamp(-most, most)
    }).collect();
    // The ends of the range count less: many songs have nothing there.
    let weight = |b: usize| if (45.0..14000.0).contains(&freqs[b]) { 1.0 } else { 0.25 };
    let miss = |v: &[f32]| -> f32 {
        let shape = eq_curve(v, rate, freqs.iter().copied());
        let bend = v[2].powi(2) + v[4].powi(2) + v[7].powi(2) + v[10].powi(2);
        shape.iter().zip(&aim).enumerate().map(|(b, (a, t))| (a - t).powi(2) * weight(b)).sum::<f32>() + 0.02 * bend
    };
    let mut v = Kind::Eq.defaults();
    (v[1], v[3], v[5], v[6], v[8], v[9]) = (110.0, 350.0, 0.7, 2500.0, 0.7, 8000.0);
    let limits = [(1, 60.0, 250.0), (3, 180.0, 1200.0), (5, 0.4, 1.4), (6, 1200.0, 6000.0), (8, 0.4, 1.4), (9, 5000.0, 12000.0)];
    let mut best = miss(&v);
    let mut size = 1.0f32;
    // Moves one setting after the other, in ever smaller steps.
    while size > 0.03 {
        let before = best;
        for way in [-1.0, 1.0] {
            for i in [2, 4, 7, 10] {
                let old = v[i];
                v[i] = (old + way * 2.0 * size).clamp(-most, most);
                let m = miss(&v);
                if m < best { best = m } else { v[i] = old }
            }
            for (i, low, high) in limits {
                let old = v[i];
                v[i] = (old * 2f32.powf(way * 0.5 * size)).clamp(low, high);
                let m = miss(&v);
                if m < best { best = m } else { v[i] = old }
            }
        }
        if best > before * 0.999 {
            size *= 0.6;
        }
    }
    [2, 4, 7, 10].into_iter().for_each(|i| v[i] = (v[i] * 10.0).round() / 10.0);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Noise with a beat in it, bent by an equalizer.
    fn song(low: f32, high: f32, level: f32) -> [Vec<f32>; 2] {
        let mut seed = 7u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / 8_388_608.0 - 1.0
        };
        let mut slow = [0f32; 2];
        let [mut l, mut r] = [vec![], vec![]];
        for i in 0..48_000 * 12 {
            // Falls towards high notes like music does.
            let beat = 0.15 + (-((i % 24_000) as f32) / 3000.0).exp();
            for (s, out) in slow.iter_mut().zip([&mut l, &mut r]) {
                *s += (noise() - *s) * 0.12;
                out.push((*s + noise() * 0.05) * beat * level);
            }
        }
        let mut v = Kind::Eq.defaults();
        (v[2], v[10]) = (low, high);
        run(Kind::Eq, &v, &mut l, &mut r, 48_000);
        [l, r]
    }

    #[test]
    fn a_mix_comes_close_to_another_song() {
        let [rl, rr] = song(3.0, 3.0, 0.8);
        let reference = Picture::of(&rl, &rr, 48_000).unwrap();
        // Dull, thin and quiet.
        let [l, r] = song(-3.0, -4.0, 0.1);
        let mix = Picture::of(&l, &r, 48_000).unwrap();
        let p = plan(l.clone(), r.clone(), 48_000, &reference, true, -13.0, 0.0, &|_| true).unwrap();
        assert!(p.eq[2] > 1.0 && p.eq[10] > 1.0, "{p:?}");
        assert!((p.after + 13.0).abs() < 0.5 && p.before < -25.0, "{p:?}");

        // The effects do what was promised.
        let (mut l, mut r) = (l, r);
        run(Kind::Eq, &p.eq, &mut l, &mut r, 48_000);
        if let Some(c) = &p.compressor {
            run(Kind::Compressor, c, &mut l, &mut r, 48_000);
        }
        run(Kind::Limiter, &p.limiter, &mut l, &mut r, 48_000);
        let done = Picture::of(&l, &r, 48_000).unwrap();
        assert!((done.loudness - p.after).abs() < 0.1);
        assert!(l.iter().chain(&r).all(|s| s.abs() <= 10f32.powf(CEILING / 20.0) + 1e-3));
        let far = |a: &Picture| (3..25).map(|b| (a.bands[b] - reference.bands[b]).powi(2)).sum::<f32>().sqrt();
        assert!(far(&done) < far(&mix) * 0.45, "{} {}", far(&mix), far(&done));
    }

    #[test]
    fn a_loud_mix_is_turned_down_and_silence_left_alone() {
        let [l, r] = song(0.0, 0.0, 0.8);
        let loud = measure(&l, &r, 48_000);
        let p = plan(l.clone(), r.clone(), 48_000, &Picture::usual(), false, loud - 8.0, 0.0, &|_| true).unwrap();
        assert!(p.eq[11] < -4.0 && p.limiter[0] == 0.0 && (p.after - loud + 8.0).abs() < 0.5, "{loud} {p:?}");
        // A lowered fader is made up for.
        let q = plan(l.clone(), r.clone(), 48_000, &Picture::usual(), false, -16.0, -3.0, &|_| true).unwrap();
        assert!((q.after + 16.0).abs() < 0.5, "{q:?}");
        assert!(plan(vec![0.0; 96_000], vec![0.0; 96_000], 48_000, &Picture::usual(), false, -14.0, 0.0, &|_| true).is_none());
        assert!(plan(l, r, 48_000, &Picture::usual(), false, -14.0, 0.0, &|_| false).is_none());
    }
}
