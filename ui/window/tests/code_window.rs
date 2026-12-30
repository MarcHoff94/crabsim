//! The code window's logic (spec issue 339, F2): lines, folds, go to line, build problems at their
//! lines, the editor command and the listing, without a window.

use crabsim_window::code_window::{code_contrast, contrast, readable, editor_command, folds, line_ranges, parse_line, path_in, plain_path, read_editor, sections_by_line, write_editor, Built, CodeKey, CodeWindow, CodeWindows, Fold, Language, Listed};
use serde_json::json;
use std::path::Path;

const LIB: &str = r##"use crabsim_guest::*;
use std::collections::HashMap;

/// Pairs each seat with its frame.
/// The first that waits goes first.
/// Nothing is kept between runs.
#[hook]
pub fn marry(mu: &Mu, wait: f64) -> Decision {
    let close = '}';
    let text = "a { brace } in a string";
    let raw = r#"{ and "quotes" }"#;
    if wait > 1.0 {
        Decision::Wait
    } else {
        call(
            mu,
            [1, 2],
        )
    }
}

fn lifetimes<'a>(x: &'a str) -> &'a str {
    /* a { brace
       in a comment } */
    x
}
"##;

fn key(file: &str) -> CodeKey {
    CodeKey { module: "seat_marriage".into(), own: true, version: None, file: file.into() }
}

fn lines(text: &str) -> Vec<&str> {
    line_ranges(text).into_iter().map(|range| &text[range]).collect()
}

#[test]
fn a_rust_file_folds_at_its_brackets_comments_and_uses_not_inside_strings_or_comments() {
    let found = folds(&lines(LIB), Language::Rust);
    // The uses, the doc comment, the function body, the if, the else, the call's arguments, the
    // second function. The string's, the character's and the comment's braces open nothing.
    assert_eq!(
        found,
        vec![
            Fold { first: 0, last: 1 },
            Fold { first: 3, last: 5 },
            Fold { first: 7, last: 19 },
            Fold { first: 11, last: 13 },
            Fold { first: 13, last: 18 },
            Fold { first: 14, last: 17 },
            Fold { first: 21, last: 25 },
        ]
    );
}

#[test]
fn a_toml_file_folds_each_table() {
    let text = "[package]\nname = \"a\"\nversion = \"0.1.0\"\n\n[dependencies]\ncrabsim-guest = \"1\"\n";
    assert_eq!(folds(&lines(text), Language::Toml), vec![Fold { first: 0, last: 2 }, Fold { first: 4, last: 5 }]);
    assert_eq!(Language::of("Cargo.toml"), Language::Toml);
    assert_eq!(Language::of("src/lib.rs"), Language::Rust);
    assert_eq!(Language::of("README.md"), Language::Plain);
}

#[test]
fn lines_are_counted_as_an_editor_counts_them() {
    assert_eq!(line_ranges("a\nb\n"), vec![0..1, 2..3]);
    assert_eq!(line_ranges("a\r\nb"), vec![0..1, 3..4]);
    assert_eq!(line_ranges(""), vec![0..0]);
}

#[test]
fn folding_hides_the_lines_after_the_first_and_going_to_a_hidden_line_unfolds_it() {
    let mut window = CodeWindow::new(key("src/lib.rs"), 1, Ok(LIB.to_string()));
    assert_eq!(window.rows().len(), window.line_count());
    window.toggle(7);
    let rows = window.rows();
    assert!(rows.contains(&7) && !rows.contains(&8) && !rows.contains(&19) && rows.contains(&20));
    window.go_to = "16".into();
    assert_eq!(window.go_to_typed(), Ok(16), "line 16, from 1");
    assert!(!window.is_folded(7), "going to line 16 unfolds the function around it");
    assert_eq!((window.marked, window.scroll_to), (Some(15), Some(15)));
    window.go_to = "99".into();
    assert!(window.go_to_typed().is_err());
    window.fold_all();
    assert_eq!(window.rows(), vec![0, 2, 3, 6, 7, 20, 21]);
    window.unfold_all();
    assert_eq!(window.rows().len(), window.line_count());
}

