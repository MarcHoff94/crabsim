//! Finding a layout's hall in one of its drawings, through the workspace as the window asks (ADR
//! 0046, spec issue 416, L11): ticking layers, what the canvas shows meanwhile, taking what was
//! found, and what changes beside it. The drawings are the reader's own test files.

#[path = "common/desk.rs"]
mod desk;

use crabsim_model::hall::PillarPlace;
use crabsim_model::layout::Point as PlanPoint;
use crabsim_model::Hall;
use crabsim_window::finding::{words, Shows};
use crabsim_window::hall::{self, Item};
use crabsim_window::layouts::{Layouts, Moving};
use crabsim_window::view::Point;
use desk::Desk;
use std::fmt::Write;
use std::path::PathBuf;
use std::time::Duration;

const FILE: &str = "hall_r2018.dxf";

fn dxf(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../dxf/tests/files").join(name)
}

/// A desk whose model stands in a layout with this drawing, the hall being looked for in it.
fn finding_in(name: &str, path: &std::path::Path) -> Desk {
    let mut desk = Desk::new(name);
    desk.add(path);
    let file = desk.drawing().file;
    assert_eq!(desk.layouts.drawings_to_find_in(), [&file]);
    desk.layouts.begin_finding(&file);
    desk
}

fn tick(desk: &mut Desk, ticked: &[(&str, Shows)]) {
    for (layer, shows) in ticked {
        desk.layouts.tick_layer(layer, *shows, true);
    }
    desk.until("the hall is found", |layouts| layouts.finding().unwrap().looking().is_none());
}

fn on_canvas(layouts: &Layouts) -> Hall {
    layouts.hall_on_canvas().unwrap().0.clone()
}

fn saved(desk: &Desk) -> Hall {
    let name = desk.layouts.selected().unwrap();
    crabsim_model::load_layout(&crabsim_catalogue::for_tests::read_in(&desk.folder, &format!("layouts/{name}.json"))).unwrap().hall
}

fn said(hall: &Hall) -> Vec<String> {
    words(hall).into_iter().map(|(_, words)| words).collect()
}

#[test]
fn a_hall_is_found_in_the_layers_ticked_and_saved_only_once_it_is_used() {
    let mut desk = finding_in("find", &dxf(FILE));
    desk.until("what the layers hold", |layouts| layouts.finding().unwrap().holds("Pillars").is_some());
    let finding = desk.layouts.finding().unwrap();
    assert_eq!(finding.holds("Pillars").unwrap().short, "15 of 0.5 \u{d7} 0.5 m");
    assert!(finding.found().is_none() && !finding.can_be_used());

    tick(&mut desk, &[("Walls", Shows::Walls), ("Pillars", Shows::Pillars), ("Aisles", Shows::KeepClear)]);
    let finding = desk.layouts.finding().unwrap();
    assert_eq!(said(&finding.found().unwrap().unwrap().hall), ["Outline of 72 \u{d7} 48 m", "15 pillars of 0.5 \u{d7} 0.5 m", "1 area kept clear: AISLE 4.0 m"]);
    assert!(finding.can_be_used());
    // The canvas shows it as it would be, and nothing is changed.
    let shown = on_canvas(&desk.layouts);
    assert_eq!((shown.outline.len(), shown.pillars.len(), shown.keep_clear.len()), (4, 1, 1));
    assert!(desk.layouts.hall().unwrap().0.is_empty() && saved(&desk).is_empty());

    // Unticked, its part is gone again.
    desk.layouts.tick_layer("Aisles", Shows::KeepClear, false);
    assert!(!desk.layouts.finding().unwrap().can_be_used(), "what shows is still that of the layers before");
    tick(&mut desk, &[]);
    assert!(on_canvas(&desk.layouts).keep_clear.is_empty());

    let change = desk.layouts.use_found().unwrap();
    assert!(desk.layouts.finding().is_none());
    desk.make(change).unwrap();
    assert_eq!(saved(&desk), Hall { keep_clear: Vec::new(), ..shown });
    // One change, which undo takes back.
    let undo = desk.layouts.step(true, 1).unwrap();
    desk.make(undo).unwrap();
    assert!(saved(&desk).is_empty());
    assert!(desk.longest < Duration::from_millis(200), "no frame waits for the drawing: {:?}", desk.longest);
}

