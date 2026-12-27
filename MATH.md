# The math in HookEcho

R = 6371 km (Earth), R' = 4/3 R, h0 = antenna height, r = slant range, e = tilt.

| What | Formula | Source |
|---|---|---|
| Beam height | sqrt(r² + (R'+h0)² + 2r(R'+h0) sin e) − R' | [Law of Cosines, Precalculus 8.2](https://openstax.org/books/precalculus/pages/8-2-non-right-triangles-law-of-cosines) |
| Ground distance | s = R'θ, sin θ = r cos e / (R'+h) | Law of Sines (Precalculus 8.1), [arc length s = rθ](https://openstax.org/books/precalculus/pages/5-key-equations) |
| Slant range from ground distance | (R'+h0) sin θ / cos(e+θ) | Law of Sines |
| Map (Web Mercator) y | ln(sec φ + tan φ) | Integral of sec, [Calculus Vol. 2, 3.2](https://openstax.org/books/calculus-volume-2/pages/3-2-trigonometric-integrals) |
| Storm-relative velocity | v − S cos(direction − azimuth) | Vectors and dot product (Precalculus 8.8) |
| What Doppler radar measures | only motion along the beam | [Doppler effect, University Physics Vol. 1, 17.7](https://openstax.org/books/university-physics-volume-1/pages/17-7-the-doppler-effect) |

## Storm tools and 3D

| What | Formula | Where | Reference |
|---|---|---|---|
| Smoothing | weighted average of the 4 nearest gates | radar.rs | linear interpolation, [line through 2 points](https://mathsisfun.com/algebra/line-equation-2points.html) |
| Height between two beams (3D) | v = lo + t (hi - lo) | volume3d.rs | same |
| VIL | trapezoid-style sum over height | products.rs | [numerical integration, Calculus Vol. 2, 3.6](https://openstax.org/books/calculus-volume-2/pages/3-6-numerical-integration) |
| Matching two scans | correlation coefficient r | analysis.rs | [Precalculus 2e, 2.4](https://openstax.org/books/precalculus-2e/pages/2-4-fitting-linear-models-to-data) |
| Storm speed from several scans | least squares slope | analysis.rs | [Math is Fun](https://mathsisfun.com/data/least-squares-regression.html) |
| 3D camera | dot products with right, up and forward vectors | volume3d.rs | Vectors (Precalculus 8.8) |

The path cone is extrapolation: a prediction outside the measured data, which gets less
reliable the further out it goes. Its half-width is 3 km plus the larger of the scatter
between measurements and 20% of the speed, times the elapsed time. These numbers are
choices made for this program, not a published method.

## Not from OpenStax

* **R' = 4/3 R** is the standard radar-meteorology allowance for the atmosphere bending
  the beam. See the [NOAA-derived formula sheet](https://wx.erau.edu/faculty/mullerb/Wx365/Doppler_formulas/doppler_formulas.pdf).
  Unusual temperature layers make real beam heights differ.
* **Folded velocities** are never averaged together (smoothing, between beams, or between 3D cells).
* **3D shading** uses the slope of the values as the surface direction. It is for readability only.
* **VIL** counts a beam with no echo as empty air. It uses Greene and Clark (1972): 3.44e-6 x Z^(4/7) x layer depth, with Z capped at 56 dBZ.
* **Velocity unfolding**: a measured speed can be off by a whole number of 2 x Vn (Vn = Nyquist
  velocity). Neighbouring gates within half of Vn form a patch; patches are joined along their
  longest borders first, each shifted by the multiple of 2 Vn that best matches; each connected
  area is then centred near zero. Results over 90 m/s are thrown out and the raw value kept.
  It can be wrong where echoes are patchy.
* **Cloud and surface styles**: values are blurred with 1-2-1 weights; surfaces sit at the
  "hide weaker than" value and 13 and 24 dBZ above it. Cloud colour and texture are artistic.
* **Storm tracks**: centre of each core weighted by dBZ, matched to where it was heading, speed
  by least squares over up to 5 scans.
* **Rotation detection** thresholds (30 m/s on the lowest tilt, 22 m/s on the next, within 2.5 km,
  rain of 30 dBZ or more; debris: CC under 0.8 with 35 dBZ or more) are tuned for this program.
* **Haversine distance, bearing and destination point** are spherical trigonometry.

Tests compare beam height and ground distance with the `nexrad-model` library's own code.