#[test]
fn reading_the_file_again_keeps_the_folds_still_there() {
    let mut window = CodeWindow::new(key("src/lib.rs"), 1, Ok(LIB.to_string()));
    window.toggle(21);
    // A line added at the top moves the second function down one.
    window.read(Ok(format!("// changed by an agent\n{LIB}")));
    assert!(window.is_folded(22) && !window.is_folded(21));
    window.read(Err("it was taken away".into()));
    assert_eq!(window.unread.as_deref(), Some("it was taken away"));
    assert_eq!(window.line_count(), 27, "the text read last stays");
}

#[test]
fn a_line_is_typed_as_a_number_or_a_number_and_column() {
    assert_eq!(parse_line("42", 50), Ok((42, None)));
    assert_eq!(parse_line(" 42:7 ", 50), Ok((42, Some(7))));
    assert!(parse_line("0", 50).is_err());
    assert!(parse_line("51", 50).is_err());
    assert!(parse_line("forty", 50).is_err());
    assert!(parse_line("4:x", 50).is_err());
}

#[test]
fn the_highlighters_sections_are_split_at_the_line_endings() {
    let text = "fn a() {\n    x\n}\n";
    // A keyword, a section over the line ending, and the rest.
    let sections = vec![0..2, 2..13, 13..17];
    let by_line = sections_by_line(text, &sections);
    assert_eq!(by_line.len(), 3);
    assert_eq!(by_line[0], vec![(0..2, 0), (2..8, 1)]);
    assert_eq!(by_line[1], vec![(0..4, 1), (4..5, 2)]);
    assert_eq!(by_line[2], vec![(0..1, 2)]);
}

#[test]
fn a_build_gives_its_problems_at_their_files_and_lines() {
    let answer = json!({
        "module": "seat_marriage", "built": false,
        "problems": [
            { "level": "error", "file": "src/lib.rs", "line": 12, "column": 5, "message": "cannot find value `y`" },
            { "level": "warning", "file": "src\\other.rs", "line": 3, "message": "unused variable" },
            { "level": "error", "message": "aborting due to 1 previous error" },
        ],
    });
    let built = Built::from_answer(&answer);
    assert_eq!(built.words(), "Didn't build: 2 errors, 1 warning");
    let here: Vec<_> = built.problems_in("src/lib.rs").collect();
    assert_eq!(here.len(), 1);
    assert_eq!(here[0].words(), "src/lib.rs:12: error: cannot find value `y`");
    assert_eq!(built.problems_in("src/other.rs").count(), 1, "Windows' backslashes read as /");
    let built = Built::from_answer(&json!({ "built": true, "functions": ["m.a(x: f64)", "m.b()"] }));
    assert_eq!(built.words(), "Built: 2 functions");
}

#[test]
fn the_editor_command_puts_in_the_file_and_line() {
    let file = Path::new("/models/code/models/line/m/src/lib.rs");
    let (program, words) = editor_command(Some("code -g {file}:{line}"), file, 12).unwrap();
    assert_eq!(program, "code");
    assert_eq!(words, vec!["-g".to_string(), "/models/code/models/line/m/src/lib.rs:12".to_string()]);
    let (program, words) = editor_command(Some("\"C:/Program Files/Notepad++/notepad++.exe\" -n{line}"), file, 3).unwrap();
    assert_eq!(program, "C:/Program Files/Notepad++/notepad++.exe");
    assert_eq!(words, vec!["-n3".to_string(), file.display().to_string()], "the file goes last when the command doesn't name it");
    assert!(editor_command(Some("\"code"), file, 1).is_err());
    let (program, words) = editor_command(None, file, 1).unwrap();
    assert!(!program.is_empty() && words.last().is_some_and(|last| last.ends_with("lib.rs")), "without one, the system's program opens it");
    assert_eq!(editor_command(Some("   "), file, 1).unwrap().0, program);
}