#[test]
fn what_the_hall_has_already_stays_unless_that_part_is_found() {
    let mut desk = finding_in("find-beside", &dxf(FILE));
    desk.layouts.stop_finding();
    let change = desk.layouts.add_to_hall(|hall| {
        hall.clearance = 0.5;
        hall.keep_clear.push(hall::new_area(hall, PlanPoint { x: 10.0, y: 10.0 }));
        Item::Area(0)
    });
    desk.make(change.unwrap()).unwrap();
    desk.layouts.begin_finding(FILE);
    assert_eq!(desk.layouts.chosen(), None);
    assert!(!desk.layouts.hall_is_held());

    tick(&mut desk, &[("Pillars", Shows::Pillars)]);
    let there = desk.layouts.hall().unwrap().0.clone();
    assert_eq!(desk.layouts.finding().unwrap().replaces(&there), (vec![], false));
    assert_eq!(on_canvas(&desk.layouts).keep_clear.len(), 1);

    tick(&mut desk, &[("Aisles", Shows::KeepClear)]);
    assert_eq!(desk.layouts.finding().unwrap().replaces(&there), (vec!["1 area".to_string()], true));
    assert_eq!(on_canvas(&desk.layouts).keep_clear.iter().map(|area| area.name.as_str()).collect::<Vec<_>>(), ["AISLE 4.0 m"]);
    desk.layouts.keep_beside_found(true);
    assert_eq!(desk.layouts.finding().unwrap().replaces(&there), (vec![], true));
    let change = desk.layouts.use_found().unwrap();
    desk.make(change).unwrap();
    let hall = saved(&desk);
    assert_eq!(hall.keep_clear.iter().map(|area| area.name.as_str()).collect::<Vec<_>>(), ["Area 1", "AISLE 4.0 m"]);
    assert_eq!(hall.clearance, 0.5);
}

#[test]
fn a_layer_pointed_at_shows_alone() {
    let mut desk = finding_in("find-pointing", &dxf(FILE));
    let shown = |layouts: &Layouts| {
        let drawing = &layouts.on_canvas()[0];
        drawing.ready.contents.layers.iter().zip(&drawing.layers).filter(|(_, on)| **on).map(|(layer, _)| layer.name.clone()).collect::<Vec<_>>()
    };
    let before = shown(&desk.layouts);
    assert!(before.len() > 1);
    // One the drawing has switched off, too.
    desk.layouts.point_at_layer(Some("Alt"));
    assert_eq!(shown(&desk.layouts), ["Alt"]);
    desk.layouts.point_at_layer(None);
    assert_eq!(shown(&desk.layouts), before);
    desk.layouts.point_at_layer(Some("Walls"));
    desk.layouts.stop_finding();
    assert_eq!(shown(&desk.layouts), before);
    assert_eq!(desk.drawing().layers_off, ["Alt"]);
    desk.frame();
}

#[test]
fn what_was_found_follows_the_drawing() {
    let mut desk = finding_in("find-follows", &dxf(FILE));
    tick(&mut desk, &[("Walls", Shows::Walls), ("Pillars", Shows::Pillars)]);
    // Moved in its layout: found again once that is saved, where it lies now.
    desk.layouts.move_on_canvas(Some(Moving::Drawing(FILE.to_string())));
    desk.layouts.move_by(Point { x: 5.0, y: 0.0 });
    let change = desk.layouts.save().unwrap();
    desk.make(change).unwrap();
    desk.until("found again", |layouts| layouts.finding().unwrap().looking().is_none() && on_canvas(layouts).outline.first().is_some_and(|corner| corner.x == 5.0));
    assert!(matches!(on_canvas(&desk.layouts).pillars[0].place, PillarPlace::Grid { from: PlanPoint { x: 17.0, y: 12.0 }, .. }));

    // A newer version of the file, without the layers ticked.
    crabsim_catalogue::for_tests::put_in(&desk.folder, &format!("layouts/drawings/{FILE}"), std::fs::read(dxf("plant.dxf")).unwrap());
    desk.until("read again", |layouts| layouts.layers_to_find_in().is_some_and(|ready| ready.is_ok_and(|ready| ready.contents.layers.iter().any(|layer| layer.name == "A-WALL"))));
    desk.until("nothing is ticked", |layouts| layouts.finding().unwrap().nothing_ticked());
    assert!(on_canvas(&desk.layouts).is_empty());
    tick(&mut desk, &[("A-WALL", Shows::Walls), ("A-COLS", Shows::Pillars)]);
    let found = desk.layouts.finding().unwrap().found().unwrap().unwrap().clone();
    assert_eq!(said(&found.hall), ["Outline of 60 \u{d7} 48 m, 6 corners", "13 pillars: 9 of 0.4 \u{d7} 0.4 m, 2 of 0.5 \u{d7} 0.5 m, 1 of 0.4 \u{d7} 0.6 m, and other sizes"]);
    assert!(found.notes.iter().any(|note| note.starts_with("Pillars: 1 shape on `A-COLS` left out")), "{:?}", found.notes);

    // Taken out of the layout, there is nothing to find a hall in.
    let change = desk.layouts.remove_drawing(FILE).unwrap();
    desk.make(change).unwrap();
    desk.frame();
    assert!(desk.layouts.finding().is_none());
}

