//! The list one can pick from or type in (spec issue 408, V1), without a window.

use crabsim_window::pick::{matched, narrowed, shown_as, Entries, Entry, Leaving, Left, Picking};
use std::sync::Arc;

fn list() -> Entries {
    Arc::new(vec![
        Entry::new("Hang door", "Line station"),
        Entry::new("Finished doors", "Drain"),
        Entry::new("Door store", "Buffer"),
        Entry::new("process_time", "Time"),
        Entry::shown("conveyors/Roller", "Roller", "conveyors"),
    ])
}

fn names(picking: &Picking) -> Vec<&str> {
    (0..picking.len()).map(|row| picking.row(row).unwrap().name.as_str()).collect()
}

#[test]
fn typing_narrows_to_the_names_that_hold_it_those_beginning_with_it_first() {
    let mut picking = Picking::open(list(), "");
    assert_eq!(picking.len(), 5, "the whole list");
    picking.narrow("door");
    assert_eq!(names(&picking), ["Door store", "Hang door", "Finished doors"]);
    picking.narrow("PROCESS t");
    assert_eq!(names(&picking), ["process_time"], "case aside, a space standing for _");
    picking.narrow("Drain");
    assert!(picking.is_empty(), "only the name is searched");
    picking.narrow("");
    assert_eq!(picking.len(), 5);
    assert_eq!(narrowed(&["Mill 12".into(), "Mill 1".into()], "mill 1"), [1, 0], "the name itself before those beginning with it");
}

#[test]
fn what_was_typed_is_found_in_the_name() {
    assert_eq!(matched("Hang door", "DO"), Some(5..7));
    assert_eq!(matched("Übergabe", "über"), Some(0..5), "in bytes, whatever the letters");
    assert_eq!(matched("process_time", "s t"), Some(6..9));
    assert_eq!(matched("Mill", "mills"), None);
    assert_eq!(matched("Mill", ""), Some(0..0));
}

#[test]
fn it_opens_on_what_is_chosen_and_the_arrows_stop_at_the_ends() {
    let mut picking = Picking::open(list(), "Door store");
    assert_eq!(picking.marked(), 2);
    picking.step(1);
    assert_eq!(picking.leave(Leaving::Enter), Left::Takes(3));
    picking.step(10);
    assert_eq!(picking.marked(), 4);
    picking.step(-10);
    assert_eq!(picking.marked(), 0);
    picking.narrow("door");
    assert_eq!(picking.marked(), 0, "the first of what is left");
    assert_eq!(picking.leave(Leaving::Enter), Left::Takes(2));
}

#[test]
fn only_a_name_in_the_list_is_taken() {
    let mut picking = Picking::open(list(), "Hang door");
    assert_eq!(picking.leave(Leaving::Tab), Left::Keeps, "tabbed through");
    assert_eq!(picking.leave(Leaving::Elsewhere), Left::Keeps);
    picking.narrow("fin");
    assert_eq!(picking.leave(Leaving::Tab), Left::Takes(1));
    assert_eq!(picking.leave(Leaving::Esc), Left::Keeps);
    assert_eq!(picking.leave(Leaving::Elsewhere), Left::Unknown("fin".into()), "a click elsewhere doesn't guess");
    picking.narrow("finished DOORS ");
    assert_eq!(picking.leave(Leaving::Elsewhere), Left::Takes(1));
    picking.narrow("lathe");
    assert_eq!(picking.leave(Leaving::Enter), Left::Unknown("lathe".into()));
    assert_eq!(picking.leave(Leaving::Tab), Left::Unknown("lathe".into()));
    assert_eq!(Picking::default().leave(Leaving::Enter), Left::Keeps, "an empty list");
}

#[test]
fn an_entry_can_show_as_another_name_than_it_gives() {
    assert_eq!(shown_as(&list(), "conveyors/Roller"), "Roller");
    assert_eq!(shown_as(&list(), "gone"), "gone");
}
