//! Reads drawings another library made (`files/make.py`), and files that are broken, never end or
//! are no DXF at all.

use crabsim_dxf::{read, read_contents, Contents, Layer, Picture, Reading, What};
use std::fmt::Write;
use std::sync::atomic::AtomicBool;

fn file(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/files/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn picture(name: &str) -> Picture {
    read(file(name).as_slice(), Reading::default()).unwrap()
}

fn layer<'a>(picture: &'a Picture, name: &str) -> &'a Layer {
    picture.layers.iter().find(|layer| layer.name == name).unwrap_or_else(|| panic!("no layer {name}"))
}

/// A drawing in words, with the entities given as pairs of a code and a value.
fn drawing(entities: &str) -> String {
    let mut text = String::from("0\nSECTION\n2\nENTITIES\n");
    for pair in entities.split_whitespace() {
        let (code, value) = pair.split_once('=').unwrap();
        writeln!(text, "{code}\n{value}").unwrap();
    }
    text + "0\nENDSEC\n0\nEOF\n"
}

fn read_words(entities: &str) -> Picture {
    read(drawing(entities).as_bytes(), Reading::default()).unwrap()
}

#[test]
fn a_hall_comes_with_its_unit_size_layers_and_colours() {
    let hall = picture("hall_r2018.dxf");
    assert_eq!(hall.unit, Some("mm"));
    let [wide, deep] = hall.bounds.unwrap().size();
    assert!((75_000.0..78_000.0).contains(&wide) && (55_000.0..60_000.0).contains(&deep), "{wide} x {deep}");
    let names: Vec<&str> = hall.layers.iter().map(|layer| layer.name.as_str()).collect();
    assert_eq!(names, ["Walls", "Grid", "Pillars", "Aisles", "Doors", "Rooms", "Dimensions", "Medien Überkopf", "Alt"]);
    assert_eq!(layer(&hall, "Grid").colour, [255, 0, 0]);
    assert_eq!(layer(&hall, "Walls").colour, [255, 255, 255], "black or white is white on the dark canvas");
    assert_eq!(hall.layers.iter().filter(|layer| layer.off).map(|layer| layer.name.as_str()).collect::<Vec<_>>(), ["Alt"]);
    assert_eq!(hall.not_drawn.iter().map(|(what, count)| (what.as_str(), *count)).collect::<Vec<_>>(), [("point", 1)]);
    assert!(!hall.broke_off && !hall.too_much);
}

#[test]
fn a_blocks_shapes_take_the_layer_and_colour_of_what_inserts_them() {
    let hall = picture("hall_r2018.dxf");
    let pillars = layer(&hall, "Pillars");
    assert_eq!(pillars.triangles.len() / 3, 2 * 15, "15 pillars of two triangles each");
    assert!(pillars.fills.iter().all(|corner| corner.colour == [0, 255, 255]));
    // The second door is mirrored: it reaches to the left of its hinge.
    let doors = layer(&hall, "Doors");
    let across = |from: f32, to: f32| doors.lines.iter().any(|corner| (from..to).contains(&(corner.at[0] + hall.origin[0] as f32)));
    assert!(across(19_000.0, 20_001.0) && across(51_999.0, 53_000.0));
}

/// What a layer holds, by kind, with its texts and the names of its blocks.
fn held(contents: &Contents, layer: &str) -> Vec<(What, Option<String>)> {
    let layer = contents.layers.iter().position(|there| there.name == layer).unwrap();
    let mut held: Vec<_> = contents.parts.iter().filter(|part| part.layer == layer).map(|part| (part.what, part.text.as_deref().map(str::to_string))).collect();
    held.sort();
    held
}

#[test]
fn what_layers_hold_is_kept_for_who_asks_and_the_picture_stays_the_same() {
    for name in ["hall_r2018.dxf", "hall_binary.dxf", "plant.dxf"] {
        let contents = read_contents(file(name).as_slice(), Reading::default()).unwrap();
        assert_eq!(contents.picture, picture(name), "{name}");
    }
    let hall = read_contents(file("hall_r2018.dxf").as_slice(), Reading::default()).unwrap();
    assert_eq!(held(&hall, "Aisles"), [(What::Polyline, None), (What::Hatch, None), (What::Hatch, None), (What::Text, Some("AISLE 4.0 m".to_string()))]);
    assert_eq!(held(&hall, "Rooms").into_iter().filter_map(|(_, text)| text).collect::<Vec<_>>(), ["M\u{fc}llraum \u{d8}500", "STORE racks and bins, 120 places"]);
    // A dimension is one thing, whatever the block that shows it holds.
    assert_eq!(held(&hall, "Dimensions").into_iter().map(|(what, _)| what).collect::<Vec<_>>(), [What::Dimension, What::Leader]);
    let walls = hall.parts.iter().find(|part| hall.layers[part.layer].name == "Walls").unwrap();
    assert_eq!((walls.wide, hall.points_of(walls).len()), (300.0, 5), "closed, along the middle of its width");
    // Pillars are a block's fills on the insert's layer, where they stand in the drawing.
    let pillars: Vec<_> = hall.parts.iter().filter(|part| hall.layers[part.layer].name == "Pillars" && part.what == What::Fill).collect();
    assert_eq!((pillars.len(), hall.points_of(pillars[0])[0]), (15, [11_750.0, 11_750.0]));
    assert_eq!(held(&hall, "Pillars").iter().filter(|(what, name)| *what == What::Block && name.as_deref() == Some("PILLAR")).count(), 15);
    assert!(hall.layers.iter().any(|layer| layer.name == "Alt" && layer.off));
}

