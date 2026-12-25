//! Turns the channels of the overlay (see glass.wgsl) into colours, for glass that is not ours.

/// Premultiplied RGBA. Red is text and icons, green the accent colour, blue a soft highlight.
pub fn colour(overlay: &[u8], dark: bool, accent: [f32; 3]) -> Vec<u8> {
    let ink = if dark { [1.0; 3] } else { [0.05, 0.05, 0.07] };
    let light = 0.2126 * accent[0] + 0.7152 * accent[1] + 0.0722 * accent[2];
    let on_accent = if light < 0.45 { [1.0; 3] } else { [0.08, 0.08, 0.10] };
    let mut out = vec![0; overlay.len()];
    for (o, i) in out.chunks_exact_mut(4).zip(overlay.chunks_exact(4)) {
        if i[..3] == [0, 0, 0] { continue }
        let [r, g, b] = [i[0], i[1], i[2]].map(|v| v as f32 / 255.0);
        let mut c = [0.0f32; 4];
        let mut over = |rgb: [f32; 3], a: f32| {
            for k in 0..3 { c[k] = c[k] * (1.0 - a) + rgb[k] * a }
            c[3] = c[3] * (1.0 - a) + a;
        };
        over(ink, b * 0.14);
        over(accent, g);
        over(std::array::from_fn(|k| ink[k] * (1.0 - g) + on_accent[k] * g), r);
        o.copy_from_slice(&c.map(|v| (v * 255.0 + 0.5) as u8));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::colour;

    #[test]
    fn channels_become_colours() {
        let blue = [0.0, 0.0, 1.0];
        assert_eq!(colour(&[0, 0, 0, 0], true, blue), [0, 0, 0, 0]);
        assert_eq!(colour(&[255, 0, 0, 255], true, blue), [255, 255, 255, 255]);
        assert_eq!(colour(&[0, 255, 0, 255], false, blue), [0, 0, 255, 255]);
        assert_eq!(colour(&[255, 255, 0, 255], false, blue), [255, 255, 255, 255]);
        assert_eq!(colour(&[0, 0, 255, 255], true, blue), [36, 36, 36, 36]);
    }
}