#[test]
fn finding_ends_with_the_layout_it_is_in() {
    let mut desk = finding_in("find-ends", &dxf(FILE));
    tick(&mut desk, &[("Walls", Shows::Walls)]);
    desk.workspace.use_layout(None, false).unwrap();
    desk.until("the model stands in none", |layouts| layouts.selected().is_none());
    assert!(desk.layouts.finding().is_none());
    assert!(desk.layouts.use_found().is_none());
}

/// 100,000 lines, and 10,000 pillars that stand anywhere: each a frame could wait for.
#[test]
fn no_frame_waits_for_a_very_large_drawing() {
    let mut text = String::from("0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n6\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n");
    for n in 0..100_000 {
        let (x, y) = (f64::from(n % 500) * 2.0, f64::from(n / 500) * 3.0);
        write!(text, "0\nLINE\n8\nL{}\n10\n{x}\n20\n{y}\n11\n{}\n21\n{}\n", n % 40, x + 1.5, y + 0.7).unwrap();
    }
    for n in 0..10_000i64 {
        let (x, y) = ((n % 100) as f64 * 10.0 + (n * n * 7 % 997) as f64 * 0.005, (n / 100) as f64 * 6.0 + (n * n * 11 % 991) as f64 * 0.005);
        write!(text, "0\nCIRCLE\n8\nPillars\n10\n{x}\n20\n{y}\n40\n0.2\n").unwrap();
    }
    text += "0\nLWPOLYLINE\n8\nWalls\n90\n4\n70\n1\n10\n-1\n20\n-1\n10\n1001\n20\n-1\n10\n1001\n20\n602\n10\n-1\n20\n602\n0\nENDSEC\n0\nEOF\n";
    let folder = std::env::temp_dir().join(format!("crabsim-ui-find-large-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("large.dxf"), text).unwrap();
    let mut desk = finding_in("find-large", &folder.join("large.dxf"));
    desk.longest = Duration::ZERO;
    let from = std::time::Instant::now();
    desk.until("what the layers hold", |layouts| layouts.finding().unwrap().holds("Pillars").is_some());
    let held = from.elapsed();
    let from = std::time::Instant::now();
    tick(&mut desk, &[("Walls", Shows::Walls), ("Pillars", Shows::Pillars), ("L1", Shows::Walls)]);
    let found = from.elapsed();
    let pillars: usize = on_canvas(&desk.layouts).pillars.iter().map(hall::count).sum();
    assert_eq!(pillars, 10_000);
    let from = std::time::Instant::now();
    let change = desk.layouts.use_found().unwrap();
    let used = from.elapsed();
    println!("the layers told after {held:.0?}, the hall found after {found:.0?}, the longest frame meanwhile {:.1?}, taking {pillars} pillars {used:.1?}", desk.longest);
    if !cfg!(debug_assertions) {
        assert!(desk.longest < Duration::from_millis(50), "{:?}", desk.longest);
        assert!(used < Duration::from_millis(50), "{used:?}");
    }
    desk.make(change).unwrap();
    let _ = std::fs::remove_dir_all(&folder);
}