#[test]
fn the_editor_command_is_kept_in_window_json_beside_the_rest() {
    let folder = std::env::temp_dir().join(format!("crabsim-editor-{}", std::process::id()));
    let file = folder.join("window.json");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(&file, r#"{ "theme": "light" }"#).unwrap();
    assert_eq!(read_editor(&file), None);
    write_editor(&file, Some("code -g {file}:{line}")).unwrap();
    assert_eq!(read_editor(&file).as_deref(), Some("code -g {file}:{line}"));
    let whole: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(whole["theme"], "light");
    write_editor(&file, None).unwrap();
    assert_eq!(read_editor(&file), None);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn the_listing_names_each_modules_files_lib_rs_first_and_where_they_are() {
    let answer = json!({ "modules": [
        { "module": "seat_marriage", "own": true, "functions": [], "sources": ["Cargo.toml", "src/a.rs", "src/lib.rs"] },
        { "module": "routing", "functions": [], "sources": ["src/lib.rs"] },
        { "module": "sorting", "version": 2, "functions": [], "sources": ["src/lib.rs"], "problem": "not built yet" },
    ]});
    let listed = Listed::from_answer(&answer);
    assert_eq!(listed[0].files(), vec!["src/lib.rs", "src/a.rs", "Cargo.toml"]);
    assert_eq!(listed.iter().map(|module| (module.module.as_str(), module.own, module.version)).collect::<Vec<_>>(), vec![("seat_marriage", true, None), ("routing", false, None), ("sorting", false, Some(2))]);
    let own = listed[0].key("src/lib.rs");
    assert_eq!(own.relative_path(Some("plant/line.json")).as_deref(), Some("code/models/plant/line/seat_marriage/src/lib.rs"));
    assert_eq!(own.relative_path(None), None);
    assert_eq!(listed[1].key("src/lib.rs").relative_path(None).as_deref(), Some("code/routing/src/lib.rs"));
    assert_eq!(listed[2].key("src/lib.rs").relative_path(None).as_deref(), Some("code/lib/sorting/v2/src/lib.rs"));
    // A library a model uses has its code in the models folder's copy of it.
    let root = std::env::temp_dir().join(format!("crabsim-ui-library-code-{}", std::process::id()));
    let version = root.join("libraries/sorting/v2");
    std::fs::create_dir_all(&version).unwrap();
    let sorting = listed[2].key("src/lib.rs");
    assert_eq!(path_in(&(&root).into(), &sorting, None).as_deref(), Some("code/lib/sorting/v2/src/lib.rs"), "a code library of phase 4 until it is read in");
    std::fs::write(version.join("library.json"), "{}").unwrap();
    assert_eq!(path_in(&(&root).into(), &sorting, None).as_deref(), Some("libraries/sorting/v2/sorting/src/lib.rs"));
    std::fs::remove_dir_all(&root).unwrap();
    assert!(own.buildable() && !listed[1].key("src/lib.rs").buildable());
    assert_eq!((own.name(), own.place().as_str()), ("lib.rs", "seat_marriage/src/lib.rs"));
}

#[test]
fn opening_an_open_file_brings_its_window_forward_without_reading_it_again() {
    let mut windows = CodeWindows::default();
    windows.open(key("src/lib.rs"), || Ok("fn a() {}\n".into()));
    windows.open(key("Cargo.toml"), || Ok("[package]\n".into()));
    let _ = windows.take_raise();
    windows.open(key("src/lib.rs"), || panic!("an open file isn't read again on opening"));
    assert_eq!(windows.take_raise(), Some(key("src/lib.rs")));
    assert_eq!(windows.take_raise(), None);
    assert_eq!(windows.keys(), vec![key("src/lib.rs"), key("Cargo.toml")]);
    windows.close(&key("src/lib.rs"));
    windows.retain(|key| !key.own);
    assert!(windows.is_empty());
}

mod through_the_catalogue {
    use crabsim_catalogue::{for_tests, Catalogue, Source};
    use crabsim_window::code_window::CodeKey;
    use crabsim_window::workspace::Workspace;
    use serde_json::json;
    use std::path::PathBuf;

    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// `line.json` with a module of its own, `marry`, as sources not built yet, and the example
    /// module shared in `code/`.
    fn folder(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("crabsim-ui-code-window-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        for_tests::put_in(&path, "code/routing.wasm", std::fs::read(crabsim_code::testing::routing()).unwrap());
        for_tests::put_in(&path, "code/models/line/marry/Cargo.toml", "[package]\nname = \"marry\"\n");
        // Longer than the 64 KB get_code gives at once.
        let long: String = (1..=3_000).map(|line| format!("// line {line} of a long file, written to be longer than one reading\n")).collect();
        for_tests::put_in(&path, "code/models/line/marry/src/lib.rs", &long);
        let user = Catalogue::open(for_tests::settings(&path, Source::Cli)).unwrap();
        let model = r#"{"format_version":3,"instances":[{"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},{"name":"Out","class":"Drain","position":{"x":5,"y":0}}],"connections":[{"from":"In","to":"Out","exit":1,"entrance":1}]}"#;
        user.call("write_model", json!({ "path": "line.json", "text": model })).unwrap();
        Folder(path)
    }

    #[test]
    fn the_window_lists_the_models_own_code_first_and_reads_a_whole_file_past_one_reading() {
        let folder = folder("listing");
        let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
        assert!(workspace.open_model("line.json"), "{:?}", workspace.take_unread());
        assert_eq!(workspace.flaws(), None);
        let listed = workspace.code_listing().unwrap();
        assert_eq!(listed.iter().map(|module| (module.module.as_str(), module.own)).collect::<Vec<_>>(), vec![("marry", true), ("routing", false)]);
        assert_eq!(listed[0].files(), vec!["src/lib.rs", "Cargo.toml"]);
        let key = listed[0].key("src/lib.rs");
        let text = workspace.code_text(&key).unwrap();
        assert_eq!(text.lines().count(), 3_000, "every reading of 64 KB is joined");
        assert!(text.ends_with("line 3000 of a long file, written to be longer than one reading\n"));
        assert_eq!(workspace.code_path(&key), None, "it is in the crabsim file");
        // Only its copy in the readable folder is on the disk, for the user's editor.
        assert!(workspace.code_for_editor(&key).is_err_and(|why| why.contains("Readable folder")));
        let readable = folder.0.join("readable");
        workspace.catalogue().unwrap().call("set_readable_folder", json!({ "folder": readable })).unwrap();
        let copy = workspace.code_for_editor(&key).unwrap();
        assert!(copy.ends_with("code/models/line/marry/src/lib.rs"), "{copy:?}");
        assert_eq!(std::fs::read_to_string(copy).unwrap(), text);
        let script = CodeKey { file: "src/run.bat".into(), ..key.clone() };
        assert!(workspace.code_for_editor(&script).is_err_and(|why| why.contains("only Rust and TOML")));
        let missing = CodeKey { file: "src/gone.rs".into(), ..key };
        assert!(workspace.code_text(&missing).is_err());
    }

    /// A module in `code/`, which crabsim reads in as a library, shows in the code window like the
    /// model's own, and once the model has a draft of the library the draft's file is the one read
    /// and watched (issue 391).
    #[test]
    fn a_librarys_code_is_read_and_its_file_found_in_a_draft_too() {
        let folder = Folder(std::env::temp_dir().join(format!("crabsim-ui-code-window-library-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&folder.0);
        // A models folder from before libraries, whose shared modules are read in as the file is made.
        let (old, source) = (folder.0.join("old"), "// How the gate chooses\n");
        for made in [".crabsim", "code/routing/src"] {
            std::fs::create_dir_all(old.join(made)).unwrap();
        }
        std::fs::copy(crabsim_code::testing::routing(), old.join("code/routing.wasm")).unwrap();
        std::fs::write(old.join("code/routing/Cargo.toml"), "[package]\nname = \"routing\"\n").unwrap();
        std::fs::write(old.join("code/routing/src/lib.rs"), source).unwrap();
        std::fs::copy(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../code-examples/routing/every-nth.json"), old.join("every-nth.json")).unwrap();
        crabsim_catalogue::make_file_from_folder(&old, None, &folder.0.join("Line.crabsim"), &folder.0.join("home")).unwrap();
        let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
        assert!(workspace.open_model("every-nth.json"), "{:?}", workspace.take_unread());
        let of_library = |workspace: &Workspace| {
            let listed = workspace.code_listing().unwrap();
            listed.iter().find(|module| module.module == "routing" && module.version == Some(1)).unwrap_or_else(|| panic!("{listed:?}")).key("src/lib.rs")
        };
        let key = of_library(&workspace);
        assert_eq!(workspace.code_text(&key).as_deref(), Ok(source));
        let before = workspace.code_file_stamp(&key).unwrap();

        let changed = "// How the gate chooses, in this model\n";
        let catalogue = workspace.catalogue().unwrap();
        catalogue.call("edit_code", json!({ "path": "every-nth.json", "module": "routing", "file": "src/lib.rs", "library": "routing", "edits": [{ "old": source, "new": changed }] })).unwrap();
        assert!(workspace.open_model("every-nth.json"), "{:?}", workspace.take_unread());
        assert_eq!(workspace.drafts().into_iter().collect::<Vec<_>>(), ["routing"]);
        let key = of_library(&workspace);
        assert_eq!(workspace.code_text(&key).as_deref(), Ok(changed));
        assert!(workspace.code_file_stamp(&key).is_some_and(|draft| draft != before));
    }

    #[test]
    fn the_code_stamp_changes_when_a_source_file_is_added() {
        let folder = folder("stamp");
        let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
        assert!(workspace.open_model("line.json"));
        let before = workspace.code_stamp();
        assert_eq!(workspace.code_stamp(), before, "nothing changed");
        std::thread::sleep(std::time::Duration::from_millis(20));
        for_tests::put_in(&folder.0, "code/models/line/marry/src/more.rs", "pub fn more() {}\n");
        assert_ne!(workspace.code_stamp(), before);
    }
}

#[test]
fn pale_tokens_are_darkened_until_they_read() {
    let white = [255, 255, 255];
    let dark = [30, 30, 30];
    assert!((contrast([0, 0, 0], white) - 21.0).abs() < 0.01);
    // egui's light green for strings is too pale on white; it keeps its hue and gets darker.
    let green = readable([37, 203, 105], white, code_contrast(false));
    assert!(contrast(green, white) >= code_contrast(false));
    assert!(green[1] > green[0] && green[1] > green[2]);
    assert!(contrast(green, white) < code_contrast(false) + 1.0, "only as dark as it must be: {green:?}");
    // A colour that reads already stays as it is.
    assert_eq!(readable([0, 0, 200], white, code_contrast(false)), [0, 0, 200]);
    // On a dark background a dim grey gets lighter.
    let grey = readable([90, 90, 90], dark, code_contrast(true));
    assert!(grey[0] > 90 && contrast(grey, dark) >= code_contrast(true));
}

/// Windows' own programs open no path in the form a folder looked up has there.
#[test]
fn a_path_given_to_the_system_is_a_plain_one() {
    assert_eq!(plain_path(r"\\?\C:\models\.crabsim\files\run-2"), r"C:\models\.crabsim\files\run-2");
    assert_eq!(plain_path(r"\\?\UNC\server\models"), r"\\server\models");
    assert_eq!(plain_path("/home/me/models"), "/home/me/models");
}
