//! A box of the atmosphere resampled from all tilts, and a small ray marcher to draw it.
//! Nothing below the lowest beam is filled in: the radar did not see it.

use crate::floor::FLOOR;
use crate::geo;
use crate::radar::{self, Kind, Storm, Volume};
use nexrad_model::data::MomentValue;

pub const N: usize = 128;
pub const NZ: usize = 48;
/// Height of the box above the radar (km).
pub const TOP_KM: f64 = 18.0;

#[derive(Clone, Copy, PartialEq)]
pub struct Orbit {
    /// Degrees clockwise: 0 looks north.
    pub yaw: f64,
    /// Degrees above the ground; negative looks up from underneath.
    pub pitch: f64,
    /// Zoom: 1 fits the box.
    pub zoom: f64,
    /// Standing on the ground outside the storm and looking at it, instead of orbiting.
    /// Then `pitch` is how far the view tilts up (0 to 45 degrees).
    pub eye: bool,
}

/// Where rays start and which way they go, for either camera.
#[derive(Clone, Copy)]
struct Cam {
    eye: bool,
    right: V,
    up: V,
    forward: V,
    /// Orbit: km per pixel. Eye: pixels per unit of view-plane distance (focal length).
    scale: f64,
    /// Orbit: the centre of the image plane. Eye: the eye position.
    origin: V,
}

impl Cam {
    /// Ray through a pixel offset from the image centre (x right, y up).
    fn ray(&self, x: f64, y: f64) -> (V, V) {
        if !self.eye {
            let o = std::array::from_fn(|a| self.origin[a] + (x * self.right[a] + y * self.up[a]) * self.scale);
            return (o, self.forward);
        }
        let d: V = std::array::from_fn(|a| self.forward[a] + (x * self.right[a] + y * self.up[a]) / self.scale);
        let len = dot(d, d).sqrt();
        (self.origin, d.map(|v| v / len))
    }

    /// Pixels from the image centre for a point in drawn space; far away if behind the eye.
    fn project(&self, q: V) -> (f32, f32) {
        let d: V = std::array::from_fn(|a| q[a] - self.origin[a]);
        if !self.eye {
            return ((dot(d, self.right) / self.scale) as f32, (-dot(d, self.up) / self.scale) as f32);
        }
        let depth = dot(d, self.forward);
        if depth < 0.05 {
            return (1e5, 1e5);
        }
        ((dot(d, self.right) / depth * self.scale) as f32, (-dot(d, self.up) / depth * self.scale) as f32)
    }
}

/// The side of the box being cut away to see inside.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Side {
    South,
    North,
    West,
    East,
    Top,
}

impl Side {
    pub const ALL: [Side; 5] = [Side::South, Side::North, Side::West, Side::East, Side::Top];

    /// (axis, whether it is the low end of that axis).
    fn face(self) -> (usize, bool) {
        match self {
            Side::South => (1, true),
            Side::North => (1, false),
            Side::West => (0, true),
            Side::East => (0, false),
            Side::Top => (2, false),
        }
    }