/// A hall can be drawn as one large block, an external reference bound into the file.
#[test]
fn a_large_block_keeps_all_its_parts_where_the_picture_shows_it_whole() {
    let mut text = String::from("0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nHALL\n10\n0\n20\n0\n");
    const CIRCLES: usize = 40_000;
    for circle in 0..CIRCLES {
        write!(text, "0\nCIRCLE\n8\nBolts\n10\n{}\n20\n{}\n40\n5\n", circle % 200 * 100, circle / 200 * 100).unwrap();
    }
    text += "0\nENDBLK\n0\nENDSEC\n";
    text += &drawing("0=INSERT 8=0 2=HALL 10=0 20=0");
    let contents = read_contents(text.as_bytes(), Reading::default()).unwrap();
    assert!(!contents.picture.too_much);
    let circles: Vec<_> = contents.parts.iter().filter(|part| part.what == What::Circle).collect();
    assert_eq!((circles.len(), contents.points_of(circles[0]).len()), (CIRCLES, 13), "a small circle has few points");
}

#[test]
fn every_version_and_the_binary_form_give_the_same_drawing() {
    let hall = picture("hall_r2018.dxf");
    for name in ["hall_r2000.dxf", "hall_binary.dxf"] {
        let other = picture(name);
        assert_eq!((other.lines(), other.triangles()), (hall.lines(), hall.triangles()), "{name}");
        for (other_layer, layer) in other.layers.iter().zip(&hall.layers) {
            assert_eq!((&other_layer.name, other_layer.colour, other_layer.off), (&layer.name, layer.colour, layer.off), "{name}");
            // Versions round the last digit of a number differently, and R2000 has no own colours
            // beyond the 255 numbered ones.
            let same = other_layer.lines.iter().zip(&layer.lines).chain(other_layer.fills.iter().zip(&layer.fills)).all(|(a, b)| {
                (a.colour == b.colour || layer.name == "Rooms") && (a.at[0] - b.at[0]).abs() < 0.1 && (a.at[1] - b.at[1]).abs() < 0.1
            });
            assert!(same, "{name}: {}", layer.name);
        }
    }
    // The oldest version has fewer kinds, but the same walls, and names in an old code page.
    let old = picture("hall_r12.dxf");
    assert_eq!(layer(&old, "Pillars").triangles.len(), layer(&hall, "Pillars").triangles.len());
    assert!(old.layers.iter().any(|layer| layer.name == "Medien Überkopf"), "{:?}", old.layers.iter().map(|layer| &layer.name).collect::<Vec<_>>());
}

#[test]
fn a_site_plan_far_from_zero_keeps_its_precision() {
    let plan = picture("site_plan_without_unit.dxf");
    assert_eq!(plan.unit, None);
    assert!(plan.origin[0] > 3.4e9 && plan.origin[1] > 5.5e9, "{:?}", plan.origin);
    let (plan, hall) = (layer(&plan, "Pillars").clone(), layer(&picture("hall_r2018.dxf"), "Pillars").clone());
    // Without a unit curves are as fine as for millimetres, and a pillar stays 500 wide.
    let width = |layer: &Layer| (layer.fills[1].at[0] - layer.fills[0].at[0]).abs();
    assert!((width(&plan) - 500.0).abs() < 0.1 && (width(&hall) - 500.0).abs() < 0.1, "{} {}", width(&plan), width(&hall));
}

#[test]
fn a_forgotten_line_far_away_doesnt_make_the_drawing_small() {
    let mut words = String::new();
    for line in 0..200 {
        write!(words, " 0=LINE 8=A 10={} 20=5000000 11={} 21=5000100", 4_000_000 + line, 4_000_000 + line).unwrap();
    }
    let picture = read_words(&(words + " 0=LINE 8=A 10=0 20=0 11=1 21=1"));
    assert_eq!(picture.bounds.unwrap().size(), [199.0, 100.0]);
    assert!(picture.far_off);
}

#[test]
fn a_file_cut_short_anywhere_shows_what_was_read_or_says_why_not() {
    for name in ["hall_r2018.dxf", "hall_binary.dxf", "hall_r12.dxf"] {
        let whole = file(name);
        for cut in (0..40).map(|part| whole.len() * part / 40) {
            match read(&whole[..cut], Reading::default()) {
                Ok(picture) => assert!(picture.broke_off, "{name} cut at {cut}"),
                Err(why) => assert!(!why.is_empty() && !why.contains("panick"), "{name} cut at {cut}: {why}"),
            }
        }
    }
}

