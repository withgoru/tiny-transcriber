//! Band-limited interpolation: a windowed sinc low-pass read at any position.

use std::f64::consts::PI;

/// Zero crossings of the sinc on each side.
const ZEROS: f64 = 16.0;
/// Table entries per input sample.
const STEPS: f64 = 256.0;
/// The part of the output's frequency range that is kept.
const PASS: f64 = 0.92;

pub struct Kernel {
    /// The filter from its center to its edge.
    table: Vec<f32>,
    half_width: f64,
}

impl Kernel {
    /// `ratio` is the output rate over the input rate.
    pub fn new(ratio: f64) -> Self {
        // In cycles per input sample.
        let cutoff = 0.5 * ratio.min(1.0) * PASS;
        let half_width = ZEROS / (2.0 * cutoff);
        let table = (0..=(half_width * STEPS).ceil() as usize + 1)
            .map(|i| {
                let x = i as f64 / STEPS;
                if x >= half_width {
                    return 0.0;
                }
                let t = 2.0 * PI * cutoff * x;
                let sinc = if x == 0.0 { 1.0 } else { t.sin() / t };
                let window = 0.5 + 0.5 * (PI * x / half_width).cos();
                (sinc * window) as f32
            })
            .collect();
        Self { table, half_width }
    }

    pub fn half_width(&self) -> f64 {
        self.half_width
    }

    /// The signal at `position`, taking it to be silent outside `input`.
    pub fn sample(&self, input: &[f32], position: f64) -> f32 {
        let first = (position - self.half_width).ceil() as isize;
        let last = (position + self.half_width).floor() as isize;
        let (mut sum, mut weights) = (0.0, 0.0);
        for i in first..=last {
            let at = (position - i as f64).abs() * STEPS;
            let index = at as usize;
            let (near, far) = (self.table[index], self.table[index + 1]);
            let weight = near + (far - near) * (at - index as f64) as f32;
            weights += weight;
            if let Some(&value) = usize::try_from(i).ok().and_then(|i| input.get(i)) {
                sum += value * weight;
            }
        }
        sum / weights
    }
}