    /// Camera (yaw, pitch) that looks straight at the cut face.
    pub fn view(self) -> (f64, f64) {
        match self {
            Side::South => (0.0, 12.0),
            Side::North => (180.0, 12.0),
            Side::West => (90.0, 12.0),
            Side::East => (270.0, 12.0),
            Side::Top => (0.0, 75.0),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Style {
    /// Coloured see-through cloud of radar values.
    Classic,
    /// Nested glassy shells, one for each of three strengths.
    Surfaces,
    /// Grey storm cloud, white where echoes are weak and dark where they are strong.
    Cloud,
}

/// The three shells: dBZ above the "hide weaker than" setting, colour and opacity.
const SHELLS: [(f32, [u8; 3], f64); 3] = [(0.0, [84, 140, 14], 0.16), (13.0, [196, 92, 10], 0.24), (24.0, [205, 36, 150], 0.38)];

/// How to draw the volume.
#[derive(Clone, Copy, PartialEq)]
pub struct Look {
    pub style: Style,
    /// Weaker values are hidden (dBZ, or m/s of wind either way).
    pub threshold: f32,
    pub side: Side,
    /// Fraction of the box cut away from that side.
    pub cut: f64,
    /// Opaque surfaces instead of a see-through cloud.
    pub solid: bool,
    pub smooth: bool,
}

/// Neighbouring values further apart than this are a fold or a hard edge, not a ramp.
fn max_jump(kind: Kind) -> f32 {
    match kind {
        Kind::Velocity | Kind::StormRelative => 30.0,
        _ => f32::INFINITY,
    }
}

/// Gaps become zero, then two passes of a 1-2-1 average along each axis.
fn soften(cells: &[f32]) -> Vec<f32> {
    let mut soft: Vec<f32> = cells.iter().map(|v| if v.is_nan() { 0.0 } else { v.abs() }).collect();
    for _ in 0..2 {
        for (stride, length) in [(1, N), (N, N), (N * N, NZ)] {
            let before = soft.clone();
            for (n, v) in soft.iter_mut().enumerate() {
                let at = n / stride % length;
                let low = if at > 0 { before[n - stride] } else { before[n] };
                let high = if at + 1 < length { before[n + stride] } else { before[n] };
                *v = (low + 2.0 * before[n] + high) / 4.0;
            }
        }
    }
    soft
}

/// The strongest value in each column, repeated at every height so it can be blended.
fn towers(soft: &[f32]) -> Vec<f32> {
    let mut highest: Vec<f32> = (0..N * N).map(|c| (0..NZ).map(|k| soft[k * N * N + c]).fold(0.0, f32::max)).collect();
    // A strong core also shades the cloud around it, so spread the values a few km.
    for _ in 0..3 {
        let before = highest.clone();
        for (n, v) in highest.iter_mut().enumerate() {
            let (i, j) = (n % N, n / N);
            for d in [1usize, 2, 4] {
                let around = [(i.saturating_sub(d), j), ((i + d).min(N - 1), j), (i, j.saturating_sub(d)), (i, (j + d).min(N - 1))];
                for (x, y) in around {
                    *v = v.max(before[y * N + x] - 1.5);
                }
            }
        }
    }
    highest.iter().copied().cycle().take(soft.len()).collect()
}

/// How much sunlight reaches each cell, walking from the cell towards the sun.
fn shadows(grid: &Grid) -> Vec<f32> {
    let across = grid.half_km * 2.0 / N as f64;
    let high = grid.top() / NZ as f64;
    let mut out = vec![1.0f32; N * N * NZ];
    for (n, sun) in out.iter_mut().enumerate() {
        if grid.soft[n] < 4.0 {
            continue;
        }
        let at = [n % N, n / N % N, n / (N * N)];
        let start: V = std::array::from_fn(|a| {
            let centre = at[a] as f64 + 0.5;
            if a == 2 { centre * high } else { centre * across - grid.half_km }
        });
        let mut thickness = 0.0;
        for step in 1..=14 {
            let p: V = std::array::from_fn(|a| start[a] + SUN[a] * across * 1.4 * step as f64);
            if p[0].abs() > grid.half_km || p[1].abs() > grid.half_km || p[2] > grid.top() {
                break;
            }
            thickness += ((grid.blend(&grid.soft, p) - 12.0) / 30.0).clamp(0.0, 1.0);
        }
        *sun = (-thickness * 0.3).exp() as f32;
    }
    out
}

/// A repeatable random number 0..1 for a lattice point.
fn hash(x: i64, y: i64, z: i64) -> f64 {
    let n = (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263) ^ z.wrapping_mul(1_274_126_177)) as u64;
    let n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0xffff) as f64 / 65535.0
}

/// Side of the repeating block of cloud texture, in samples.
const TEX: usize = 64;

/// Puffy "billow" texture: near 1 in the middle of each round lump, lower between lumps.
/// Made from distances to random points (Worley noise) and it repeats without seams.
static BILLOW: std::sync::LazyLock<Vec<f32>> = std::sync::LazyLock::new(|| {
    let lumps = |p: V, cells: i64| {
        let q: V = std::array::from_fn(|a| p[a] * cells as f64);
        let base: [i64; 3] = std::array::from_fn(|a| q[a].floor() as i64);
        let mut nearest = f64::MAX;
        for n in 0..27 {
            let c: [i64; 3] = [base[0] + n % 3 - 1, base[1] + n / 3 % 3 - 1, base[2] + n / 9 - 1];
            let w = c.map(|v| v.rem_euclid(cells));
            let d: V = std::array::from_fn(|a| c[a] as f64 + hash(w[0], w[1], w[2] + 101 * a as i64 + cells * 977) - q[a]);
            nearest = nearest.min(dot(d, d));
        }
        1.0 - nearest.sqrt().min(1.0)
    };
    (0..TEX * TEX * TEX)
        .map(|n| {
            let p = [n % TEX, n / TEX % TEX, n / (TEX * TEX)].map(|v| v as f64 / TEX as f64);
            (0.76 * lumps(p, 4) + 0.24 * lumps(p, 9)) as f32
        })
        .collect()
});

/// Trilinear lookup in the repeating texture; `p` is in whole blocks.
fn billow(p: V) -> f64 {
    let at: V = std::array::from_fn(|a| (p[a] - p[a].floor()) * TEX as f64);
    let i: [usize; 3] = std::array::from_fn(|a| at[a] as usize % TEX);
    let t: V = std::array::from_fn(|a| at[a] - at[a].floor());
    let j = i.map(|v| (v + 1) % TEX);
    let get = |x: usize, y: usize, z: usize| BILLOW[(z * TEX + y) * TEX + x] as f64;
    let line = |y: usize, z: usize| get(i[0], y, z) + t[0] * (get(j[0], y, z) - get(i[0], y, z));
    let plane = |z: usize| line(i[1], z) + t[1] * (line(j[1], z) - line(i[1], z));
    plane(i[2]) + t[2] * (plane(j[2]) - plane(i[2]))
}

/// Height of the flat cloud base above the radar, km. Below it the echo is falling rain.
/// Radar does not measure this; it is a typical value used to make the picture readable.
const BASE_KM: f64 = 1.1;

const SUN: V = [-0.41, -0.51, 0.76];

/// Brightness of each cell, lit from above the south-west, using the slope of the field
/// as the surface direction. `size` is the cell size (east, north, up) in drawn km.
fn lighting(cells: &[f32], size: V) -> Vec<f32> {
    let strength = |i: usize, j: usize, k: usize| {
        let v = cells[(k * N + j) * N + i];
        if v.is_nan() { 0.0 } else { v.abs() as f64 }
    };
    let mut out = vec![1.0f32; cells.len()];
    for k in 0..NZ {
        for j in 0..N {
            for i in 0..N {
                if cells[(k * N + j) * N + i].is_nan() {
                    continue;
                }
                let dx = (strength((i + 1).min(N - 1), j, k) - strength(i.saturating_sub(1), j, k)) / (2.0 * size[0]);
                let dy = (strength(i, (j + 1).min(N - 1), k) - strength(i, j.saturating_sub(1), k)) / (2.0 * size[1]);
                let dz = (strength(i, j, (k + 1).min(NZ - 1)) - strength(i, j, k.saturating_sub(1))) / (2.0 * size[2]);
                let length = (dx * dx + dy * dy + dz * dz).sqrt();
                // The outward direction is downhill.
                let facing = if length > 1e-6 { -dot([dx, dy, dz], SUN) / length } else { 0.5 };
                out[(k * N + j) * N + i] = (0.6 + 0.45 * facing.max(0.0)) as f32;
            }
        }
    }
    out
}

pub struct Grid {
    pub half_km: f64,
    kind: Kind,
    light: Vec<f32>,
    /// The values with gaps as zero, blurred, so shells are rounded and not blocky.
    soft: Vec<f32>,
    /// How much sun reaches each cell through the echo above it, 0..1.
    sunlit: Vec<f32>,
    /// Strongest value anywhere above each ground cell: how severe that part of the storm is.
    tower: Vec<f32>,
    /// NaN where there is no echo or no beam.
    cells: Vec<f32>,
}

pub fn build(vol: &Volume, kind: Kind, storm: Storm, smooth: bool, centre: (f64, f64), half_km: f64) -> Grid {
    let mut tilts = crate::clean::apply(&vol.scan, radar::sweeps(&vol.scan, kind), kind);
    if matches!(kind, Kind::Velocity | Kind::StormRelative) {
        tilts = tilts.iter().map(|s| s.unfolded()).collect();
    }
    let mut cells = vec![f32::NAN; N * N * NZ];
    let half_beam = 0.475f64.to_radians().tan();
    for j in 0..N {
        for i in 0..N {
            let east = ((i as f64 + 0.5) / N as f64 * 2.0 - 1.0) * half_km;
            let north = ((j as f64 + 0.5) / N as f64 * 2.0 - 1.0) * half_km;
            let point = geo::destination(centre, east.atan2(north).to_degrees(), east.hypot(north));
            let (ground, azimuth) = geo::distance_bearing(vol.position, point);
            // (height above the radar, beam half-width, value) for every tilt.
            let column: Vec<(f64, f64, f32)> = tilts
                .iter()
                .map(|s| {
                    let slant = s.slant(ground, vol.altitude_km);
                    let height = geo::beam_height(slant, s.elevation as f64, vol.altitude_km) - vol.altitude_km;
                    let v = match s.at(kind, storm, smooth, azimuth, ground, vol.altitude_km) {
                        Some(MomentValue::Value(v)) => v,
                        _ => f32::NAN,
                    };
                    (height, slant * half_beam, v)
                })
                .collect();
            for k in 0..NZ {
                let z = (k as f64 + 0.5) / NZ as f64 * TOP_KM;
                cells[(k * N + j) * N + i] = between(&column, z, max_jump(kind));
            }
        }
    }
    let mut grid = Grid { half_km, kind, light: Vec::new(), soft: soften(&cells), sunlit: Vec::new(), tower: Vec::new(), cells };
    grid.tower = towers(&grid.soft);
    grid.sunlit = shadows(&grid);
    let across = 2.0 * half_km / N as f64;
    grid.light = lighting(&grid.cells, [across, across, TOP_KM / NZ as f64 * grid.stretch()]);
    grid
}

/// Linear interpolation in height between the beams above and below.
/// (mathsisfun.com/algebra/line-equation-2points.html)
fn between(column: &[(f64, f64, f32)], z: f64, max_jump: f32) -> f32 {
    let above = column.iter().position(|c| c.0 >= z);
    match above {
        Some(0) => if column[0].0 - z <= column[0].1 { column[0].2 } else { f32::NAN },
        Some(i) => {
            let (lo, hi) = (column[i - 1], column[i]);
            let t = ((z - lo.0) / (hi.0 - lo.0)) as f32;
            match (lo.2.is_nan(), hi.2.is_nan()) {
                (false, false) if (hi.2 - lo.2).abs() <= max_jump => lo.2 + t * (hi.2 - lo.2),
                // Averaging across a fold would invent calm air. Take the nearer beam.
                (false, false) => if t < 0.5 { lo.2 } else { hi.2 },
                (false, true) if t < 0.5 => lo.2,
                (true, false) if t >= 0.5 => hi.2,
                _ => f32::NAN,
            }
        }
        None => match column.last() {
            Some(top) if z - top.0 <= top.1 => top.2,
            _ => f32::NAN,
        },
    }
}

type V = [f64; 3];
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Orthographic camera: right, up and forward unit vectors.
fn axes(o: Orbit) -> (V, V, V) {
    let (sy, cy) = o.yaw.to_radians().sin_cos();
    let (sp, cp) = o.pitch.to_radians().sin_cos();
    let forward = [sy * cp, cy * cp, -sp];
    let right = [cy, -sy, 0.0];
    let up = [sy * sp, cy * sp, cp];
    (right, up, forward)
}

impl Grid {
    /// Heights are drawn this many times taller so storms are easier to read:
    /// true shape for a small box, more for a wide one.
    pub fn stretch(&self) -> f64 {
        (self.half_km / 16.0).clamp(1.0, 2.5)
    }

