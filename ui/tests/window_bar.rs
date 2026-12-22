//! The window bar's order, what `gw` reaches and its labels (issue 336).

use crabsim_ui::keys::{Command, Key, Keys};
use crabsim_ui::window_bar::{BarWindow, MAX_LABEL, Open, WindowBar, hover};

fn open(windows: &[BarWindow]) -> Vec<Open> {
    windows.iter().map(|&window| Open::new(window, format!("{window:?}"))).collect()
}

#[test]
fn windows_keep_the_order_they_were_opened_in() {
    let mut bar = WindowBar::default();
    bar.follow(open(&[BarWindow::Object(7)]));
    bar.follow(open(&[BarWindow::Class, BarWindow::Object(7)]));
    bar.follow(open(&[BarWindow::Object(3), BarWindow::Object(7), BarWindow::Class]));
    let order: Vec<BarWindow> = bar.windows().iter().map(|open| open.window).collect();
    assert_eq!(order, [BarWindow::Object(7), BarWindow::Class, BarWindow::Object(3)]);
}

#[test]
fn a_window_opened_again_goes_to_the_end() {
    let mut bar = WindowBar::default();
    bar.follow(open(&[BarWindow::Paths, BarWindow::Keys]));
    bar.follow(open(&[BarWindow::Keys]));
    bar.follow(open(&[BarWindow::Keys, BarWindow::Paths]));
    let order: Vec<BarWindow> = bar.windows().iter().map(|open| open.window).collect();
    assert_eq!(order, [BarWindow::Keys, BarWindow::Paths]);
}

#[test]
fn a_title_follows_its_window() {
    let mut bar = WindowBar::default();
    bar.follow(vec![Open::new(BarWindow::Class, "Class Robot")]);
    bar.follow(vec![Open::new(BarWindow::Class, "Class Welder")]);
    assert_eq!(bar.windows()[0].title, "Class Welder");
}

#[test]
fn the_bar_shows_from_two_windows() {
    let mut bar = WindowBar::default();
    assert!(!bar.shows());
    bar.follow(open(&[BarWindow::Object(1)]));
    assert!(!bar.shows());
    bar.follow(open(&[BarWindow::Object(1), BarWindow::Selection]));
    assert!(bar.shows());
}

#[test]
fn gw_steps_on_from_the_window_in_front_and_round() {
    let mut bar = WindowBar::default();
    bar.follow(open(&[BarWindow::Object(1), BarWindow::Object(2), BarWindow::Class]));
    assert_eq!(bar.next(None, None), Some(BarWindow::Object(1)));
    assert_eq!(bar.next(Some(BarWindow::Object(1)), None), Some(BarWindow::Object(2)));
    assert_eq!(bar.next(Some(BarWindow::Class), None), Some(BarWindow::Object(1)));
    // A window in front that the bar doesn't hold starts it over.
    assert_eq!(bar.next(Some(BarWindow::Keys), None), Some(BarWindow::Object(1)));
}

#[test]
fn a_count_picks_a_window_by_its_place() {
    let mut bar = WindowBar::default();
    bar.follow(open(&[BarWindow::Object(1), BarWindow::Object(2), BarWindow::Class]));
    assert_eq!(bar.next(Some(BarWindow::Object(1)), Some(3)), Some(BarWindow::Class));
    assert_eq!(bar.next(None, Some(4)), None);
    assert_eq!(bar.next(None, Some(0)), None);
    assert_eq!(WindowBar::default().next(None, None), None);
}

#[test]
fn the_front_is_the_open_window_drawn_last() {
    let mut bar = WindowBar::default();
    bar.follow(open(&[BarWindow::Object(1), BarWindow::Class]));
    assert_eq!(bar.front(&[BarWindow::Class, BarWindow::Object(1), BarWindow::Keys]), Some(BarWindow::Object(1)));
    assert_eq!(bar.front(&[BarWindow::Keys]), None);
}

#[test]
fn close_the_others_leaves_one() {
    let mut bar = WindowBar::default();
    bar.follow(open(&[BarWindow::Object(1), BarWindow::Class, BarWindow::Paths]));
    assert_eq!(bar.others(BarWindow::Class), [BarWindow::Object(1), BarWindow::Paths]);
}

#[test]
fn a_long_title_is_cut_on_its_button() {
    let long = Open::new(BarWindow::Object(1), "Trim unload station with a very long name");
    assert_eq!(long.label().chars().count(), MAX_LABEL);
    assert!(long.label().ends_with('\u{2026}'));
    assert_eq!(Open::new(BarWindow::Class, "Class Robot").label(), "Class Robot");
}

#[test]
fn hover_text_is_short() {
    let text = hover("Trim unload station with a very long name");
    assert!(text.matches(". ").count() <= 1, "two sentences at most: {text}");
    assert!(text.chars().count() <= 160, "{text}");
}

#[test]
fn gw_steps_through_the_windows_and_a_count_picks_one() {
    let mut keys = Keys::default();
    assert_eq!(keys.press(Key::Char('g')), Vec::<Command>::new(), "g waits for its second key");
    assert_eq!(keys.press(Key::Char('w')), vec![Command::NextWindow(None)]);
    keys.press(Key::Char('3'));
    keys.press(Key::Char('g'));
    assert_eq!(keys.press(Key::Char('w')), vec![Command::NextWindow(Some(3))]);
    // gW still closes every object window.
    keys.press(Key::Char('g'));
    assert_eq!(keys.press(Key::Char('W')), vec![Command::CloseAllWindows]);
}
