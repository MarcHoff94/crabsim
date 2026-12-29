//! crabsim's logo in the window: its pictures decode, at the sizes the window draws them at, and
//! the wordmark is seen on the top bar in both themes and on the canvas (WCAG's 3:1 for what
//! isn't text).

use crabsim_window::logo::{self, BAR_HEIGHT, CANVAS_HEIGHT, CANVAS_WORDMARK, ICON, Pixels};
use crabsim_window::theme::{CANVAS, Rgb, Theme, contrast};

/// WCAG AA for what has to be seen but isn't text.
const SEEN: f64 = 3.0;

/// The colours of a picture's pixels that are fully drawn, leaving out its smoothed edges.
fn solid_colours(pixels: &Pixels) -> Vec<Rgb> {
    let mut colours: Vec<Rgb> = pixels.rgba.as_chunks::<4>().0.iter().filter(|pixel| pixel[3] == 255).map(|pixel| [pixel[0], pixel[1], pixel[2]]).collect();
    colours.sort();
    colours.dedup();
    colours
}

#[test]
fn the_icon_is_square() {
    let icon = logo::decode(ICON).unwrap();
    assert_eq!((icon.width, icon.height), (128, 128));
    assert_eq!(icon.rgba.len(), 128 * 128 * 4);
}

#[test]
fn the_wordmarks_are_twice_as_sharp_as_they_are_drawn() {
    for theme in Theme::ALL {
        let bar = logo::decode(logo::bar_wordmark(theme)).unwrap();
        assert_eq!(bar.height as f32, 2.0 * BAR_HEIGHT, "{} top bar", theme.name());
    }
    let canvas = logo::decode(CANVAS_WORDMARK).unwrap();
    assert_eq!(canvas.height as f32, 2.0 * CANVAS_HEIGHT);
}

#[test]
fn the_wordmark_is_seen_on_the_top_bar_and_the_canvas() {
    let mut failures = Vec::new();
    let mut check = |place: String, png: &[u8], ground: Rgb| {
        let colours = solid_colours(&logo::decode(png).unwrap());
        assert!(!colours.is_empty(), "{place}: no solid pixels");
        for colour in colours {
            let ratio = contrast(colour, ground);
            if ratio < SEEN {
                failures.push(format!("{place}: {colour:?} at {ratio:.2}"));
            }
        }
    };
    for theme in Theme::ALL {
        check(format!("{} top bar", theme.name()), logo::bar_wordmark(theme), theme.palette().panel);
    }
    check("canvas".into(), CANVAS_WORDMARK, CANVAS);
    assert!(failures.is_empty(), "under 3:1:\n{}", failures.join("\n"));
}