    fn top(&self) -> f64 {
        TOP_KM * self.stretch()
    }

    /// Kilometres per pixel for an image of this size.
    fn scale(&self, o: Orbit, w: f64, h: f64) -> f64 {
        (self.half_km * 3.4 / w.min(h * 1.2)).max((self.top() + self.half_km * 1.6) / h) / o.zoom
    }

    fn camera(&self, o: Orbit, w: f64, h: f64) -> Cam {
        if !o.eye {
            let (right, up, forward) = axes(o);
            return Cam { eye: false, right, up, forward, scale: self.scale(o, w, h), origin: [0.0, 0.0, self.top() / 2.0] };
        }
        let (sy, cy) = o.yaw.to_radians().sin_cos();
        let (sl, cl) = o.pitch.clamp(0.0, 45.0).to_radians().sin_cos();
        // Just inside the edge of the box, raised a little so the map shows in front.
        let back = self.half_km * 0.92 / o.zoom.max(1.0);
        let origin = [-sy * back, -cy * back, 0.5 * self.stretch()];
        let forward = [sy * cl, cy * cl, sl];
        let right = [cy, -sy, 0.0];
        let up = [-sy * sl, -cy * sl, cl];
        // 70 degrees from top to bottom of the picture.
        let focal = h / 2.0 / 35f64.to_radians().tan();
        Cam { eye: true, right, up, forward, scale: focal, origin }
    }

