//! AutoCAD's numbered colours (the AutoCAD Color Index) as red, green and blue.

pub type Rgb = [u8; 3];

/// Colour 7, which a CAD program draws white on a dark ground and black on a light one. The canvas
/// is dark.
pub(crate) const BLACK_OR_WHITE: Rgb = [255, 255, 255];

/// A colour by its number: 1 to 9 the named ones, 10 to 249 the wheel, 250 to 255 greys.
pub(crate) fn of_index(index: i64) -> Rgb {
    match index {
        1 => [255, 0, 0],
        2 => [255, 255, 0],
        3 => [0, 255, 0],
        4 => [0, 255, 255],
        5 => [0, 0, 255],
        6 => [255, 0, 255],
        8 => [128, 128, 128],
        9 => [192, 192, 192],
        10..=249 => of_the_wheel(index as usize),
        250..=255 => [[51; 3], [80; 3], [105; 3], [130; 3], [190; 3], [255; 3]][index as usize - 250],
        _ => BLACK_OR_WHITE,
    }
}

/// The wheel has 24 hues, 15 degrees apart, each in five brightnesses, full and pale by turns.
fn of_the_wheel(index: usize) -> Rgb {
    const BRIGHTNESS: [f64; 5] = [255.0, 189.0, 129.0, 104.0, 79.0];
    let (hue, shade) = ((index - 10) / 10, (index - 10) % 10);
    let brightness = BRIGHTNESS[shade / 2];
    // How far each channel is from the brightest, by the hue's place in its sixth of the wheel.
    let place = hue as f64 / 4.0;
    let channel = |peak: f64| {
        let away = (place - peak).rem_euclid(6.0);
        let away = away.min(6.0 - away);
        (2.0 - away).clamp(0.0, 1.0)
    };
    // Pale colours are two thirds white.
    let pale = if shade % 2 == 1 { 2.0 / 3.0 } else { 0.0 };
    [0.0, 2.0, 4.0].map(|peak| ((pale + channel(peak) * (1.0 - pale)) * brightness).round() as u8)
}

/// A colour as the canvas can show it: a drawing made for white paper may say plain black, which
/// would be lost on the dark ground.
pub(crate) fn on_dark(colour: Rgb) -> Rgb {
    if colour.iter().all(|&channel| channel < 40) { BLACK_OR_WHITE } else { colour }
}

/// A true colour, as a DXF gives it in one number.
pub(crate) fn of_number(number: i64) -> Rgb {
    [(number >> 16) as u8, (number >> 8) as u8, number as u8]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wheel_has_autocads_colours() {
        assert_eq!(of_index(10), [255, 0, 0]);
        assert_eq!(of_index(11), [255, 170, 170]);
        assert_eq!(of_index(30), [255, 128, 0]);
        assert_eq!(of_index(50), [255, 255, 0]);
        assert_eq!(of_index(90), [0, 255, 0]);
        assert_eq!(of_index(130), [0, 255, 255]);
        assert_eq!(of_index(170), [0, 0, 255]);
        assert_eq!(of_index(210), [255, 0, 255]);
        assert_eq!(of_index(12), [189, 0, 0]);
        assert_eq!(of_index(13), [189, 126, 126]);
    }

    #[test]
    fn black_shows_on_the_dark_canvas() {
        assert_eq!(on_dark(of_number(0)), [255, 255, 255]);
        assert_eq!(on_dark(of_number(0x0012_80FF)), [18, 128, 255]);
        assert_eq!(on_dark(of_index(250)), [51, 51, 51]);
    }
}
