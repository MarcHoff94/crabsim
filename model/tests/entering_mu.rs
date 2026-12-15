//! Lines about each MU entering an object (spec issue 172's PR 3, ADR 0030): `Weld 1.entering_mu.
//! class = Frame`, with no scope word, read and written canonical, with errors at their character;
//! and today's forms, `class` and `step` with `always` and `in` or `not in`, and `lead_time_s
//! always`, still read and written in the new one, in a line and in a model file.

use crabsim_model::expect::Check;
use crabsim_model::load;
use serde_json::json;

fn canonical(typed: &str) -> String {
    Check::parse(typed).unwrap_or_else(|error| panic!("{typed}: {error}")).text()
}

#[test]
fn a_line_about_each_entering_mu_reads_and_writes_in_its_own_form() {
    for (typed, written) in [
        ("Weld 1.entering_mu.class = Frame", "Weld 1.entering_mu.class = Frame"),
        ("Weld 1.entering_mu.orientation = lengthwise", "Weld 1.entering_mu.orientation = lengthwise"),
        ("every Welding.entering_mu.orientation  !=  crosswise", "every Welding.entering_mu.orientation != crosswise"),
        ("Mill.entering_mu.class != Frame", "Mill.entering_mu.class != Frame"),
        ("Press.entering_mu.class in Frame,Door", "Press.entering_mu.class in Frame, Door"),
        ("Press.entering_mu.class not in  Frame, Door", "Press.entering_mu.class not in Frame, Door"),
        ("Weld 1.entering_mu.step = Welding", "Weld 1.entering_mu.step = Welding"),
        ("every Welding.entering_mu.step in Welding, Shipping", "every Welding.entering_mu.step in Welding, Shipping"),
        ("Shipping.entering_mu.lead_time_s <= 1h", "Shipping.entering_mu.lead_time_s <= 1h"),
        ("Shipping.entering_mu.lead_time_s <= 3600", "Shipping.entering_mu.lead_time_s <= 3600s"),
        ("Shipping.entering_mu.lead_time_s <= 2d 06:00:00", "Shipping.entering_mu.lead_time_s <= 2d 06:00:00"),
        ("every Drain.entering_mu.lead_time_s <= 60min", "every Drain.entering_mu.lead_time_s <= 60min"),
        ("Shipping.entering_mu.lead_time_s >= 30s", "Shipping.entering_mu.lead_time_s >= 30s"),
        ("model.entering_mu.lead_time_s < 2h", "model.entering_mu.lead_time_s < 2h"),
        // One name is written with `=` or `!=`, several with `in` or `not in`.
        ("Weld 1.entering_mu.class in Frame", "Weld 1.entering_mu.class = Frame"),
        ("Weld 1.entering_mu.class not in Frame", "Weld 1.entering_mu.class != Frame"),
    ] {
        assert_eq!(canonical(typed), written, "{typed}");
        assert_eq!(Check::parse(written).unwrap(), Check::parse(typed).unwrap(), "{written}");
    }
}

#[test]
fn todays_forms_are_read_and_written_in_the_new_one() {
    for (today, written) in [
        ("Weld 1.class always in Frame", "Weld 1.entering_mu.class = Frame"),
        ("Mill.class always not in Frame", "Mill.entering_mu.class != Frame"),
        ("Press.class always in Frame,Door", "Press.entering_mu.class in Frame, Door"),
        ("every Welding.class always not in  Tote, Crate", "every Welding.entering_mu.class not in Tote, Crate"),
        ("Mill.step always in Welding, Deburr", "Mill.entering_mu.step in Welding, Deburr"),
        ("Drain.lead_time_s always <= 90s", "Drain.entering_mu.lead_time_s <= 90s"),
        ("every Drain.lead_time_s always < 1h", "every Drain.entering_mu.lead_time_s < 1h"),
        ("model.lead_time_s always <= 2h", "model.entering_mu.lead_time_s <= 2h"),
    ] {
        assert_eq!(canonical(today), written, "{today}");
        // Both mean the same check, so a run judges them alike.
        assert_eq!(Check::parse(written).unwrap(), Check::parse(today).unwrap(), "{today}");
    }
    // What isn't about entering MUs stays as it was.
    for kept in ["Buffer.mus always <= 20", "every Press.working_share since start >= 60%", "Press.state now = busy"] {
        assert_eq!(canonical(kept), kept);
    }
}