    /// Where a point (east, north, height km) lands, as pixels from the image centre.
    pub fn project(&self, o: Orbit, w: f64, h: f64, p: V) -> (f32, f32) {
        self.camera(o, w, h).project([p[0], p[1], p[2] * self.stretch()])
    }

    /// (value, brightness) at a point in drawn space. The nearest cell decides whether
    /// there is anything here; smoothing then blends the 8 surrounding cells.
    fn sample(&self, p: V, smooth: bool) -> Option<(f32, f32)> {
        let size = [N, N, NZ];
        let at = [
            (p[0] / self.half_km + 1.0) / 2.0 * N as f64,
            (p[1] / self.half_km + 1.0) / 2.0 * N as f64,
            p[2] / self.top() * NZ as f64,
        ];
        if (0..3).any(|a| at[a] < 0.0 || at[a] >= size[a] as f64) {
            return None;
        }
        let index = |i: usize, j: usize, k: usize| (k * N + j) * N + i;
        let here = index(at[0] as usize, at[1] as usize, at[2] as usize);
        let nearest = self.cells[here];
        if nearest.is_nan() {
            return None;
        }
        if !smooth {
            return Some((nearest, self.light[here]));
        }
        let base: [f64; 3] = std::array::from_fn(|a| (at[a] - 0.5).floor());
        let part: [f64; 3] = std::array::from_fn(|a| at[a] - 0.5 - base[a]);
        let (mut value, mut light, mut weight) = (0.0, 0.0, 0.0);
        for corner in 0..8 {
            let mut w = 1.0;
            let cell: [usize; 3] = std::array::from_fn(|a| {
                let up = corner >> a & 1;
                w *= if up == 1 { part[a] } else { 1.0 - part[a] };
                (base[a] as isize + up as isize).clamp(0, size[a] as isize - 1) as usize
            });
            let n = index(cell[0], cell[1], cell[2]);
            let v = self.cells[n];
            if !v.is_nan() && (v - nearest).abs() <= max_jump(self.kind) {
                value += w * v as f64;
                light += w * self.light[n] as f64;
                weight += w;
            }
        }
        if weight > 0.0 { Some(((value / weight) as f32, (light / weight) as f32)) } else { Some((nearest, self.light[here])) }
    }

