//! Velocity unfolding. A Doppler radar only measures speeds up to the Nyquist velocity Vn;
//! anything faster wraps around by 2 Vn. Smooth patches are found first, then each patch
//! is shifted by whole multiples of 2 Vn so that it agrees with its neighbours.

use std::collections::HashMap;

/// m/s, about 200 mph.
const FASTEST: f32 = 90.0;

/// Union-find where each node also stores its fold count relative to its parent.
struct Patches {
    parent: Vec<usize>,
    folds: Vec<i32>,
    size: Vec<u32>,
}

impl Patches {
    fn find(&mut self, x: usize) -> (usize, i32) {
        let p = self.parent[x];
        if p == x {
            return (x, 0);
        }
        let (root, above) = self.find(p);
        self.parent[x] = root;
        self.folds[x] += above;
        (root, self.folds[x])
    }

    /// Join the patches so that root `b` carries `shift` folds relative to root `a`.
    fn join(&mut self, a: usize, b: usize, shift: i32) {
        let (a, b, shift) = if self.size[a] >= self.size[b] { (a, b, shift) } else { (b, a, -shift) };
        self.parent[b] = a;
        self.folds[b] = shift;
        self.size[a] += self.size[b];
    }
}

/// `values` holds `radials` rows of `gates` speeds in azimuth order (NaN = no data).
/// The circle is closed: the last radial neighbours the first.
pub fn unfold_grid(values: &mut [f32], radials: usize, gates: usize, nyquist: f32) {
    if nyquist <= 0.0 || radials == 0 || gates == 0 {
        return;
    }
    let n = radials * gates;
    let mut patches = Patches { parent: (0..n).collect(), folds: vec![0; n], size: vec![1; n] };
    let neighbours = |i: usize| {
        let (r, g) = (i / gates, i % gates);
        let along = (g + 1 < gates).then_some(i + 1);
        let across = Some(((r + 1) % radials) * gates + g);
        [along, across].into_iter().flatten()
    };
    // 1. Neighbours that already agree belong to the same patch.
    for i in 0..n {
        for j in neighbours(i) {
            if (values[i] - values[j]).abs() < nyquist * 0.5 {
                let (a, b) = (patches.find(i).0, patches.find(j).0);
                if a != b {
                    patches.join(a, b, 0);
                }
            }
        }
    }
    // 2. Add up the velocity difference along every boundary between patches.
    let mut borders: HashMap<(usize, usize), (f64, u32)> = HashMap::new();
    for i in 0..n {
        for j in neighbours(i) {
            if values[i].is_nan() || values[j].is_nan() {
                continue;
            }
            let (a, b) = (patches.find(i).0, patches.find(j).0);
            if a != b {
                let (key, difference) = if a < b { ((a, b), values[i] - values[j]) } else { ((b, a), values[j] - values[i]) };
                let border = borders.entry(key).or_default();
                border.0 += difference as f64;
                border.1 += 1;
            }
        }
    }
    // 3. Longest boundaries first, since they are the most trustworthy.
    let mut order: Vec<_> = borders.into_iter().collect();
    order.sort_by_key(|(key, b)| (std::cmp::Reverse(b.1), *key));
    let wrap = 2.0 * nyquist as f64;
    // Big patches are settled among themselves before specks of noise can bridge them.
    let big: Vec<bool> = (0..n).map(|i| patches.parent[i] == i && patches.size[i] >= 20).collect();
    let (first, then): (Vec<_>, Vec<_>) = order.into_iter().partition(|((a, b), _)| big[*a] && big[*b]);
    for ((a, b), (sum, count)) in first.into_iter().chain(then) {
        let ((ra, fa), (rb, fb)) = (patches.find(a), patches.find(b));
        if ra != rb {
            let difference = sum / count as f64 + (fa - fb) as f64 * wrap;
            patches.join(ra, rb, (difference / wrap).round() as i32);
        }
    }
    // 4. Each connected area as a whole should average near zero, as wind all around does.
    let mut totals: HashMap<usize, (f64, u32)> = HashMap::new();
    let mut found = vec![(0usize, 0i32); n];
    for i in 0..n {
        if values[i].is_nan() {
            continue;
        }
        found[i] = patches.find(i);
        let total = totals.entry(found[i].0).or_default();
        total.0 += values[i] as f64 + found[i].1 as f64 * wrap;
        total.1 += 1;
    }
    for i in 0..n {
        if !values[i].is_nan() {
            let (root, folds) = found[i];
            let (sum, count) = totals[&root];
            let back = (sum / count as f64 / wrap).round() as i32;
            let unfolded = values[i] + (folds - back) as f32 * wrap as f32;
            // Faster than this is almost certainly a mistake, so the measured value stays.
            if unfolded.abs() <= FASTEST {
                values[i] = unfolded;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovers_a_folded_wind() {
        let (radials, gates, nyquist) = (360, 40, 25.0f32);
        // A 40 m/s wind that gets stronger with range, seen all round the radar.
        let truth: Vec<f32> = (0..radials * gates)
            .map(|i| (30.0 + (i % gates) as f32 * 0.25) * ((i / gates) as f32).to_radians().cos())
            .collect();
        let mut seen: Vec<f32> =
            truth.iter().map(|v| v - 2.0 * nyquist * (v / (2.0 * nyquist)).round()).collect();
        assert!(seen.iter().zip(&truth).any(|(a, b)| (a - b).abs() > 1.0), "nothing folded");
        unfold_grid(&mut seen, radials, gates, nyquist);
        for (got, want) in seen.iter().zip(&truth) {
            assert!((got - want).abs() < 0.01, "{got} != {want}");
        }
    }
}
