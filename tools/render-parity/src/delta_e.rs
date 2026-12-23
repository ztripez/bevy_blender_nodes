//! CIEDE2000 colour difference between two 8-bit sRGB renders, over the pixels both cover.

use serde::Serialize;

/// CIE L*a*b* under the D65 white point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lab {
    /// Lightness.
    pub l: f64,
    /// Green–red axis.
    pub a: f64,
    /// Blue–yellow axis.
    pub b: f64,
}

fn srgb_to_linear(c: f64) -> f64 {
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

impl Lab {
    /// Converts an 8-bit sRGB colour.
    pub fn from_srgb8(rgb: [u8; 3]) -> Self {
        let [r, g, b] = rgb.map(|c| srgb_to_linear(f64::from(c) / 255.0));
        let x = 0.412_456_4 * r + 0.357_576_1 * g + 0.180_437_5 * b;
        let y = 0.212_672_9 * r + 0.715_152_2 * g + 0.072_175_0 * b;
        let z = 0.019_333_9 * r + 0.119_192 * g + 0.950_304_1 * b;
        let f = |t: f64| {
            const E: f64 = 216.0 / 24_389.0;
            const K: f64 = 24_389.0 / 27.0;
            if t > E {
                t.cbrt()
            } else {
                (K * t + 16.0) / 116.0
            }
        };
        let (fx, fy, fz) = (f(x / 0.950_47), f(y), f(z / 1.088_83));
        Self {
            l: 116.0 * fy - 16.0,
            a: 500.0 * (fx - fy),
            b: 200.0 * (fy - fz),
        }
    }
}

/// CIEDE2000 ΔE₀₀ with `kL = kC = kH = 1` (Sharma, Wu and Dalal, 2005).
pub fn ciede2000(p: Lab, q: Lab) -> f64 {
    use std::f64::consts::PI;
    let c_bar = f64::midpoint(p.a.hypot(p.b), q.a.hypot(q.b));
    let c7 = c_bar.powi(7);
    let g = 0.5 * (1.0 - (c7 / (c7 + 25f64.powi(7))).sqrt());
    let (a1, a2) = ((1.0 + g) * p.a, (1.0 + g) * q.a);
    let (c1, c2) = (a1.hypot(p.b), a2.hypot(q.b));
    let hue = |b: f64, a: f64| {
        if a == 0.0 && b == 0.0 {
            0.0
        } else {
            b.atan2(a).rem_euclid(2.0 * PI)
        }
    };
    let (h1, h2) = (hue(p.b, a1), hue(q.b, a2));
    let dl = q.l - p.l;
    let dc = c2 - c1;
    let dh = if c1 * c2 == 0.0 {
        0.0
    } else {
        let d = h2 - h1;
        if d > PI {
            d - 2.0 * PI
        } else if d < -PI {
            d + 2.0 * PI
        } else {
            d
        }
    };
    let dh_big = 2.0 * (c1 * c2).sqrt() * (dh / 2.0).sin();
    let l_bar = f64::midpoint(p.l, q.l);
    let c_bar2 = f64::midpoint(c1, c2);
    let h_bar = if c1 * c2 == 0.0 {
        h1 + h2
    } else if (h1 - h2).abs() <= PI {
        f64::midpoint(h1, h2)
    } else if h1 + h2 < 2.0 * PI {
        (h1 + h2 + 2.0 * PI) / 2.0
    } else {
        (h1 + h2 - 2.0 * PI) / 2.0
    };
    let t = 1.0 - 0.17 * (h_bar - PI / 6.0).cos()
        + 0.24 * (2.0 * h_bar).cos()
        + 0.32 * (3.0 * h_bar + PI / 30.0).cos()
        - 0.20 * (4.0 * h_bar - 63.0 * PI / 180.0).cos();
    let d_theta = PI / 6.0 * (-((h_bar.to_degrees() - 275.0) / 25.0).powi(2)).exp();
    let c7 = c_bar2.powi(7);
    let r_c = 2.0 * (c7 / (c7 + 25f64.powi(7))).sqrt();
    let l50 = (l_bar - 50.0).powi(2);
    let s_l = 1.0 + 0.015 * l50 / (20.0 + l50).sqrt();
    let s_c = 1.0 + 0.045 * c_bar2;
    let s_h = 1.0 + 0.015 * c_bar2 * t;
    let r_t = -(2.0 * d_theta).sin() * r_c;
    let (l, c, h) = (dl / s_l, dc / s_c, dh_big / s_h);
    (l * l + c * c + h * h + r_t * c * h).sqrt()
}

/// ΔE statistics over the pixels both renders cover.
#[derive(Debug, Clone, Serialize)]
pub struct DeltaEStats {
    /// Pixels compared: covered in both images, with every neighbour covered too.
    pub pixels: usize,
    /// Mean ΔE₀₀.
    pub mean: f64,
    /// 95th percentile ΔE₀₀.
    pub p95: f64,
    /// Largest ΔE₀₀.
    pub max: f64,
    /// Fraction of covered pixels that only one render covers: a silhouette mismatch.
    pub coverage_mismatch: f64,
}

/// An RGBA8 image, rows top to bottom.
pub struct Rgba8<'a> {
    /// Width in pixels.
    pub width: usize,
    /// Height in pixels.
    pub height: usize,
    /// `width * height * 4` bytes.
    pub data: &'a [u8],
}