#[test]
fn a_line_about_each_entering_mu_that_does_not_parse_says_at_which_character() {
    for (typed, at, part) in [
        // Counting characters from 1: `Weld 1.entering_mu.` is 19 of them.
        ("Weld 1.entering_mu.col-our = Frame", 20, "class, step, orientation, lead_time_s, load[.<MU class>] or one of its attributes"),
        ("Weld 1.entering_mu.mean_mus <= 3", 20, "class, step, orientation, lead_time_s, load[.<MU class>] or one of its attributes"),
        ("Weld 1.entering_mu.next_destination = Welding", 20, "class, step, orientation, lead_time_s, load[.<MU class>] or one of its attributes"),
        ("Weld 1.entering_mu. = Frame", 20, "class, step, orientation, lead_time_s, load[.<MU class>] or one of its attributes"),
        ("Weld 1.entering_mu.orientation = sideways", 34, "`lengthwise` or `crosswise`"),
        ("Weld 1.entering_mu.orientation in lengthwise", 32, "`=` or `!=`"),
        ("Weld 1.entering_mu.class always = Frame", 26, "no scope"),
        ("Weld 1.entering_mu.class since start = Frame", 26, "no scope"),
        ("Weld 1.entering_mu.class >= Frame", 26, "`=` or `!=` for one name"),
        ("Weld 1.entering_mu.class = Frame, Door", 28, "for several, write `in`"),
        ("Weld 1.entering_mu.class != Frame, Door", 29, "for several, write `not in`"),
        ("Weld 1.entering_mu.class in Frame,", 29, "separated by commas"),
        ("Weld 1.entering_mu.class", 25, "ends before its comparison"),
        ("Weld 1.entering_mu.class = ", 28, "ends before its value"),
        ("Shipping.entering_mu.lead_time_s = 1h", 34, "<=, <, >= or >"),
        ("Shipping.entering_mu.lead_time_s <= 1h ± 1s", 40, "no tolerance"),
        ("Shipping.entering_mu.lead_time_s <= soon", 37, "a time is written such as `300s`"),
        ("Shipping.entering_mu.lead_time_s in Frame", 34, "<=, <, >= or >"),
        (".entering_mu.class = Frame", 1, "names no instance, class or model"),
        ("model.entering_mu.class = Frame", 1, "the model has no `class`"),
        ("mean Drain.entering_mu.lead_time_s <= 1h", 1, "write `every`"),
    ] {
        let error = Check::parse(typed).expect_err(typed);
        assert_eq!(error.at, at, "{typed}: {error}");
        assert!(error.message.contains(part), "{typed}: {error}");
    }
}

#[test]
fn a_refused_line_in_todays_form_points_at_the_new_one() {
    for typed in ["Mill.class always = Frame", "Mill.step since start in Welding", "Mill.mus always in Frame"] {
        let error = Check::parse(typed).expect_err(typed);
        assert!(error.message.contains("entering_mu"), "{typed}: {error}");
    }
}

#[test]
fn a_model_file_in_todays_form_is_saved_in_the_new_one() {
    let file = json!({
        "format_version": 3,
        "classes": [{ "name": "Frame", "parent": "MU" }],
        "instances": [
            { "name": "Frames", "class": "Source", "attributes": { "interval": "100", "mu_class": "Frame" } },
            { "name": "Mill", "class": "Station", "attributes": { "process_time": "20" } },
            { "name": "Shipping", "class": "Drain" }
        ],
        "connections": [
            { "from": "Frames", "to": "Mill", "exit": 1, "entrance": 1 },
            { "from": "Mill", "to": "Shipping", "exit": 1, "entrance": 1 }
        ],
        "requests": [{ "id": "r1", "reason": "only frames", "agent": "claude-code", "drafts": [{ "id": "lead", "text": "Shipping.lead_time_s always <= 1h" }] }],
        "expectations": [{ "id": "frames", "text": "Mill.class always in Frame" }]
    });
    let model = load(&file.to_string()).unwrap();
    let saved = model.save();
    assert!(saved.contains("Mill.entering_mu.class = Frame"), "{saved}");
    assert!(saved.contains("Shipping.entering_mu.lead_time_s <= 1h"), "{saved}");
    assert!(!saved.contains("always"), "{saved}");
    // Saved, it reads back the same, with nothing wrong in it: `load` refuses a model with problems.
    assert_eq!(load(&saved).unwrap(), model);
}
