//! The window's look meets WCAG AA (spec issue 297, PR 1): every text role against every ground
//! it's drawn on, in both themes, and every state against the canvas.

use crabsim_ui::theme::{self, CANVAS, CANVAS_TEXT, MU_COLOURS, MU_FRAME, Palette, Theme, contrast};
use crabsim_ui::view::{Shade, rgb};

/// WCAG AA for text.
const TEXT: f64 = 4.5;
/// WCAG AA for what has to be seen but isn't text: outlines, a state's colour, an MU.
const SEEN: f64 = 3.0;

const SHADES: [Shade; 11] = [
    Shade::Unknown,
    Shade::Idle,
    Shade::Busy,
    Shade::Holding,
    Shade::Blocked,
    Shade::Paused,
    Shade::Failed,
    Shade::Stopped,
    Shade::Receiving,
    Shade::Loading,
    Shade::Unloading,
];

fn grounds(palette: &Palette) -> [(&'static str, theme::Rgb); 4] {
    [("window", palette.window), ("panel", palette.panel), ("raised", palette.raised), ("hover", palette.hover)]
}

fn text_roles(palette: &Palette) -> [(&'static str, theme::Rgb); 7] {
    [
        ("text", palette.text),
        ("muted", palette.muted),
        ("accent", palette.accent),
        ("mark", palette.mark),
        ("note", palette.note),
        ("problem", palette.problem),
        ("met", palette.met),
    ]
}

#[test]
fn every_text_role_reads_on_every_ground_in_both_themes() {
    let mut failures = Vec::new();
    for theme in Theme::ALL {
        let palette = theme.palette();
        for (ground, behind) in grounds(palette) {
            for (role, colour) in text_roles(palette).into_iter().chain([("working", palette.working)]) {
                let ratio = contrast(colour, behind);
                if ratio < TEXT {
                    failures.push(format!("{} {role} on {ground}: {ratio:.2}", theme.name()));
                }
            }
        }
        let ratio = contrast(palette.selection_text, palette.selection);
        if ratio < TEXT {
            failures.push(format!("{} selection text: {ratio:.2}", theme.name()));
        }
        // Text on a selected row is drawn in the text colour too.
        let ratio = contrast(palette.text, palette.selection);
        if ratio < TEXT {
            failures.push(format!("{} text on selection: {ratio:.2}", theme.name()));
        }
    }
    assert!(failures.is_empty(), "under 4.5:1:\n{}", failures.join("\n"));
}

#[test]
fn notices_and_cards_read_in_both_themes() {
    let mut failures = Vec::new();
    for theme in Theme::ALL {
        let palette = theme.palette();
        let notices = &palette.notices;
        for (name, ground) in [
            ("claim", notices.claim),
            ("folder", notices.folder),
            ("rust", notices.rust),
            ("changed", notices.changed),
            ("breakpoint", notices.breakpoint),
            ("error", notices.error),
        ] {
            let ratio = contrast(palette.notice_text, ground);
            if ratio < TEXT {
                failures.push(format!("{} notice {name}: {ratio:.2}", theme.name()));
            }
        }
        let cards = &palette.cards;
        for (name, ground) in
            [("mine", cards.mine), ("waiting", cards.waiting), ("asking", cards.asking), ("request", cards.request), ("plan", cards.plan)]
        {
            for (role, colour) in text_roles(palette) {
                let ratio = contrast(colour, ground);
                if ratio < TEXT {
                    failures.push(format!("{} {role} on the {name} card: {ratio:.2}", theme.name()));
                }
            }
        }
    }
    assert!(failures.is_empty(), "under 4.5:1:\n{}", failures.join("\n"));
}

#[test]
fn outlines_are_seen_on_panels_and_fields() {
    for theme in Theme::ALL {
        let palette = theme.palette();
        for (ground, behind) in grounds(palette) {
            let ratio = contrast(palette.outline, behind);
            assert!(ratio >= SEEN, "{} outline on {ground}: {ratio:.2}", theme.name());
        }
    }
}

#[test]
fn every_state_is_seen_on_the_canvas_and_stands_apart_from_the_others() {
    for shade in SHADES {
        let colour = theme::from_floats(rgb(shade));
        let ratio = contrast(colour, CANVAS);
        assert!(ratio >= SEEN, "{shade:?} on the canvas: {ratio:.2}");
    }
    for (index, one) in SHADES.iter().enumerate() {
        for other in &SHADES[index + 1..] {
            assert_ne!(rgb(*one), rgb(*other), "{one:?} and {other:?} share a colour");
        }
    }
    assert!(contrast(CANVAS_TEXT, CANVAS) >= TEXT, "the canvas's text");
}

#[test]
fn mus_are_seen_against_their_frame_and_each_class_has_its_own_colour() {
    for (kind, colour) in MU_COLOURS.iter().enumerate() {
        let ratio = contrast(*colour, MU_FRAME);
        assert!(ratio >= SEEN, "MU colour {kind} on its frame: {ratio:.2}");
        assert_eq!(theme::mu_colour(kind), *colour);
        assert_eq!(theme::mu_colour(kind + MU_COLOURS.len()), *colour, "the colours start again after the last");
    }
    for (index, one) in MU_COLOURS.iter().enumerate() {
        assert!(!MU_COLOURS[index + 1..].contains(one), "MU colour {index} repeats");
    }
}

#[test]
fn the_wcag_ratio_is_worked_out_as_the_standard_does() {
    assert!((contrast([0, 0, 0], [255, 255, 255]) - 21.0).abs() < 1e-9);
    assert!((contrast([118, 118, 118], [255, 255, 255]) - 4.54).abs() < 0.01, "#767676 on white is the classic 4.54");
    assert_eq!(contrast([10, 20, 30], [10, 20, 30]), 1.0);
}

#[test]
fn dark_is_the_default_and_a_theme_is_kept_with_the_window() {
    assert_eq!(Theme::default(), Theme::Dark);
    assert_eq!(Theme::parse(" Light "), Some(Theme::Light));
    assert_eq!(Theme::parse("blue"), None);
    let folder = std::env::temp_dir().join(format!("crabsim-theme-{}", std::process::id()));
    let file = folder.join("window.json");
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(Theme::read(&file), Theme::Dark, "nothing kept yet");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(&file, r#"{"chat": {"out": true}}"#).unwrap();
    Theme::Light.write(&file).unwrap();
    assert_eq!(Theme::read(&file), Theme::Light);
    let whole: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(whole["chat"]["out"], true, "what else the file keeps stays");
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_count_on_an_object_reads_whatever_its_state() {
    for shade in SHADES {
        let fill = theme::from_floats(rgb(shade));
        let ratio = contrast(theme::ink_on(fill), fill);
        assert!(ratio >= TEXT, "a count on {shade:?}: {ratio:.2}");
    }
}