#[test]
fn a_file_with_wrong_bytes_never_panics() {
    // Bytes changed at places from a fixed sequence, so a failure comes again.
    let mut state = 7u64;
    let mut next = move || {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as usize
    };
    for name in ["hall_r2018.dxf", "hall_binary.dxf", "hall_r12.dxf"] {
        let whole = file(name);
        for _ in 0..60 {
            let mut broken = whole.clone();
            for _ in 0..200 {
                let at = next() % broken.len();
                broken[at] = b"0123456789-.e\n \xff\0"[next() % 17];
            }
            let _ = read_contents(broken.as_slice(), Reading::default());
        }
    }
}

#[test]
fn what_is_no_dxf_is_refused_in_words() {
    for (bytes, name) in [(&b""[..], "empty"), (b"AC1032\0\0\0\0binary", "a DWG"), (b"{\"version\": 5}", "JSON"), (&[0u8; 5000], "zeros"), (b"0\nEOF\n", "no sections")] {
        let why = read(bytes, Reading::default()).unwrap_err();
        assert!(why.contains("isn't a DXF"), "{name}: {why}");
    }
}

#[test]
fn numbers_no_drawing_has_are_left_out() {
    let picture = read_words("0=LINE 8=A 10=nan 20=inf 11=1e300 21=0 0=CIRCLE 8=A 10=0 20=0 40=1e300 0=ARC 8=A 10=0 20=0 40=5 50=1e300 51=nan 0=LINE 8=A 10=0 20=0 11=10 21=0");
    let bounds = picture.bounds.unwrap();
    assert!(bounds.size().iter().all(|size| size.is_finite() && *size < 1e13), "{bounds:?}");
    assert!(picture.layers.iter().flat_map(|layer| &layer.lines).all(|corner| corner.at.iter().all(|at| at.is_finite())));
}

/// Not every program writes its layers into the table.
#[test]
fn a_block_can_name_a_layer_no_table_has() {
    let blocks = "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nA\n10\n0\n20\n0\n0\nLINE\n8\nBolts\n10\n0\n20\n0\n11\n1\n21\n0\n0\nENDBLK\n0\nENDSEC\n";
    let text = blocks.to_string() + &drawing("0=INSERT 8=Walls 2=A 10=5 20=5");
    assert_eq!(layer(&read(text.as_bytes(), Reading::default()).unwrap(), "Bolts").lines.len(), 2);
}

#[test]
fn a_block_within_itself_ends() {
    let blocks = "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nA\n10\n0\n20\n0\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n1\n21\n0\n0\nINSERT\n2\nA\n10\n1\n20\n0\n0\nENDBLK\n0\nENDSEC\n";
    let text = blocks.to_string() + &drawing("0=INSERT 8=Walls 2=A 10=5 20=5");
    let picture = read(text.as_bytes(), Reading::default()).unwrap();
    assert_eq!(picture.lines(), 1);
}

/// Thirty blocks of ten copies of the one before come to 10^30 lines.
#[test]
fn blocks_that_multiply_stop_at_what_can_be_drawn() {
    let mut text = String::from("0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nB0\n10\n0\n20\n0\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n1\n21\n0\n0\nENDBLK\n");
    for block in 1..30 {
        write!(text, "0\nBLOCK\n2\nB{block}\n10\n0\n20\n0\n").unwrap();
        for copy in 0..10 {
            write!(text, "0\nINSERT\n2\nB{}\n10\n{copy}\n20\n{block}\n", block - 1).unwrap();
        }
        text += "0\nENDBLK\n";
    }
    text += "0\nENDSEC\n";
    text += &drawing("0=INSERT 8=Walls 2=B29 10=0 20=0");
    let picture = read(text.as_bytes(), Reading::default()).unwrap();
    assert!(picture.too_much && picture.lines() <= 3_100_000, "{}", picture.lines());
    let contents = read_contents(text.as_bytes(), Reading::default()).unwrap();
    assert!(contents.picture.too_much && contents.parts.len() <= 5_000_000, "{}", contents.parts.len());
}

#[test]
fn reading_stops_when_told_to() {
    let mut words = String::new();
    for line in 0..5_000 {
        write!(words, " 0=LINE 8=A 10={line} 20=0 11={line} 21=9").unwrap();
    }
    let stop = AtomicBool::new(true);
    assert!(read(drawing(&words).as_bytes(), Reading { cancel: Some(&stop), ..Reading::default() }).is_err());
}

#[test]
fn a_curve_is_as_fine_as_its_unit_needs() {
    let circle = drawing("0=CIRCLE 8=A 10=0 20=0 40=5");
    let lines = |metres| read(circle.as_bytes(), Reading { metres: Some(metres), ..Reading::default() }).unwrap().lines();
    assert!(lines(1.0) > 2 * lines(0.001), "a circle of 5 m needs more pieces than one of 5 mm");
}
