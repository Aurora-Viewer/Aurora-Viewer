//! The two colours a picture gives to the light around it: its strongest
//! hue and the next one, made bright enough to be light. A picture with
//! next to no colour gives none, and the light keeps Aurora's.

/// Hues told apart.
const HUES: usize = 24;
/// The pixels looked at, at most.
const SAMPLES: usize = 4096;

pub fn of(rgba: &[u8]) -> Option<[[f32; 3]; 2]> {
    let count = rgba.len() / 4;
    if count == 0 {
        return None;
    }
    let mut weight = [0.0_f32; HUES];
    let mut saturation = [0.0_f32; HUES];
    let mut seen = 0.0_f32;
    for i in (0..count).step_by(count.div_ceil(SAMPLES)) {
        let [r, g, b, a] = [0, 1, 2, 3].map(|k| f32::from(rgba[i * 4 + k]) / 255.0);
        if a < 0.5 {
            continue;
        }
        seen += 1.0;
        let (h, s, v) = hsv([r, g, b]);
        // a pale or dark pixel says little of the colour of the thing
        let w = s * s * v;
        let bin = ((h * HUES as f32) as usize).min(HUES - 1);
        weight[bin] += w;
        saturation[bin] += w * s;
    }
    let total: f32 = weight.iter().sum();
    if seen == 0.0 || total / seen < 0.012 {
        return None;
    }
    // a hue and its neighbours count together
    let around = |i: usize| weight[(i + HUES - 1) % HUES] * 0.5 + weight[i] + weight[(i + 1) % HUES] * 0.5;
    let best = |skip: Option<usize>| {
        (0..HUES)
            .filter(|i| {
                skip.is_none_or(|s| {
                    let d = i.abs_diff(s);
                    d.min(HUES - d) >= 3
                })
            })
            .max_by(|a, b| around(*a).total_cmp(&around(*b)))
    };
    let first = best(None)?;
    let light = |i: usize| {
        let s = (saturation[i] / weight[i].max(1e-6)).clamp(0.5, 0.82);
        rgb((i as f32 + 0.5) / HUES as f32, s, 1.0)
    };
    let second = best(Some(first)).filter(|i| around(*i) > around(first) * 0.22);
    Some([
        light(first),
        // one hue only: the same, a little warmer and paler
        second.map_or_else(|| rgb((first as f32 + 1.4) / HUES as f32, 0.45, 1.0), light),
    ])
}

fn hsv([r, g, b]: [f32; 3]) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let chroma = max - r.min(g).min(b);
    if chroma <= 0.0 {
        return (0.0, 0.0, max);
    }
    let h = if max == r {
        ((g - b) / chroma).rem_euclid(6.0)
    } else if max == g {
        (b - r) / chroma + 2.0
    } else {
        (r - g) / chroma + 4.0
    };
    (h / 6.0, chroma / max, max)
}

fn rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    [5.0, 3.0, 1.0].map(|n: f32| {
        let k = (n + h * 6.0).rem_euclid(6.0);
        v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(pixels: &[([u8; 3], usize)]) -> Vec<u8> {
        pixels
            .iter()
            .flat_map(|([r, g, b], n)| std::iter::repeat_n([*r, *g, *b, 255], *n))
            .flatten()
            .collect()
    }

    #[test]
    fn a_red_thing_on_grey_gives_a_red_light() {
        let [first, _] = of(&picture(&[([90, 90, 92], 800), ([150, 20, 30], 200)])).expect("colours");
        assert!(first[0] > 0.95 && first[1] < 0.55 && first[2] < 0.6, "{first:?}");
    }

    #[test]
    fn two_colours_give_both() {
        let [first, second] = of(&picture(&[([20, 60, 200], 600), ([220, 160, 20], 300)])).expect("colours");
        assert!(first[2] > 0.95, "{first:?}");
        assert!(second[0] > 0.95 && second[2] < 0.6, "{second:?}");
    }

    #[test]
    fn grey_black_white_and_empty_pictures_give_none() {
        assert_eq!(
            of(&picture(&[([128, 128, 128], 500), ([0, 0, 0], 300), ([255, 255, 255], 300)])),
            None
        );
        assert_eq!(of(&[]), None);
        // (nothing but see-through pixels)
        assert_eq!(of(&[255, 0, 0, 0].repeat(64)), None);
    }

    #[test]
    fn hues_come_back_as_they_went() {
        for c in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.5, 0.0], [0.4, 0.2, 0.8]] {
            let (h, s, v) = hsv(c);
            let back = rgb(h, s, v);
            assert!(c.iter().zip(back).all(|(a, b)| (a - b).abs() < 1e-4), "{c:?} {back:?}");
        }
    }
}
