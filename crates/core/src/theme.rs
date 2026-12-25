//! Colours for the Material 3 Expressive look, made from one hue.
use serde::Serialize;

pub type Rgb = [f32; 3];

/// Name and OKLCH hue.
pub const HUES: [(&str, f32); 6] =
    [("ブルー", 262.0), ("バイオレット", 305.0), ("ピンク", 0.0), ("オレンジ", 55.0), ("グリーン", 150.0), ("ティール", 195.0)];

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Theme {
    pub primary: Rgb,
    pub on_primary: Rgb,
    pub primary_container: Rgb,
    pub on_primary_container: Rgb,
    pub tertiary_container: Rgb,
    pub surface: Rgb,
    /// Behind the toolbar: a step away from the surface.
    pub surface_container: Rgb,
    pub surface_high: Rgb,
    pub on_surface: Rgb,
}

fn oklch(l: f32, c: f32, hue: f32) -> Rgb {
    let (sin, cos) = hue.to_radians().sin_cos();
    let convert = |c: f32| {
        let (a, b) = (c * cos, c * sin);
        let l_ = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
        let m = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
        let s = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
        [
            4.076_741_7 * l_ - 3.307_711_6 * m + 0.230_969_94 * s,
            -1.268_438 * l_ + 2.609_757_4 * m - 0.341_319_4 * s,
            -0.004_196_086_3 * l_ - 0.703_418_6 * m + 1.707_614_7 * s,
        ]
    };
    // Less colourful until the screen can show it, so that hues do not shift.
    let mut c = c;
    let mut rgb = convert(c);
    while c > 0.0 && rgb.iter().any(|v| !(-0.0005..=1.0005).contains(v)) {
        c -= 0.004;
        rgb = convert(c.max(0.0));
    }
    rgb.map(|v| {
        let v = v.clamp(0.0, 1.0);
        if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
    })
}

pub fn theme(colour: usize, dark: bool) -> Theme {
    let h = HUES[colour % HUES.len()].1;
    if dark {
        Theme {
            primary: oklch(0.83, 0.10, h),
            on_primary: oklch(0.30, 0.10, h),
            primary_container: oklch(0.42, 0.11, h),
            on_primary_container: oklch(0.93, 0.05, h),
            tertiary_container: oklch(0.44, 0.10, h + 60.0),
            surface: oklch(0.24, 0.012, h),
            surface_container: oklch(0.17, 0.010, h),
            surface_high: oklch(0.32, 0.018, h),
            on_surface: oklch(0.92, 0.008, h),
        }
    } else {
        Theme {
            primary: oklch(0.49, 0.15, h),
            on_primary: [1.0; 3],
            primary_container: oklch(0.90, 0.07, h),
            on_primary_container: oklch(0.30, 0.10, h),
            tertiary_container: oklch(0.90, 0.07, h + 60.0),
            surface: oklch(0.985, 0.006, h),
            surface_container: oklch(0.915, 0.026, h),
            surface_high: oklch(0.945, 0.016, h),
            on_surface: oklch(0.22, 0.015, h),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_readable() {
        let light = |c: Rgb| {
            let l = c.map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
            0.2126 * l[0] + 0.7152 * l[1] + 0.0722 * l[2]
        };
        let contrast = |a, b| {
            let (a, b) = (light(a), light(b));
            (f32::max(a, b) + 0.05) / (f32::min(a, b) + 0.05)
        };
        for i in 0..HUES.len() {
            for dark in [false, true] {
                let t = theme(i, dark);
                for (text, on) in [
                    (t.on_primary, t.primary), (t.on_primary_container, t.primary_container),
                    (t.on_surface, t.surface), (t.on_surface, t.surface_container), (t.on_surface, t.surface_high),
                    (t.on_surface, t.tertiary_container),
                ] {
                    assert!(contrast(text, on) >= 4.5, "{i} {dark}: {text:?} on {on:?}");
                }
            }
        }
    }
}
