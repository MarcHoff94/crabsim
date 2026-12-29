//! The icon rail and the panel beside it (spec issue 297, PR 3): which place is open, folding,
//! the panel's width, and keeping them in `window.json`.

use crabsim_window::rail::{LeftPanel, Place};

#[test]
fn the_models_panel_is_open_to_start_with_and_a_click_on_its_icon_folds_it() {
    let mut panel = LeftPanel::default();
    assert_eq!(panel.open, Some(Place::Models));
    panel.click(Place::Models);
    assert_eq!(panel.open, None, "the open place's icon folds the panel");
    panel.click(Place::History);
    assert_eq!(panel.open, Some(Place::History));
    panel.click(Place::Libraries);
    assert_eq!(panel.open, Some(Place::Libraries), "another icon switches, without folding");
    panel.show(Place::Libraries);
    assert_eq!(panel.open, Some(Place::Libraries), "a key or link only ever opens");
}

#[test]
fn the_panel_is_never_narrower_or_wider_than_its_bounds() {
    let mut panel = LeftPanel::default();
    assert_eq!(panel.width(), LeftPanel::DEFAULT_WIDTH);
    assert!(panel.set_width(50.0));
    assert_eq!(panel.width(), LeftPanel::LEAST);
    panel.set_width(5000.0);
    assert_eq!(panel.width(), LeftPanel::MOST);
    assert!(!panel.set_width(LeftPanel::MOST + 0.2), "under half a point is no change, so a still panel isn't written every frame");
    panel.set_width(f32::NAN);
    assert_eq!(panel.width(), LeftPanel::DEFAULT_WIDTH);
}

#[test]
fn every_place_has_a_name_it_is_read_back_by_and_a_short_hint() {
    for place in Place::ALL {
        assert_eq!(Place::parse(place.name()), Some(place));
        assert_eq!(Place::parse(&place.name().to_uppercase()), Some(place));
        let sentences = place.hint().matches(". ").count() + 1;
        assert!(sentences <= 2, "{}'s hint is one or two sentences", place.name());
    }
    assert_eq!(Place::ALL.last(), Some(&Place::Settings), "Settings sits at the rail's foot");
}

#[test]
fn the_rail_is_kept_in_window_json_beside_what_else_it_holds() {
    let folder = std::env::temp_dir().join(format!("crabsim-ui-rail-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("window.json");
    assert_eq!(LeftPanel::read(&file), LeftPanel::default(), "nothing kept yet");
    std::fs::write(&file, r#"{"theme": "light"}"#).unwrap();
    let mut panel = LeftPanel::default();
    panel.click(Place::Settings);
    panel.set_width(333.0);
    panel.write(&file).unwrap();
    assert_eq!(LeftPanel::read(&file), panel);
    let whole: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(whole["theme"], "light", "the theme is kept");
    // Folded is kept as folded, and a width out of bounds comes back within them.
    panel.click(Place::Settings);
    panel.write(&file).unwrap();
    assert_eq!(LeftPanel::read(&file).open, None);
    std::fs::write(&file, r#"{"left_panel": {"open": "nowhere", "width": 9}}"#).unwrap();
    let read = LeftPanel::read(&file);
    assert_eq!((read.open, read.width()), (None, LeftPanel::LEAST));
    let _ = std::fs::remove_dir_all(&folder);
}