    /// How opaque a value is, per km of ray.
    fn density(&self, v: f32, look: Look) -> f64 {
        let (strength, gain) = match self.kind {
            Kind::Velocity | Kind::StormRelative => (v.abs(), 1.6),
            _ => (v, 1.0),
        };
        if strength < look.threshold {
            0.0
        } else if look.solid {
            1000.0
        } else {
            0.04 + ((strength - look.threshold) as f64 * gain / 20.0).powi(2) * 0.25
        }
    }

    /// The part of the box that is left after cutting, as (low corner, high corner).
    pub fn bounds(&self, side: Side, cut: f64) -> (V, V) {
        let h = self.half_km;
        let (mut low, mut high) = ([-h, -h, 0.0], [h, h, self.top()]);
        let (axis, is_low) = side.face();
        let size = high[axis] - low[axis];
        if is_low {
            low[axis] += size * cut;
        } else {
            high[axis] -= size * cut;
        }
        (low, high)
    }

    /// Highest real height (km above the radar) with echo over a spot, if any.
    pub fn echo_top(&self, east: f64, north: f64) -> Option<f64> {
        let index = |v: f64| (((v / self.half_km + 1.0) / 2.0 * N as f64) as usize).min(N - 1);
        let (i, j) = (index(east), index(north));
        let k = (0..NZ).rev().find(|k| self.cells[(k * N + j) * N + i] >= 18.0)?;
        Some((k as f64 + 0.5) / NZ as f64 * TOP_KM)
    }

    /// Trilinear blend of any per-cell field, clamped at the edges.
    fn blend(&self, field: &[f32], p: V) -> f64 {
        let size = [N, N, NZ];
        let at = [
            (p[0] / self.half_km + 1.0) / 2.0 * N as f64 - 0.5,
            (p[1] / self.half_km + 1.0) / 2.0 * N as f64 - 0.5,
            p[2] / self.top() * NZ as f64 - 0.5,
        ];
        let (mut i, mut t) = ([0usize; 3], [0.0f64; 3]);
        for a in 0..3 {
            let clamped = at[a].clamp(0.0, (size[a] - 1) as f64);
            i[a] = (clamped as usize).min(size[a] - 2);
            t[a] = clamped - i[a] as f64;
        }
        let n = (i[2] * N + i[1]) * N + i[0];
        let line = |n: usize| field[n] as f64 + t[0] * (field[n + 1] - field[n]) as f64;
        let plane = |n: usize| line(n) + t[1] * (line(n + N) - line(n));
        plane(n) + t[2] * (plane(n + N * N) - plane(n))
    }

    /// Unit vector pointing out of the echo (towards weaker values).
    fn outward(&self, p: V) -> V {
        let d = self.half_km * 2.0 / N as f64;
        let slope: V = std::array::from_fn(|a| {
            let (mut low, mut high) = (p, p);
            low[a] -= d;
            high[a] += d;
            self.blend(&self.soft, low) - self.blend(&self.soft, high)
        });
        let length = dot(slope, slope).sqrt().max(1e-9);
        std::array::from_fn(|a| slope[a] / length)
    }

    /// Echo -> how thick the cloud is at a point (0..1), with lumpy edges and a flat base.
    fn puff(&self, p: V) -> f64 {
        let v = self.blend(&self.soft, p);
        if v < 10.0 {
            return 0.0;
        }
        // Lumps a few km across, like the cauliflower tops of real storms.
        let size = (self.half_km * 2.0 / N as f64 * 22.0).max(4.0);
        let lumps = 0.82 * billow(p.map(|c| c / size)) + 0.18 * billow(std::array::from_fn(|a| p[a] * 2.3 / size + 0.37 * a as f64));
        let cover = ((v - 12.0) / 24.0).clamp(0.0, 1.0);
        // Where the echo is weak only the tops of the lumps remain; the edge is soft, so
        // there are no loose little bubbles around the cloud.
        let cloud = ((cover - (0.70 - lumps) * 0.9) * 1.7).clamp(0.0, 1.0);
        let above = ((p[2] / self.stretch() - BASE_KM) / 0.35 + 0.5).clamp(0.0, 1.0);
        if above >= 1.0 {
            return cloud;
        }
        // Rain shafts: thin, streaked, and easy to see under.
        let streak = billow([p[0] * 5.0 / size, p[1] * 5.0 / size, p[2] * 0.4 / size]);
        let rain = cover * (0.12 + (streak - 0.3).max(0.0)) * 0.34;
        rain + (cloud - rain) * above
    }

