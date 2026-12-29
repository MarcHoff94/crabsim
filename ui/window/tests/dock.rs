//! The bottom dock (spec issue 297, PR 4): its tabs, folding, maximizing, its height and keeping
//! them in `window.json`.

use crabsim_window::dock::{BottomDock, DockTab};

#[test]
fn a_click_on_the_open_tab_folds_the_dock_and_another_tab_opens_it() {
    let mut dock = BottomDock::default();
    assert!(dock.showing(DockTab::MustDo), "what the model must do shows to start with");
    dock.click(DockTab::Results);
    assert!(dock.showing(DockTab::Results));
    assert!(!dock.showing(DockTab::MustDo), "only the open tab is read");
    dock.click(DockTab::Results);
    assert!(dock.folded());
    assert!(!dock.showing(DockTab::Results), "folded, no tab's contents show, so none is read");
    assert_eq!(dock.open(), DockTab::Results, "the tab stays marked");
    dock.click(DockTab::Log);
    assert!(dock.showing(DockTab::Log), "a click on another tab unfolds the dock at it");
}

#[test]
fn a_double_click_maximizes_the_dock_and_another_restores_it() {
    let mut dock = BottomDock::default();
    dock.double_click(DockTab::Runs);
    assert!(dock.maximized());
    assert!(dock.showing(DockTab::Runs));
    dock.show(DockTab::Results);
    assert!(dock.maximized(), "a key keeps the dock as big as it is");
    dock.double_click(DockTab::Results);
    assert!(!dock.maximized());
    // Folding a maximized dock folds it, and it opens again at its own height.
    dock.double_click(DockTab::Results);
    dock.click(DockTab::Results);
    assert!(dock.folded() && !dock.maximized());
    dock.click(DockTab::Results);
    assert!(!dock.maximized());
}

#[test]
fn the_dock_is_never_lower_than_its_least() {
    let mut dock = BottomDock::default();
    assert!(dock.set_height(40.0));
    assert_eq!(dock.height(), BottomDock::LEAST);
    assert!(!dock.set_height(BottomDock::LEAST + 0.2));
    dock.set_height(f32::INFINITY);
    assert_eq!(dock.height(), BottomDock::DEFAULT_HEIGHT);
}

#[test]
fn every_tab_has_a_name_and_a_one_sentence_hint() {
    for tab in DockTab::ALL {
        assert!(!tab.name().is_empty());
        assert_eq!(tab.hint().matches(". ").count(), 0, "{}'s hint is one sentence", tab.name());
    }
}

#[test]
fn the_dock_is_kept_in_window_json_and_never_opens_maximized() {
    let folder = std::env::temp_dir().join(format!("crabsim-ui-dock-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("window.json");
    assert_eq!(BottomDock::read(&file), BottomDock::default());
    std::fs::write(&file, r#"{"theme": "dark", "left_panel": {"open": "Models", "width": 300}}"#).unwrap();
    let mut dock = BottomDock::default();
    dock.click(DockTab::Runs);
    dock.set_height(333.0);
    dock.click(DockTab::Runs);
    dock.write(&file).unwrap();
    assert_eq!(BottomDock::read(&file), dock);
    let whole: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(whole["left_panel"]["width"], 300, "what else the file keeps stays");
    dock.double_click(DockTab::Log);
    dock.write(&file).unwrap();
    let read = BottomDock::read(&file);
    assert!(read.showing(DockTab::Log) && !read.maximized());
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn each_tabs_question_mark_says_what_it_is_for_in_one_or_two_sentences() {
    use crabsim_window::dock::DockTab;
    for tab in DockTab::ALL {
        let about = tab.about();
        let sentences = about.matches(". ").count() + usize::from(about.ends_with('.'));
        assert!((1..=2).contains(&sentences), "{}: {about}", tab.name());
    }
}