impl Rgba8<'_> {
    fn covered(&self, x: usize, y: usize) -> bool {
        self.data[(y * self.width + x) * 4 + 3] >= 128
    }

    fn rgb(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.width + x) * 4;
        [self.data[i], self.data[i + 1], self.data[i + 2]]
    }
}

/// Compares two renders of the same size. A pixel counts when both cover it and its eight
/// neighbours, so antialiased silhouettes are left out; `heatmap`, when given, receives an
/// RGBA8 image of ΔE (white is 10 or more, transparent is not compared).
///
/// # Errors
///
/// Returns an error when the sizes differ or no pixel is compared.
pub fn compare(
    a: &Rgba8<'_>,
    b: &Rgba8<'_>,
    mut heatmap: Option<&mut Vec<u8>>,
) -> anyhow::Result<DeltaEStats> {
    anyhow::ensure!(
        a.width == b.width && a.height == b.height,
        "render sizes differ: {}x{} and {}x{}",
        a.width,
        a.height,
        b.width,
        b.height
    );
    let (w, h) = (a.width, a.height);
    let both = |x: usize, y: usize| a.covered(x, y) && b.covered(x, y);
    if let Some(map) = heatmap.as_deref_mut() {
        map.clear();
        map.resize(w * h * 4, 0);
    }
    let (mut values, mut either, mut only_one) = (Vec::new(), 0usize, 0usize);
    for y in 0..h {
        for x in 0..w {
            if a.covered(x, y) || b.covered(x, y) {
                either += 1;
                if !both(x, y) {
                    only_one += 1;
                }
            }
            let interior = x > 0
                && y > 0
                && x + 1 < w
                && y + 1 < h
                && (y - 1..=y + 1).all(|j| (x - 1..=x + 1).all(|i| both(i, j)));
            if !interior {
                continue;
            }
            let d = ciede2000(Lab::from_srgb8(a.rgb(x, y)), Lab::from_srgb8(b.rgb(x, y)));
            if let Some(map) = heatmap.as_deref_mut() {
                let v = (d / 10.0 * 255.0).clamp(0.0, 255.0) as u8;
                map[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&[v, v, v, 255]);
            }
            values.push(d);
        }
    }
    anyhow::ensure!(!values.is_empty(), "the renders share no covered pixels");
    values.sort_by(f64::total_cmp);
    let n = values.len();
    let p95 = values[((n as f64 * 0.95).ceil() as usize).clamp(1, n) - 1];
    Ok(DeltaEStats {
        pixels: n,
        mean: values.iter().sum::<f64>() / n as f64,
        p95,
        max: values[n - 1],
        coverage_mismatch: only_one as f64 / either.max(1) as f64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lab(l: f64, a: f64, b: f64) -> Lab {
        Lab { l, a, b }
    }

    #[test]
    fn matches_sharma_reference_pairs() {
        // Pairs 1, 7, 17, 25 and 34 of Sharma, Wu and Dalal (2005), Table 1.
        let pairs = [
            (
                lab(50.0, 2.6772, -79.7751),
                lab(50.0, 0.0, -82.7485),
                2.0425,
            ),
            (lab(50.0, 0.0, 0.0), lab(50.0, -1.0, 2.0), 2.3669),
            (lab(50.0, 2.5, 0.0), lab(73.0, 25.0, -18.0), 27.1492),
            (
                lab(60.2574, -34.0099, 36.2677),
                lab(60.4626, -34.1751, 39.4387),
                1.2644,
            ),
            (
                lab(22.7233, 20.0904, -46.6940),
                lab(23.0331, 14.9730, -42.5619),
                2.0373,
            ),
        ];
        for (p, q, expected) in pairs {
            let got = ciede2000(p, q);
            assert!(
                (got - expected).abs() < 1e-4,
                "{p:?} {q:?}: {got} != {expected}"
            );
            assert!((ciede2000(q, p) - got).abs() < 1e-9);
        }
    }

    #[test]
    fn white_is_l100() {
        let white = Lab::from_srgb8([255, 255, 255]);
        assert!((white.l - 100.0).abs() < 1e-3 && white.a.abs() < 1e-2 && white.b.abs() < 1e-2);
    }

    #[test]
    fn compares_only_interior_pixels() -> anyhow::Result<()> {
        fn image(data: &[u8]) -> Rgba8<'_> {
            Rgba8 {
                width: 4,
                height: 4,
                data,
            }
        }
        // A 4x4 image fully covered: only the 2x2 centre has all neighbours covered.
        let a = [100u8, 50, 25, 255].repeat(16);
        let mut b = a.clone();
        b[(5 * 4)..(5 * 4 + 3)].copy_from_slice(&[110, 50, 25]);
        let stats = compare(&image(&a), &image(&b), None)?;
        assert_eq!(stats.pixels, 4);
        assert!(stats.max > 1.0 && stats.mean < stats.max);
        assert!(stats.coverage_mismatch.abs() < f64::EPSILON);
        Ok(())
    }
}