    pub fn render(&self, floor: &[[u8; 3]], o: Orbit, w: usize, h: usize, look: Look) -> Vec<u8> {
        // Transparent where there is nothing, so lines behind the storm show through.
        let mut rgba = vec![0u8; w * h * 4];
        let cam = self.camera(o, w as f64, h as f64);
        let top = self.top();
        let (low, high) = self.bounds(look.side, look.cut);
        let (cut_axis, cut_low) = look.side.face();
        let cell = self.half_km * 2.0 / N as f64;
        let velocity = matches!(self.kind, Kind::Velocity | Kind::StormRelative);
        // Velocity shells sit 20 mph apart; reflectivity shells use the table above.
        let level = |n: usize| look.threshold + if velocity { n as f32 * 9.0 } else { SHELLS[n].0 };
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let rows = h.div_ceil(threads).max(1);
        std::thread::scope(|scope| {
            for (band, chunk) in rgba.chunks_mut(rows * w * 4).enumerate() {
                scope.spawn(move || {
                    for (n, px) in chunk.chunks_exact_mut(4).enumerate() {
                        let x = (n % w) as f64 + 0.5 - w as f64 / 2.0;
                        let y = h as f64 / 2.0 - (band * rows + n / w) as f64 - 0.5;
                        let (origin, forward) = cam.ray(x, y);
                        // Slab test: where the ray is inside what is left of the box,
                        // and whether it gets in through the cut face.
                        let (mut enter, mut leave, mut through_cut) = (f64::MIN, f64::MAX, false);
                        for a in 0..3 {
                            let d = if forward[a].abs() < 1e-9 { 1e-9 } else { forward[a] };
                            let (t0, t1) = ((low[a] - origin[a]) / d, (high[a] - origin[a]) / d);
                            if t0.min(t1) > enter {
                                enter = t0.min(t1);
                                through_cut = a == cut_axis && (d > 0.0) == cut_low;
                            }
                            leave = leave.min(t0.max(t1));
                        }
                        // From the ground, nothing behind the eye or below the ground counts.
                        let ground_t = (forward[2] < -1e-6).then(|| -origin[2] / forward[2]);
                        if cam.eye {
                            enter = enter.max(0.0);
                            if let Some(g) = ground_t {
                                leave = leave.min(g);
                            }
                        }
                        // The floor is the plane z = 0, over the whole box footprint.
                        let floor_at = (forward[2].abs() > 1e-6 && floor.len() == FLOOR * FLOOR).then(|| -origin[2] / forward[2]).and_then(|t| {
                            let p: V = std::array::from_fn(|a| origin[a] + t * forward[a]);
                            (p[0].abs() < self.half_km && p[1].abs() < self.half_km).then(|| {
                                let i = ((p[0] / self.half_km + 1.0) / 2.0 * FLOOR as f64) as usize;
                                let j = ((p[1] / self.half_km + 1.0) / 2.0 * FLOOR as f64) as usize;
                                floor[j.min(FLOOR - 1) * FLOOR + i.min(FLOOR - 1)]
                            })
                        });
                        let mut colour = [0.0f64; 3];
                        let mut clear = 1.0f64;
                        let mut add = |c: [f64; 3], alpha: f64, clear: &mut f64| {
                            for a in 0..3 {
                                colour[a] += *clear * alpha * c[a].clamp(0.0, 255.0);
                            }
                            *clear *= 1.0 - alpha;
                        };
                        let lit = |c: [u8; 3], light: f64| c.map(|v| v as f64 * light);
                        // Seen from above the floor is behind the storm; from below, in front.
                        let from_below = o.pitch < 0.0 && !cam.eye;
                        if let (true, Some(c)) = (from_below, floor_at) {
                            add(lit(c, 1.0), 0.45, &mut clear);
                        }
                        let point = |t: f64| -> V { std::array::from_fn(|a| origin[a] + t * forward[a]) };
                        // The cut face is a true slice: every echo, in its legend colour.
                        if through_cut && look.cut > 0.0 && enter < leave {
                            let slice = self.sample(point(enter + 1e-6), look.smooth);
                            if let Some(c) = slice.and_then(|(v, _)| self.kind.color(MomentValue::Value(v))) {
                                add(lit(c, 1.0), 1.0, &mut clear);
                            }
                        }
                        match look.style {
                            Style::Classic => {
                                // Solid surfaces need finer steps than a soft cloud to look smooth.
                                let step = if look.solid { cell / 4.0 } else { cell };
                                let mut t = enter + step / 2.0;
                                while t < leave && clear > 0.03 {
                                    if let Some((v, light)) = self.sample(point(t), look.smooth) {
                                        let density = self.density(v, look);
                                        if density > 0.0 {
                                            // A solid surface is one colour; lighting shows its shape.
                                            let (shown, light) = if look.solid {
                                                let edge = if velocity { look.threshold.max(1.0).copysign(v) } else { look.threshold };
                                                (edge, light as f64 * 1.9 - 0.8)
                                            } else {
                                                (v, light as f64)
                                            };
                                            if let Some(c) = self.kind.color(MomentValue::Value(shown)) {
                                                add(lit(c, light), 1.0 - (-density * step).exp(), &mut clear);
                                            }
                                        }
                                    }
                                    t += step;
                                }
                            }
                            Style::Surfaces => {
                                let step = cell * 0.6;
                                let mut t = enter;
                                let mut before = 0.0;
                                while t < leave && clear > 0.02 {
                                    let here = self.blend(&self.soft, point(t)) as f32;
                                    // Going in meets the outer shell first; going out, the inner one.
                                    let order: [usize; 3] = if here >= before { [0, 1, 2] } else { [2, 1, 0] };
                                    for n in order {
                                        let edge = level(n);
                                        if (before < edge) == (here < edge) {
                                            continue;
                                        }
                                        let part = ((edge - before) / (here - before)) as f64;
                                        let p = point(t - step * (1.0 - part.clamp(0.0, 1.0)));
                                        let normal = self.outward(p);
                                        // Glass looks more solid where it is seen edge on.
                                        let facing = dot(normal, forward).abs();
                                        let alpha = (SHELLS[n].2 / facing.max(0.22)).min(0.92);
                                        let diffuse = 0.55 + 0.5 * dot(normal, SUN).max(0.0);
                                        let shine = dot(normal, SUN).max(0.0).powi(14) * 70.0;
                                        add(SHELLS[n].1.map(|v| v as f64 * diffuse + shine), alpha, &mut clear);
                                    }
                                    before = here;
                                    t += step;
                                }
                            }
                            Style::Cloud => {
                                let step = cell * 0.5;
                                let mut t = enter + step * 0.5;
                                while t < leave && clear > 0.03 {
                                    let p = point(t);
                                    let d = self.puff(p);
                                    if d > 0.004 {
                                        let height = (p[2] / top).clamp(0.0, 1.0);
                                        // Lumps facing the sun are bright, their far sides shaded.
                                        let toward: V = std::array::from_fn(|a| p[a] + SUN[a] * cell * 1.5);
                                        let face = (0.5 + (d - self.puff(toward)) * 1.25).clamp(0.0, 1.0);
                                        let sun = self.blend(&self.sunlit, p);
                                        let core = ((self.blend(&self.tower, p) - 32.0) / 24.0).clamp(0.0, 1.0);
                                        let low = 1.0 - (height / 0.75).min(1.0);
                                        // A tall strong core darkens its column, most of all at the base.
                                        let gloom = core * (0.12 + 0.86 * low);
                                        // Low cloud is in the shade of the storm above it: grey, darkest at the base.
                                        let above_base = ((p[2] / self.stretch() - BASE_KM) / 6.0).clamp(0.0, 1.0);
                                        let shade = 0.42 + 0.58 * above_base.sqrt();
                                        let lit = sun * (0.12 + 0.88 * face) * shade;
                                        let c: V = std::array::from_fn(|a| {
                                            let sky = ([98.0, 114.0, 150.0][a] + [74.0, 72.0, 62.0][a] * height) * (0.55 + 0.45 * shade);
                                            let sunlight = [168.0, 152.0, 126.0][a];
                                            let colour = sky + sunlight * lit;
                                            colour + ([34.0, 38.0, 52.0][a] - colour) * gloom
                                        });
                                        add(c, 1.0 - (-d * step * 2.6).exp(), &mut clear);
                                    }
                                    t += step;
                                }
                            }
                        }
                        if cam.eye && clear > 0.0 {
                            // Haze: far things fade toward the colour of the horizon.
                            let haze = [128.0, 134.0, 146.0];
                            let fog = |c: V, km: f64| -> V {
                                let f = 1.0 - (-km / (self.half_km * 4.0)).exp();
                                std::array::from_fn(|a| c[a] + (haze[a] - c[a]) * f)
                            };
                            let c = match ground_t {
                                Some(g) => {
                                    let p = point(g);
                                    // The storm overhead puts the ground in its shadow.
                                    let inside = p[0].abs() < self.half_km && p[1].abs() < self.half_km;
                                    let dark = if inside { ((self.blend(&self.tower, [p[0], p[1], 0.0]) - 15.0) / 35.0).clamp(0.0, 1.0) } else { 0.0 };
                                    let grass = [70.0, 92.0, 60.0];
                                    // Blank ground (no map tiles yet) is grass, not black.
                                    let base: V = match floor_at {
                                        Some(f) if f != crate::floor::DARK && f != [34, 44, 40] => f.map(|v| v as f64),
                                        _ => grass,
                                    };
                                    fog(base.map(|v| v * (1.0 - 0.55 * dark)), g)
                                }
                                None => {
                                    let up = forward[2].clamp(0.0, 1.0);
                                    std::array::from_fn(|a| haze[a] + ([58.0, 70.0, 98.0][a] - haze[a]) * up.powf(0.6))
                                }
                            };
                            add(c, 1.0, &mut clear);
                        } else if let (false, Some(c)) = (from_below, floor_at) {
                            add(lit(c, 1.0), 1.0, &mut clear);
                        }
                        // Premultiplied alpha.
                        for a in 0..3 {
                            px[a] = colour[a].min(255.0) as u8;
                        }
                        px[3] = ((1.0 - clear) * 255.0).round() as u8;
                    }
                });
            }
        });
        rgba
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn height_interpolation_and_projection() {
        let column = [(1.0, 0.2, 20.0), (3.0, 0.4, 40.0)];
        assert!((between(&column, 2.0, f32::INFINITY) - 30.0).abs() < 1e-4);
        assert!(between(&column, 0.5, f32::INFINITY).is_nan(), "below the lowest beam is unknown");
        let grid = Grid { half_km: 40.0, kind: Kind::Reflectivity, light: vec![], soft: vec![], sunlit: vec![], tower: vec![], cells: vec![] };
        let flat = Orbit { yaw: 0.0, pitch: 90.0, zoom: 1.0, eye: false };
        // Looking straight down, north is up the screen and east is to the right.
        let (x, y) = grid.project(flat, 600.0, 400.0, [10.0, 10.0, 0.0]);
        assert!(x > 0.0 && y < 0.0);
    }

    /// Velocities of +27 and -27 m/s are a fold; their average would be a false calm.
    #[test]
    fn folded_velocities_are_not_averaged() {
        let column = [(1.0, 0.2, 27.0), (3.0, 0.4, -27.0)];
        assert_eq!(between(&column, 1.9, max_jump(Kind::Velocity)), 27.0);
        assert_eq!(between(&column, 2.1, max_jump(Kind::Velocity)), -27.0);
    }

    #[test]
    fn cutting_and_slicing() {
        let n = N * N * NZ;
        let cells = vec![50.0; n];
        let grid = Grid { half_km: 16.0, kind: Kind::Reflectivity, light: vec![0.5; n], soft: soften(&cells), sunlit: vec![1.0; n], tower: towers(&soften(&cells)), cells };
        assert_eq!(grid.bounds(Side::South, 0.5).0[1], 0.0);
        assert_eq!(grid.bounds(Side::East, 0.25).1[0], 8.0);
        assert_eq!(grid.bounds(Side::Top, 0.5).1[2], grid.top() / 2.0);
        // Facing the cut, the slice shows the full legend colour, not the shaded one.
        let (yaw, pitch) = Side::South.view();
        let look = Look { style: Style::Classic, threshold: 30.0, side: Side::South, cut: 0.5, solid: true, smooth: true };
        let image = grid.render(&[], Orbit { yaw, pitch, zoom: 1.0, eye: false }, 101, 101, look);
        let middle = &image[(50 * 101 + 50) * 4..][..3];
        assert_eq!(middle, Kind::Reflectivity.color(MomentValue::Value(50.0)).unwrap());
        // Every style draws the storm and leaves the empty sky transparent.
        for style in [Style::Classic, Style::Surfaces, Style::Cloud] {
            let look = Look { style, threshold: 30.0, side: Side::South, cut: 0.0, solid: false, smooth: true };
            let image = grid.render(&[], Orbit { yaw: 30.0, pitch: 30.0, zoom: 0.7, eye: false }, 61, 61, look);
            assert_eq!(image[3], 0, "{style:?} corner");
            assert!(image[(30 * 61 + 30) * 4 + 3] > 60, "{style:?} middle");
        }
        // From the ground the picture is complete: sky above, ground below, storm ahead.
        let look = Look { style: Style::Cloud, threshold: 30.0, side: Side::South, cut: 0.0, solid: false, smooth: true };
        let image = grid.render(&[], Orbit { yaw: 0.0, pitch: 10.0, zoom: 1.0, eye: true }, 61, 61, look);
        assert!(image.chunks_exact(4).all(|p| p[3] == 255));
        let brightness = |row: usize| image[(row * 61 + 30) * 4..][..3].iter().map(|&v| v as u32).sum::<u32>();
        assert!(brightness(60) < brightness(1) + 200, "ground under the storm is not brighter than the sky");
    }
}
